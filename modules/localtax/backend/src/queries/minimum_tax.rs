//! The minimum tax liability of a year (ст. 38-1 ПКУ): the МПЗ of the plots
//! ([`super::land::mpz_rows`]), the taxes of the year found in the payments, the posted
//! «Розрахунок мінімального податкового зобов'язання» and what the returns take from it
//! (`module_sdk_ledger::ports::MinimumTaxYear`; п. 141.9, ст. 297-1 ПКУ).

use module_sdk_ledger::TaxSystem;
use module_sdk_ledger::core_catalogs::tax_account;
use module_sdk_ledger::kernel::{Month, Rounding, Year, dates};
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{
    MinimumTaxFloor, MinimumTaxPlot, MinimumTaxYear, PaidTax, PaidTaxLine, PersonIncome,
    PlotTenure, PlotValuation,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::profile_on;
use module_sdk_ledger::typed::{Kind, TypedRow};
use module_sdk_ledger::{BoundedReads, acc};

use super::land::{mpz_rows, plot_year, single_tax_months};
use crate::documents::minimum_tax_calc::{
    MinimumTaxCalc, MinimumTaxHeader, MinimumTaxPaidLine, MinimumTaxPlotLine, MinimumTaxTables,
};
use crate::domain::land::{MpzRow, NgoSource};
use crate::domain::minimum_tax::{Payer, Treatment};
use crate::model::norms;
use crate::model::objects::{self, LandKind, RightKind};
use crate::model::taxes::LocalTax;
use crate::queries::communities::Communities;
use crate::rules::notices::LocaltaxNotice;

/// The payer by whose rule the taxes of `year` are counted. The system is that of the last day of
/// the year: its return carries the difference.
pub fn payer(ctx: &dyn BoundedReads, org: &Id, year: Year) -> Result<Payer> {
    let end = profile_on(ctx, org, year.last_day())?;
    let start = profile_on(ctx, org, year.first_day())?.tax_system();
    let system = end.tax_system();
    Ok(Payer {
        system,
        entrepreneur: end.is_fop(),
        changed_system: start.is_general() != system.is_general(),
    })
}

/// The agricultural plots of `year` with the notices of the plots that cannot be calculated;
/// `None` for a year before the first one of the liability (п. 64 підрозд. 10 розд. XX ПКУ).
pub fn plots(
    ctx: &dyn PostingReads,
    org: &Id,
    year: Year,
) -> Result<Option<(Vec<MpzRow>, Vec<Notice>)>> {
    if norms::MPZ_COEFFICIENT.on(ctx, year.first_day())?.is_none() {
        return Ok(None);
    }
    mpz_rows(ctx, org, year).map(Some)
}

/// The posted calculation of `year`.
pub fn posted(ctx: &dyn BoundedReads, org: &Id, year: Year) -> Result<Option<Document>> {
    let day = year.last_day();
    let found = ctx.documents_of_period(org, MinimumTaxCalc::CODE, day, day)?;
    Ok(found.into_iter().next_back())
}

/// The liability of `org` for `year` as the returns take it. With a posted calculation it is that
/// document: the plots, the share, the taxes and the difference. Without one it is the plots of the
/// cards today and no difference.
pub fn of_year(ctx: &dyn PostingReads, org: &Id, year: Year) -> Result<Option<MinimumTaxYear>> {
    let Some((rows, mut notices)) = plots(ctx, org, year)? else {
        return Ok(None);
    };
    let now = total(&rows);
    if let Some(doc) = posted(ctx, org, year)? {
        let mut out = of_document(ctx, &doc, year)?;
        if out.total != now {
            notices.push(plots_changed(&doc, out.total, now));
        }
        out.notices = notices;
        return Ok(Some(out));
    }
    if rows.is_empty() && notices.is_empty() {
        return Ok(None);
    }
    notices.push(calculation_missing(year, now));
    Ok(Some(MinimumTaxYear {
        system: payer(ctx, org, year)?.system,
        share: None,
        plots: rows.iter().map(plot_of).collect(),
        total: now,
        paid: Vec::new(),
        difference: None,
        notices,
    }))
}

/// The positive difference of the posted calculation of `year`; `None` without one.
pub fn posted_increase(ctx: &dyn BoundedReads, org: &Id, year: Year) -> Result<Option<Amount>> {
    let Some(doc) = posted(ctx, org, year)? else {
        return Ok(None);
    };
    Ok(doc
        .header
        .read(MinimumTaxHeader::F.mpz_difference)?
        .map(|d| d.max_of(Amount::ZERO)))
}

fn total(rows: &[MpzRow]) -> Amount {
    rows.iter().fold(Amount::ZERO, |sum, row| sum + row.mpz)
}

fn calculation_missing(year: Year, total: Amount) -> Notice {
    Notice::new(
        LocaltaxNotice::MinimumTaxCalcMissing,
        format!(
            "За {year} рік немає проведеного розрахунку мінімального податкового зобов'язання, а за ділянками сільськогосподарських угідь воно становить {} грн: різницю зі сплаченими податками в річній декларації не визначено",
            module_sdk_ledger::kernel::format_amount_ua(total)
        ),
    )
}

fn plots_changed(doc: &Document, was: Amount, now: Amount) -> Notice {
    Notice::new(
        LocaltaxNotice::MinimumTaxPlotsChanged,
        format!(
            "Розрахунок мінімального податкового зобов'язання № {} складено на {} грн, а за картками ділянок тепер {} грн: заповніть його знову",
            doc.number,
            module_sdk_ledger::kernel::format_amount_ua(was),
            module_sdk_ledger::kernel::format_amount_ua(now)
        ),
    )
    .link(Link::Document { id: doc.id })
}

/// How the payer holds a plot (графи 4–7 додатка МПЗ-З).
pub fn tenure(right: RightKind) -> PlotTenure {
    if right.is_lease() {
        PlotTenure::Leased
    } else {
        PlotTenure::Owned
    }
}

fn plot_of(row: &MpzRow) -> MinimumTaxPlot {
    let plot = &row.plot;
    MinimumTaxPlot {
        name: plot.name.clone(),
        cadastral: plot.cadastral.clone(),
        tenure: tenure(plot.right),
        area_ha: plot.area_hectares(),
        arable_ha: plot.arable_hectares(),
        valuation: match row.unit.source {
            NgoSource::Arable => PlotValuation::RegionalArable(row.unit.per_unit),
            NgoSource::Index | NgoSource::Extract => PlotValuation::Plot(row.ngo),
        },
        coefficient: row.k,
        months: row.months,
        by_formula: row.by_formula,
        floor: row
            .floor
            .map(|(arable, amount)| MinimumTaxFloor { arable, amount }),
        liability: row.mpz,
    }
}

/// The liability as the posted document has it.
fn of_document(ctx: &dyn PostingReads, doc: &Document, year: Year) -> Result<MinimumTaxYear> {
    let h = MinimumTaxHeader::F;
    let tables = MinimumTaxTables::F;
    let mut plots = Vec::new();
    for row in doc.table(tables.plots)? {
        plots.push(plot_of_line(ctx, row)?);
    }
    let mut paid_taxes = Vec::new();
    for line in doc.table(tables.paid_taxes)? {
        let MinimumTaxPaidLine {
            tax, paid, counted, ..
        } = line;
        paid_taxes.push(PaidTaxLine {
            tax,
            paid,
            counted: counted.ok_or_else(|| incomplete(doc))?,
        });
    }
    Ok(MinimumTaxYear {
        system: payer(ctx, &doc.org, year)?.system,
        share: doc.header.read(h.agricultural_share)?,
        plots,
        total: doc
            .header
            .read(h.mpz_total)?
            .ok_or_else(|| incomplete(doc))?,
        paid: paid_taxes,
        difference: doc.header.read(h.mpz_difference)?,
        notices: Vec::new(),
    })
}

/// A posted calculation has the total and every counted amount: the posting requires the share and
/// compares the total with the cards.
fn incomplete(doc: &Document) -> Error {
    Error::internal(format!(
        "проведений розрахунок мінімального податкового зобов'язання № {} без розрахованих сум",
        doc.number
    ))
}

fn plot_of_line(ctx: &dyn PostingReads, line: MinimumTaxPlotLine) -> Result<MinimumTaxPlot> {
    let floor = |arable: bool, amount: Option<Amount>| {
        amount.map(|amount| MinimumTaxFloor { arable, amount })
    };
    let valuation = match (line.ngo, line.arable_ngo_per_ha) {
        (Some(ngo), _) => PlotValuation::Plot(ngo),
        (None, Some(per_ha)) => PlotValuation::RegionalArable(per_ha.value()),
        (None, None) => {
            return Err(Error::business(
                "У розрахунку мінімального податкового зобов'язання ділянка без нормативної грошової оцінки: заповніть його знову",
            ));
        }
    };
    Ok(MinimumTaxPlot {
        name: ctx.catalog_item(&line.plot.id())?.name,
        // Blank for a plot without a cadastral number.
        cadastral: line.cadastral_number.into_iter().collect(),
        tenure: line.plot_tenure,
        area_ha: line.area_ha.value(),
        arable_ha: line.arable_ha.value(),
        valuation,
        coefficient: line.mpz_coefficient,
        months: u32::try_from(line.months)
            .map_err(|_| Error::internal("місяці ділянки в розрахунку поза межами року"))?,
        by_formula: line.by_formula,
        floor: floor(true, line.floor_arable).or(floor(false, line.floor_other)),
        liability: line.mpz,
    })
}

/// The catalog codes of the taxes behind a line that is one payment to the budget.
fn budget_taxes(tax: PaidTax) -> Vec<&'static str> {
    match tax {
        PaidTax::ProfitTax => vec!["profit_tax"],
        PaidTax::SingleTax => vec!["single_tax_fop", "single_tax_legal"],
        PaidTax::OwnIncomeTax => vec!["pdfo_fop"],
        PaidTax::OwnMilitaryLevy => vec![
            "military_levy_fop",
            "military_levy_legal",
            "military_levy_fop_general",
        ],
        PaidTax::StaffIncomeTax => vec!["pdfo"],
        PaidTax::StaffMilitaryLevy => vec!["military_levy"],
        PaidTax::LandTax => vec![LocalTax::LandTax.code()],
        PaidTax::WaterRent => vec![LocalTax::WaterRent.code()],
        PaidTax::LandRent => vec![LocalTax::LandRent.code()],
        // One payment to the budget covers ПДФО of the staff and of the leases: the accountant
        // moves the leases to their own line.
        PaidTax::LandLeaseIncomeTax | PaidTax::LandLeaseMilitaryLevy => vec![],
    }
}

