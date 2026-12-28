//! J0602008 «Податкова декларація з плати за землю» (наказ Мінфіну від 16.06.2015 № 560 у ред.
//! наказу від 18.02.2022 № 83, зі змінами наказу від 26.09.2023 № 520): a separate return for every
//! territorial community and kind of payment, «Земельний податок» (розділ I) or «Орендна плата»
//! (розділ II); примітка 1 до форми.

use crate::model::norms::ANNUAL_DECLARATION_DEADLINE;
use crate::rules::notices::LocaltaxNotice;
use chrono::NaiveDate;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::PreStart;
use module_sdk_ledger::xml::Term;
use module_sdk_ledger::xml::forms::{Dec2, Fixed, Int, J0602008, J0602008Required};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{Check, DocState, FillRequest, Filled, FormPackage, TaxPeriodKind};

use module_sdk_ledger::kernel::Katottg;

use super::cells;
use super::common::{
    self, ClarifyYears, ObjectPart, SelfCorrectionFine, clarify, clarify_column, community_of,
    date_param, day_of, fixed, month_of, nonzero, put, put_amount, put_text, to_office_of,
};
use crate::domain::land::{LandLine, NgoSource, PlotYear};
use crate::domain::units::{Hectares, SquareMeters};
use crate::model::norms::percent_text;
use crate::model::objects::{Community, LandKind, Plot, land_tax_rate_for};
use crate::queries::calendar::land_payment_dues;
use crate::queries::land::{land_months_as_filed, land_rows};
use crate::reports::localtax_land_calc::LAND;

pub const FORM: &str = "J0602008";

pub fn package() -> FormPackage {
    let package = FormPackage::new(FORM).own_calendar()
        .for_payer(PayerKind::of_code(FORM))
        .norm("наказ Мінфіну від 16.06.2015 № 560 у ред. наказу від 18.02.2022 № 83, зі змінами наказу від 26.09.2023 № 520; ПКУ ст. 269–289")
        .from_year_start(&[TaxPeriodKind::Year], PreStart::Include /* the tax is of the objects (land, cars, real estate) for the whole year, not of the turnovers of the books */)
        .valid_from(module_sdk_ledger::kernel::period!(2024, 12))
        // Due «щороку до 20 лютого поточного року» (п. 286.2 ПКУ): the norm
        // `localtax.annual_declaration_deadline`.
        .deadline(
            &[TaxPeriodKind::Year],
            Term::DayOfYear(ANNUAL_DECLARATION_DEADLINE),
            "",
        )
        .keyed_by(&["community", "kind"])
        .param(common::community_param())
        .param(
            FieldMeta::enumeration(
                "kind",
                "Вид плати",
                &[("LAND_TAX", "Земельний податок"), ("LAND_RENT", "Орендна плата")],
            )
            .required(),
        )
        .param(common::date_params()[0].clone())
        .param(common::date_params()[1].clone())
        .source(LAND, json!({}))
        .check(Check::new(
            "R01G23 = sum(T1RXXXXG23)",
            "Рядок 2 розділу I: к. 23 = сума рядків",
        ))
        .check(Check::new(
            "R02G18 = sum(T2RXXXXG18)",
            "Рядок 2 розділу II: к. 18 = сума рядків",
        ))
        .check(Check::new(
            "R03G3 = R01G23 + R02G18",
            "к. 3 р. 3 розділу III = к. 23 р. 2 розділу I або к. 18 р. 2 розділу II (примітка 24)",
        ))
        .check(Check::new(
            "R03G3 = R03G4 + R03G5 + R03G6 + R03G7 + R03G8 + R03G9 + R03G10 + R03G11 + R03G12 + R03G13 + R03G14 + R03G15",
            "Річна сума розділу III = сума за місяцями",
        ));
    cells::j0602008::describe(package)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        // Filed by legal entities: the land payment of a natural person is computed by the tax authority (п. 286.2, 286.5 ПКУ).
        package().for_payer(PayerKind::Legal),
        fill,
    ));
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let asked = Requested::read(ctx, req)?;
    let (plots, problems) = land_rows(
        ctx,
        &req.org,
        req.period.year_of(),
        Some(asked.community.id),
        Some(asked.kind),
    )?;
    if plots.is_empty() && problems.is_empty() {
        return Err(asked.nothing_to_declare(req.period.year_of().get()));
    }

    let mut form = J0602008::new(J0602008Required {
        HNY: req.sequence.into(),
    });
    form.HNUM_U = req.corrected_number();
    fill_heading(&mut form, req, &asked, &plots);
    let totals = fill_plots(&mut form, asked.kind, &plots)?;
    fill_totals(&mut form, asked.kind, &totals)?;
    fill_months(&mut form, totals.months);
    fill_clarification(&mut form, ctx, req, &asked)?;

    let mut filled = to_office_of(ctx, &asked.community, Filled::new(form));
    for problem in problems {
        filled = filled.error("community.landRates", problem.message());
    }
    if let Some(notice) = common::no_number_notice(req) {
        filled = filled.notice(notice);
    }
    if let Some(late) =
        common::new_after_deadline_warning(ctx, req, &package(), "категорія 111.05, № 39880")?
    {
        filled = filled.notice(late);
    }
    review_plots(ctx, req, asked.kind, &plots, filled)
}