/// The first day of group 3 of the payer that was in group 2 earlier in the year.
fn moved_from_second_group(ctx: &dyn BoundedReads, org: &Id, year: Year) -> Result<Option<Date>> {
    let mut earlier = None;
    for month in Month::all() {
        let day = Period::from_parts(year, month).first_day();
        let system = profile_on(ctx, org, day)?.tax_system();
        if earlier == Some(SECOND_GROUP) && system == (TaxSystem::SingleTax { group: 3 }) {
            return Ok(Some(day));
        }
        earlier = Some(system);
    }
    Ok(None)
}

const SECOND_GROUP: TaxSystem = TaxSystem::SingleTax { group: 2 };

/// The part of the single tax `paid` in the year that was paid in group 2 before the move to group
/// 3: it counts in full whatever the share (п. 297-1.4 ПКУ). `before`: the difference of the
/// previous year paid with the tax.
fn paid_in_second_group(
    ctx: &dyn PostingReads,
    org: &Id,
    year: Year,
    paid: Amount,
    before: Amount,
) -> Result<Option<Amount>> {
    let Some(moved) = moved_from_second_group(ctx, org, year)? else {
        return Ok(None);
    };
    let mut sum = Amount::ZERO;
    for code in budget_taxes(PaidTax::SingleTax) {
        sum += payments(ctx, org, code, (year.first_day(), dates::prev_day(moved)))?;
    }
    let sum = (sum - before).min_of(paid);
    Ok(sum.is_positive().then_some(sum))
}

/// A tax of the year found in the payments.
#[derive(Debug, Clone, Copy)]
pub struct PaidInYear {
    pub tax: PaidTax,
    pub paid: Amount,
    /// The part that counts in full whatever the share.
    pub in_full: Option<Amount>,
}

/// The taxes of the year for the lines of the calculation, from the payments (Дт 64 Кт 30, 31 less
/// the refunds): a proposal that the accountant corrects.
///
/// * ПДФО and the levy of the tax agent are without the dividends and the purchases from natural
///   persons, which the law does not count (пп. 141.9.2);
/// * the land tax and the rent are for the agricultural plots only: a payment covers all plots, so
///   it is split by the accrual of the year;
/// * the rent for land of the state and of communities is taken by its counted part (20 %);
/// * the tax of the return is without the positive difference of the previous year (абз. 3
///   пп. 141.9.5, п. 297-1.8).
pub fn paid_from_books(
    ctx: &dyn PostingReads,
    org: &Id,
    year: Year,
    plots: &[MpzRow],
) -> Result<Vec<PaidInYear>> {
    let payer = payer(ctx, org, year)?;
    let other_income = other_persons(ctx, org, year)?;
    let main = if payer.system.is_general() {
        if payer.entrepreneur {
            PaidTax::OwnIncomeTax
        } else {
            PaidTax::ProfitTax
        }
    } else {
        PaidTax::SingleTax
    };

    let mut out = Vec::new();
    for &tax in PaidTax::ALL {
        if payer.treatment(tax) == Treatment::NotCounted {
            continue;
        }
        let mut paid = Amount::ZERO;
        for code in budget_taxes(tax) {
            paid += payments(ctx, org, code, (year.first_day(), year.last_day()))?;
        }

        paid = match tax {
            PaidTax::StaffIncomeTax => paid - other_income.0,
            PaidTax::StaffMilitaryLevy => paid - other_income.1,
            PaidTax::LandTax => agricultural(ctx, org, year, plots, LandKind::Tax, paid)?,
            PaidTax::LandRent => {
                let rent = agricultural(ctx, org, year, plots, LandKind::Rent, paid)?;
                match norms::MPZ_LAND_RENT_PART.on(ctx, year.last_day())? {
                    Some(part) => rent.percent(part, Rounding::Kopeck),
                    // A year before the liability has no part of the rent to count.
                    None => Amount::ZERO,
                }
            }
            PaidTax::ProfitTax
            | PaidTax::SingleTax
            | PaidTax::OwnIncomeTax
            | PaidTax::OwnMilitaryLevy
            | PaidTax::LandLeaseIncomeTax
            | PaidTax::LandLeaseMilitaryLevy
            | PaidTax::WaterRent => paid,
        };
        let mut before = Amount::ZERO;
        if tax == main
            && let Some(previous) = year.prev()
            && let Some(increase) = posted_increase(ctx, org, previous)?
        {
            before = increase;
        }
        paid -= before;
        if paid.is_positive() {
            let in_full = if tax == PaidTax::SingleTax && payer.needs_share() {
                paid_in_second_group(ctx, org, year, paid, before)?
            } else {
                None
            };
            out.push(PaidInYear { tax, paid, in_full });
        }
    }
    Ok(out)
}