/// What the accountant asked for: the community, the kind of payment and the two dates of the
/// heading.
struct Requested {
    community: Community,
    kind: LandKind,
    /// «Починаючи з».
    from: Option<NaiveDate>,
    /// «З урахуванням уточнень з».
    changes: Option<NaiveDate>,
}

impl Requested {
    /// Reads the parameters; their errors are returned together.
    fn read(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Self> {
        let mut errors = Vec::new();
        let community = community_of(ctx, req, &mut errors)?;
        let kind = kind_of(req, &mut errors);
        let from = date_param(req, "from", &mut errors);
        let changes = date_param(req, "changesFrom", &mut errors);
        Error::check(errors)?;

        let (Some(community), Some(kind)) = (community, kind) else {
            return Err(Error::internal("громаду не прочитано"));
        };
        Ok(Requested {
            community,
            kind,
            from,
            changes,
        })
    }

    fn nothing_to_declare(&self, year: i32) -> Error {
        Error::business(format!(
            "У громаді «{}» немає земельних ділянок організації, за якими у {year} році сплачується {}: декларацію за цією громадою не подають",
            self.community.name,
            match self.kind {
                LandKind::Tax => "земельний податок",
                LandKind::Rent => "орендна плата",
            }
        ))
    }
}

/// The kind of payment of the return (`params.kind`).
fn kind_of(req: &FillRequest, errors: &mut Vec<FieldError>) -> Option<LandKind> {
    let Some(code) = req.params.get("kind").and_then(Value::as_str) else {
        errors.push(FieldError::new(
            "params.kind",
            "Оберіть вид плати: земельний податок або орендна плата — на кожен подається окрема декларація (примітка 1 до форми)",
        ));
        return None;
    };
    let kind = LandKind::parse(code);
    if kind.is_none() {
        errors.push(FieldError::new(
            "params.kind",
            "Вид плати — «LAND_TAX» (земельний податок) або «LAND_RENT» (орендна плата)",
        ));
    }
    kind
}

/// The kind of payment, the community and the dates «починаючи з», «з урахуванням уточнень з».
fn fill_heading(form: &mut J0602008, req: &FillRequest, asked: &Requested, plots: &[PlotYear]) {
    match asked.kind {
        LandKind::Tax => form.HPZ = true,
        LandKind::Rent => form.HPO = true,
    }
    form.HKATOTTG = Some(asked.community.katottg.as_str().to_string());

    // The «починаючи з» date is that of the new plot or contract. Without it, if every plot of the
    // community arose during the year, it is the earliest of their dates.
    let from = asked.from.or_else(|| {
        common::all_new_since(
            plots.iter().map(|y| y.plot.right_date),
            req.period.year_of().get(),
        )
    });
    form.HDAY2 = day_of(from);
    form.HMONTH2 = month_of(from);

    // «з урахуванням уточнень з» of a clarifying declaration left empty: the day a plot arose or
    // ended after the filed declaration (ЗІР 111.05 № 39880)
    let changes = asked.changes.or_else(|| {
        common::changes_after_filed(
            req,
            plots.iter().flat_map(|y| {
                std::iter::once(y.plot.right_date)
                    .chain(y.plot.right_end)
                    .chain(y.plot.lease_end)
            }),
        )
    });
    form.HDAY1 = day_of(changes);
    form.HMONTH1 = month_of(changes);
}

/// The totals of the filled section over all its plots.
#[derive(Default)]
struct Totals {
    ha: Hectares,
    sqm: SquareMeters,
    annual: Amount,
    relief: Amount,
    to_pay: Amount,
    /// The payment of each month, January to December.
    months: [Amount; 12],
}

/// The rows of розділ I (the land tax) or II (the rent), one per line of a plot.
fn fill_plots(form: &mut J0602008, kind: LandKind, plots: &[PlotYear]) -> Result<Totals> {
    let mut totals = Totals::default();
    let mut row = 0u32;
    for plot_year in plots {
        let plot = &plot_year.plot;
        // The card keeps the area in one unit only; the other one adds nothing.
        if let Some(ha) = plot.area.ha {
            totals.ha += ha;
        }
        if let Some(sqm) = plot.area.sqm {
            totals.sqm += sqm;
        }
        for (total, month) in totals.months.iter_mut().zip(plot_year.months) {
            *total += month;
        }

        for line in &plot_year.lines {
            row += 1;
            let cells = LineCells::of(plot_year, line)?;
            match kind {
                LandKind::Tax => {
                    fill_tax_row(form, row, plot, &cells);
                    fill_tax_amounts(form, row, line)?;
                }
                LandKind::Rent => {
                    fill_rent_row(form, row, plot, &cells);
                    put_amount(&mut form.T2RXXXXG18, row, line.annual);
                }
            }
            if let Some(relief) = &line.relief {
                totals.relief += relief.amount;
            }
            totals.annual += line.annual;
            totals.to_pay += line.to_pay;
        }
    }
    Ok(totals)
}

/// The numbers of a line in the format of the form, the same in both sections.
struct LineCells {
    /// The normative monetary value of a unit (к. 14 of розділ I, к. 15 of розділ II).
    ngo: Option<Dec2>,
    /// The value of arable land used instead of it (к. 15 of розділ I, к. 16 of розділ II).
    arable_ngo: Option<Dec2>,
    partial_months: Option<Fixed<4>>,
    full_months: Option<u32>,
    ha: Option<Fixed<4>>,
    /// The area in square metres of a plot that has none in hectares.
    sqm: Option<Dec2>,
    rate: Fixed<4>,
}

impl LineCells {
    fn of(plot_year: &PlotYear, line: &LandLine) -> Result<Self> {
        let plot = &plot_year.plot;
        // Hryvnias with kopecks.
        let per_unit = plot_year.ngo.per_unit.decimal();
        let value = Dec2::exact(per_unit).ok_or_else(|| {
            Error::business(format!(
                "Нормативна грошова оцінка {per_unit} ділянки «{}» має більше двох знаків після коми",
                plot.name
            ))
        })?;
        let (ngo, arable_ngo) = match plot_year.ngo.source {
            NgoSource::Arable => (None, Some(value)),
            NgoSource::Index | NgoSource::Extract => (Some(value), None),
        };

        let partial_months = (!line.partial.is_zero())
            .then(|| fixed::<4>(line.partial.decimal(), "Частка неповних місяців"))
            .transpose()?;
        let ha = plot
            .area
            .ha
            .map(|area| fixed::<4>(area.value().decimal(), "Площа ділянки, га"))
            .transpose()?;
        let rate = fixed::<4>(line.rate.value(), "Ставка плати за землю")?;
        let sqm = match (ha, plot.area.sqm) {
            (None, Some(area)) => Some(square_meters(area)?),
            (Some(_), _) | (None, None) => None,
        };
        Ok(LineCells {
            ngo,
            arable_ngo,
            partial_months,
            full_months: (line.full > 0).then_some(line.full),
            ha,
            sqm,
            rate,
        })
    }
}

/// Графи 2–16 of розділ I: the plot, the right to it, its area, value and rate.
fn fill_tax_row(form: &mut J0602008, row: u32, plot: &Plot, cells: &LineCells) {
    form.T1RXXXXG2S.set(row, plot.purpose.as_str());
    put(&mut form.T1RXXXXG3, row, plot.right.form_code());
    put_text(&mut form.T1RXXXXG4S, row, &plot.right_doc_number);
    form.T1RXXXXG5D.set(row, plot.right_date);
    put_text(&mut form.T1RXXXXG6S, row, &plot.right_reg_number);
    put(&mut form.T1RXXXXG7, row, cells.partial_months);
    put(&mut form.T1RXXXXG8, row, cells.full_months);

    put_text(&mut form.T1RXXXXG9S, row, &plot.cadastral);
    put(
        &mut form.T1RXXXXG10S,
        row,
        plot.katottg.as_ref().map(Katottg::as_str),
    );
    put_text(&mut form.T1RXXXXG11S, row, &plot.address);

    put(&mut form.T1RXXXXG12, row, cells.ha);
    put(&mut form.T1RXXXXG13, row, cells.sqm);
    put(&mut form.T1RXXXXG14, row, cells.ngo);
    put(&mut form.T1RXXXXG15, row, cells.arable_ngo);
    form.T1RXXXXG16.set(row, cells.rate);
}

/// Графи 17–23 of розділ I: the annual tax, its relief and the sum to pay.
fn fill_tax_amounts(form: &mut J0602008, row: u32, line: &LandLine) -> Result<()> {
    put_amount(&mut form.T1RXXXXG17, row, line.annual);
    if let Some(relief) = &line.relief {
        if !relief.code.is_empty() {
            form.T1RXXXXG18.set(row, Int::code(relief.code.as_str()));
        }
        form.T1RXXXXG19
            .set(row, fixed::<2>(relief.percent.value(), "Розмір пільги, %")?);
        form.T1RXXXXG20D.set(row, relief.from);
        form.T1RXXXXG21D.set(row, relief.to);
        put_amount(&mut form.T1RXXXXG22, row, relief.amount);
    }
    put_amount(&mut form.T1RXXXXG23, row, line.to_pay);
    Ok(())
}

/// Графи 2–17 of розділ II: the lease contract, the plot, its area, value and rate.
fn fill_rent_row(form: &mut J0602008, row: u32, plot: &Plot, cells: &LineCells) {
    form.T2RXXXXG2S.set(row, plot.purpose.as_str());
    put(&mut form.T2RXXXXG3D, row, plot.lease_contract_date);
    put_text(&mut form.T2RXXXXG4S, row, &plot.lease_contract_number);
    form.T2RXXXXG5D.set(row, plot.right_date);
    put_text(&mut form.T2RXXXXG6S, row, &plot.right_reg_number);
    put(&mut form.T2RXXXXG7D, row, plot.lease_end);
    put(&mut form.T2RXXXXG8, row, cells.partial_months);
    put(&mut form.T2RXXXXG9, row, cells.full_months);

    put_text(&mut form.T2RXXXXG10S, row, &plot.cadastral);
    put(
        &mut form.T2RXXXXG11S,
        row,
        plot.katottg.as_ref().map(Katottg::as_str),
    );
    put_text(&mut form.T2RXXXXG12S, row, &plot.address);

    put(&mut form.T2RXXXXG13, row, cells.ha);
    put(&mut form.T2RXXXXG14, row, cells.sqm);
    put(&mut form.T2RXXXXG15, row, cells.ngo);
    put(&mut form.T2RXXXXG16, row, cells.arable_ngo);
    form.T2RXXXXG17.set(row, cells.rate);
}

/// Рядок 2 of the filled section: the totals of its plots.
fn fill_totals(form: &mut J0602008, kind: LandKind, totals: &Totals) -> Result<()> {
    let ha = (!totals.ha.is_zero())
        .then(|| fixed::<4>(totals.ha.value().decimal(), "Площа ділянок, га"))
        .transpose()?;
    let sqm = (!totals.sqm.is_zero())
        .then(|| square_meters(totals.sqm))
        .transpose()?;
    match kind {
        LandKind::Tax => {
            (form.R01G12, form.R01G13) = (ha, sqm);
            form.R01G17 = nonzero(totals.annual);
            form.R01G22 = nonzero(totals.relief);
            form.R01G23 = nonzero(totals.to_pay);
        }
        LandKind::Rent => {
            (form.R02G13, form.R02G14) = (ha, sqm);
            form.R02G18 = nonzero(totals.annual);
        }
    }
    Ok(())
}

/// Рядок 3 of розділ III: the annual sum and the monthly ones (к. 4 is January … к. 15 December).
fn fill_months(form: &mut J0602008, months: [Amount; 12]) {
    form.R03G3 = nonzero(months.iter().fold(Amount::ZERO, |sum, m| sum + *m));
    let cells = [
        &mut form.R03G4,
        &mut form.R03G5,
        &mut form.R03G6,
        &mut form.R03G7,
        &mut form.R03G8,
        &mut form.R03G9,
        &mut form.R03G10,
        &mut form.R03G11,
        &mut form.R03G12,
        &mut form.R03G13,
        &mut form.R03G14,
        &mut form.R03G15,
    ];
    for (cell, month) in cells.into_iter().zip(months) {
        *cell = nonzero(month);
    }
}

/// Рядки 4–7 of розділ III in a clarifying return: the months against the return filed before.
/// Without a filed J0602008 there is nothing to compare with.
fn fill_clarification(
    form: &mut J0602008,
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    asked: &Requested,
) -> Result<()> {
    if req.state != DocState::Clarifying {
        return Ok(());
    }
    let Some(filing) = req.previous.as_ref() else {
        return Ok(());
    };
    let Some(previous) = filing.form(FORM) else {
        return Ok(());
    };
    let year = req.period.year_of();

    // The months as the plots stood when the return was filed: the increase above them is the
    // change of the objects (рядок 5.1, п. 50.4 ПКУ); the rest corrects an error (рядок 5.2,
    // with the fine of п. 50.1).
    let as_filed = land_months_as_filed(
        ctx,
        &req.org,
        year,
        asked.community.id,
        asked.kind,
        filing.d_fill,
    )?
    .map(ObjectPart::AsFiled);
    // The payment deadlines of the months (п. 287.3 ПКУ): the fine of п. 50.1 applies only to
    // the months whose deadline passed before the clarification.
    let cal = NormCalendar::load(ctx)?;
    let dues = land_payment_dues(ctx, &cal, year)?.map(Some);

    // The columns 3–15 of розділ III: the year and the months.
    #[rustfmt::skip]
    let columns = vec![
        clarify_column!(form: J0602008, R03G3,  R04G3,  R05G3,  [R051G3,  R052G3],  R06G3,  [R07G3],  ObjectPart::SumOfColumns, None),
        clarify_column!(form: J0602008, R03G4,  R04G4,  R05G4,  [R051G4,  R052G4],  R06G4,  [R07G4],  as_filed[0],  dues[0]),
        clarify_column!(form: J0602008, R03G5,  R04G5,  R05G5,  [R051G5,  R052G5],  R06G5,  [R07G5],  as_filed[1],  dues[1]),
        clarify_column!(form: J0602008, R03G6,  R04G6,  R05G6,  [R051G6,  R052G6],  R06G6,  [R07G6],  as_filed[2],  dues[2]),
        clarify_column!(form: J0602008, R03G7,  R04G7,  R05G7,  [R051G7,  R052G7],  R06G7,  [R07G7],  as_filed[3],  dues[3]),
        clarify_column!(form: J0602008, R03G8,  R04G8,  R05G8,  [R051G8,  R052G8],  R06G8,  [R07G8],  as_filed[4],  dues[4]),
        clarify_column!(form: J0602008, R03G9,  R04G9,  R05G9,  [R051G9,  R052G9],  R06G9,  [R07G9],  as_filed[5],  dues[5]),
        clarify_column!(form: J0602008, R03G10, R04G10, R05G10, [R051G10, R052G10], R06G10, [R07G10], as_filed[6],  dues[6]),
        clarify_column!(form: J0602008, R03G11, R04G11, R05G11, [R051G11, R052G11], R06G11, [R07G11], as_filed[7],  dues[7]),
        clarify_column!(form: J0602008, R03G12, R04G12, R05G12, [R051G12, R052G12], R06G12, [R07G12], as_filed[8],  dues[8]),
        clarify_column!(form: J0602008, R03G13, R04G13, R05G13, [R051G13, R052G13], R06G13, [R07G13], as_filed[9],  dues[9]),
        clarify_column!(form: J0602008, R03G14, R04G14, R05G14, [R051G14, R052G14], R06G14, [R07G14], as_filed[10], dues[10]),
        clarify_column!(form: J0602008, R03G15, R04G15, R05G15, [R051G15, R052G15], R06G15, [R07G15], as_filed[11], dues[11]),
    ];
    let years = ClarifyYears {
        previous: Some(&mut form.R04G2),
        increase: Some(&mut form.R05G2),
        increase_other: Some(&mut form.R052G2),
        decrease: None,
    };
    let fine = SelfCorrectionFine::of(ctx, req.state, req.today)?;
    clarify(columns, years, previous, &fine, year.get())?;
    Ok(())
}

/// Adds what the accountant should correct in the cards of the plots: a registered plot without
/// its cadastral number (an error) and a rent below the land tax (a warning).
fn review_plots(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    kind: LandKind,
    plots: &[PlotYear],
    mut filled: Filled,
) -> Result<Filled> {
    for PlotYear { plot, .. } in plots {
        if plot.cadastral.is_empty() && !plot.right_reg_number.is_empty() {
            filled = filled.error(
                "plot.cadastralNumber",
                format!(
                    "Для зареєстрованої ділянки «{}» не вказано кадастровий номер (к. 9 розділу I, к. 10 розділу II)",
                    plot.name
                ),
            );
        }
        if kind == LandKind::Rent
            && let Some(rate) = plot.lease_rate
            && let Some(tax) = land_tax_rate_for(ctx, plot, req.period.last_day())?
            && rate < tax
        {
            filled = filled.notice(Notice::new(
                LocaltaxNotice::LeaseRateBelowTax,
                format!(
                    "Орендна плата за ділянку «{}» ({} НГО) менша за земельний податок ({} НГО): за пп. 288.5.1 ПКУ вона не може бути меншою",
                    plot.name,
                    percent_text(rate),
                    percent_text(tax)
                ),
            ));
        }
    }
    Ok(filled)
}

/// An area in square metres (к. 13 of розділ I, к. 14 of розділ II: `DGdecimal2`).
fn square_meters(a: SquareMeters) -> Result<Dec2> {
    let v = a.value().decimal();
    Dec2::exact(v).ok_or_else(|| {
        Error::business(format!(
            "Площа {v} м² має більше двох знаків після коми: у декларації — до сотих"
        ))
    })
}