/// The payments of a tax in the days `from`–`to` less the refunds: Дт of its account Кт 30, 31.
fn payments(
    ctx: &dyn PostingReads,
    org: &Id,
    code: &str,
    (from, to): (Date, Date),
) -> Result<Amount> {
    let Some(tax) = ctx.catalog_by_code(Tax::CODE, code)? else {
        return Ok(Amount::ZERO);
    };
    let account = tax_account(&tax)?;
    let id = tax.id.to_string();
    let chart = ctx.chart()?;
    let money = |a: &str| {
        chart.is_under(a, acc::CASH.code()) || chart.is_under(a, acc::BANK_ACCOUNTS.code())
    };
    let entries = ctx.key_entries(org, &SubcontoKey::new(&account, &id), Some(from), Some(to))?;
    Ok(entries.iter().fold(Amount::ZERO, |sum, stored| {
        let e = &stored.entry;
        if money(&e.cr) && chart.is_under(&e.dr, &account) {
            sum + e.amount
        } else if money(&e.dr) && chart.is_under(&e.cr, &account) {
            sum - e.amount
        } else {
            sum
        }
    }))
}

/// ПДФО and the military levy transferred in the year with the income of persons outside labour and
/// civil law relations: dividends and purchases (`PersonIncome`).
fn other_persons(ctx: &dyn PostingReads, org: &Id, year: Year) -> Result<(Amount, Amount)> {
    let (mut tax, mut levy) = (Amount::ZERO, Amount::ZERO);
    for source in ctx.contributions::<dyn PersonIncome>() {
        let mut period = year.first_period();
        while period <= year.last_period() {
            for row in source.item().rows(ctx, org, period)? {
                tax += row.pdfo_paid;
                levy += row.ml_paid;
            }
            period = period.next();
        }
    }
    Ok((tax, levy))
}

/// The part of the payments of a land payment that is for the agricultural plots, by the accrual
/// of the year.
fn agricultural(
    ctx: &dyn PostingReads,
    org: &Id,
    year: Year,
    plots: &[MpzRow],
    kind: LandKind,
    paid: Amount,
) -> Result<Amount> {
    let of_plots = plots
        .iter()
        .filter(|row| row.plot.kind() == kind)
        .fold(Amount::ZERO, |sum, row| sum + row.land_tax);
    let single = single_tax_months(ctx, org, year)?;
    let mut communities = Communities::default();
    let mut all = Amount::ZERO;
    for plot in objects::plots(ctx, org)? {
        if plot.kind() != kind {
            continue;
        }
        let community = communities.get(ctx, plot.community)?.clone();
        // A plot that cannot be calculated has no accrual to split by.
        if let Ok(Some(row)) = plot_year(ctx, &single, &plot, &community, year)? {
            all += row.total;
        }
    }
    if all.is_zero() || of_plots == all {
        return Ok(if of_plots.is_zero() {
            Amount::ZERO
        } else {
            paid
        });
    }
    let rest = all - of_plots;
    let parts = Amount::allocate(paid, &[of_plots.decimal(), rest.decimal()])?;
    parts
        .first()
        .copied()
        .ok_or_else(|| Error::internal("розподіл земельного платежу без частин"))
}
