//! J0302108 «Податкова декларація з податку на нерухоме майно, відмінне від земельної ділянки» з
//! додатками J0312108 (житлова нерухомість) і J0312208 (нежитлова), наказ МФУ від 10.04.2015 № 408
//! у ред. наказу від 10.11.2022 № 371, зі змінами наказів № 519 і № 431. One return goes to each
//! tax office, with a separate annex for every community it serves (примітка 1 до форми, примітка 3
//! до додатків).

use crate::model::norms::PROPERTY_TRANSPORT_DECLARATION_DEADLINE;
use crate::rules::notices::LocaltaxNotice;
use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::PreStart;
use module_sdk_ledger::xml::Term;
use module_sdk_ledger::xml::forms::{
    Dec2, Int, J0302108, J0302108Required, J0312108, J0312108Required, J0312208, J0312208Required,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{
    Check, DocState, FillRequest, Filled, FormData, FormPackage, PreviousForm, TaxPeriodKind,
};

use super::cells;
use super::common::{
    self, ClarifyColumn, ClarifyYears, CommunityRequest, ObjectPart, SelfCorrectionFine, clarify,
    day_of, fixed, month_text_of, nonzero, put, put_amount, put_text, to_office_of, whole_uah,
};
use module_sdk_ledger::typed::{Kind, Ref};

use crate::domain::property::EstateYear;
use crate::domain::units::SquareMeters;
use crate::model::catalogs::TerritorialCommunity;
use crate::model::objects::Community;
use crate::queries::calendar::quarter_advance_dues;
use crate::queries::property::{estate_rows, estates_as_filed};
use crate::reports::localtax_property_calc::PROPERTY;

pub const FORM: &str = "J0302108";
pub const RESIDENTIAL: &str = "J0312108";
pub const NON_RESIDENTIAL: &str = "J0312208";

pub fn package() -> FormPackage {
    let package = FormPackage::new(FORM).own_calendar()
        .for_payer(PayerKind::of_code(FORM))
        .norm("наказ Мінфіну від 10.04.2015 № 408 у ред. наказу від 10.11.2022 № 371, зі змінами наказів від 26.09.2023 № 519 і від 09.09.2024 № 431; ПКУ ст. 266")
        .from_year_start(&[TaxPeriodKind::Year], PreStart::Include /* the tax is of the objects (land, cars, real estate) for the whole year, not of the turnovers of the books */)
        // The amendments of № 431 of 09.09.2024 apply from the returns for 2025 (`valid_from`
        // unverified).
        .valid_from(module_sdk_ledger::kernel::period!(2025, 12))
        // Due «щороку до 20 лютого» (пп. 266.7.5 ПКУ): the norm
        // `localtax.property_transport_declaration_deadline`.
        .deadline(
            &[TaxPeriodKind::Year],
            Term::DayOfYearInForce(PROPERTY_TRANSPORT_DECLARATION_DEADLINE),
            "",
        )
        .annex(RESIDENTIAL)
        .annex(NON_RESIDENTIAL)
        .keyed_by(&["community"])
        .param(common::community_param())
        .param(common::date_params()[0].clone())
        .param(common::date_params()[1].clone())
        .source(PROPERTY, json!({}))
        .check(Check::new(
            "R061G3 = sum(J0312208.R03G22)",
            "Рядок 6.1 = сума графи 22 рядка 3 розділу I додатків 2",
        ))
        .check(Check::new(
            "R051G3 = sum(J0312108.R03G23)",
            "Рядок 5.1 = сума графи 23 рядка 3 розділу I додатків 1",
        ));
    cells::j0302108::describe(package)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        // Filed by legal entities: the property tax of a natural person is computed by the tax authority (пп. 266.7.1, 266.7.5 ПКУ).
        package().for_payer(PayerKind::Legal),
        fill,
    ));
}

/// The communities served by the tax office of `community` (the same reference or code).
fn same_office(all: &[Community], community: &Community) -> Vec<Community> {
    let key = |c: &Community| c.tax_office.as_ref().map(|v| v.to_string());
    let mut out: Vec<Community> = all
        .iter()
        .filter(|c| c.id == community.id || (key(c).is_some() && key(c) == key(community)))
        .cloned()
        .collect();
    out.sort_by_cached_key(|c| (c.katottg, module_sdk_ledger::catalog::uk_sort_key(&c.name)));
    out
}

/// The annex figures that the main form sums (рядки 5.1–5.4, 6.1–6.4), from column 3: рядок 3 (the
/// year's sum due) and the clarification lines «до збільшення» (5), «до зменшення» (6) and the fine
/// (7).
#[derive(Debug, Clone, Copy, Default)]
struct AnnexTotals {
    /// How many annexes of the kind the return has.
    annexes: u32,
    due: Amount,
    increase: Amount,
    decrease: Amount,
    fine: Amount,
}

impl AnnexTotals {
    fn add(&mut self, cells: [Option<Dec2>; 4]) {
        let amount = |c: Option<Dec2>| match c {
            Some(v) => Amount::new(v.decimal()),
            None => Amount::ZERO,
        };
        self.due += amount(cells[0]);
        self.increase += amount(cells[1]);
        self.decrease += amount(cells[2]);
        self.fine += amount(cells[3]);
    }
}

/// The marks of an annex clarification (the community from the previous return).
struct AnnexClarification {
    prev: PreviousForm,
    /// The self-correction fine (п. 50.1 ПКУ): a share of the increase that corrects an error
    /// (рядок 5.2) in the quarters whose payment deadline has passed.
    fine: SelfCorrectionFine,
    /// The columns «рік, I–IV квартал»: the parts due to the change of the objects (рядок 5.1,
    /// п. 50.4 ПКУ) and the payment deadlines. The year column sums the quarters; a quarter is
    /// measured against the annex as its objects stood when the return was filed.
    columns: AnnexColumns,
}

/// The columns of an annex's clarification lines.
#[derive(Clone, Copy)]
struct AnnexColumns {
    year: AnnexColumn,
    q1: AnnexColumn,
    q2: AnnexColumn,
    q3: AnnexColumn,
    q4: AnnexColumn,
}

/// A column's [`ObjectPart`] and its quarter's payment deadline (`None` for the year).
#[derive(Clone, Copy)]
struct AnnexColumn {
    object: ObjectPart,
    due: Option<NaiveDate>,
}

/// Fills one community's annex, J0312108 (житлова; графа 16 is the надбавка of пп. 266.7.1-1 ПКУ,
/// and the columns after it shift by one) or J0312208 (нежитлова): the object rows, рядок 2.0
/// «Усього», рядок 3 «Нараховано на рік» and the clarification lines. The call names the fields
/// that differ between the two forms: the annual sum, the relief (code, percent, from, to, sum),
/// the sum due and quarters I–IV, each with its column of рядок 2 (and of рядок 3 for the sum due
/// and the quarters).
macro_rules! estate_annex {
    (
        $form:ident, $required:ident, $num:expr, $req:expr, $community:expr, $rows:expr,
        $clarification:expr,
        $(surcharge: ($sur:ident, $sur_total:ident),)?
        annual: ($annual:ident, $annual_total:ident),
        relief: ($code:ident, $pct:ident, $rel_from:ident, $rel_to:ident, $rel:ident, $rel_total:ident),
        due: ($due:ident, $due_total:ident, $due_year:ident),
        quarters: [$(($q:ident, $q_total:ident, $q_year:ident)),+],
        clarify: [$(($cur:ident, $prev:ident, $inc:ident, $obj:ident, $oth:ident, $dec:ident, $fine:ident, $part:ident)),+]
    ) => {{
        let req: &FillRequest = $req;
        let community: &Community = $community;
        let rows: &[&EstateYear] = $rows;
        let year = req.period.year_of().get();
        let mut f = $form::new($required {
            HNY: req.sequence.into(),
            HNUM: $num.into(),
            R03G2: year.into(),
        });
        f.HKATOTTG = Some(community.katottg.as_str().to_string());
        if req.state == DocState::Clarifying {
            f.HZYP = Some(year.into());
            f.HNUM_U = req.corrected_number();
        }
        let mut area = SquareMeters::ZERO;
        let (mut annual, mut relief, mut due) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        $(let _ = stringify!($sur); let mut surcharge = Amount::ZERO;)?
        let mut quarters = [Amount::ZERO; 4];
        // The table rows are numbered from 1.
        for (r, y) in (1u32..).zip(rows.iter()) {
            let e = &y.estate;
            // The card keeps the class as 4 digits of НК 018:2023 (the invariants of `RealEstate`).
            let class = e.class.parse::<u32>().map_err(|_| {
                Error::business(format!(
                    "Клас будівлі «{}» об'єкта «{}» — не 4 цифри за НК 018:2023: виправте картку об'єкта",
                    e.class, e.name
                ))
            })?;
            f.T1RXXXXG2.set(r, class);
            put(&mut f.T1RXXXXG3S, r, e.katottg.as_ref().map(|k| k.as_str()));
            put_text(&mut f.T1RXXXXG4S, r, &e.address);
            put_text(&mut f.T1RXXXXG5S, r, &e.registry_number);
            f.T1RXXXXG6D.set(r, e.owned_from);
            put(&mut f.T1RXXXXG7D, r, e.owned_to.filter(|t| t.year() == year));
            f.T1RXXXXG8S.set(r, e.share_text.as_str());
            f.T1RXXXXG9
                .set(r, fixed::<4>(y.area.value().decimal(), "Площа об'єкта, м²")?);
            // кількість місяців володіння за кварталами I–IV (графи 10–13)
            for (col, n) in [
                &mut f.T1RXXXXG10,
                &mut f.T1RXXXXG11,
                &mut f.T1RXXXXG12,
                &mut f.T1RXXXXG13,
            ]
            .into_iter()
            .zip(y.quarter_months)
            {
                if n > 0 {
                    col.set(r, n);
                }
            }
            f.T1RXXXXG14.set(r, fixed::<4>(y.rate.value(), "Ставка податку")?);
            f.T1RXXXXG15
                .set(r, whole_uah(y.min_wage.decimal(), "Мінімальна заробітна плата")?);
            $(
                // J0312108: к. 16 is the surcharge of 25 000 грн (пп. 266.7.1-1), к. 17 the annual
                // sum with it.
                if !y.surcharge.is_zero() {
                    f.$sur.set(r, whole_uah(y.surcharge.decimal(), "Надбавка")?);
                }
                surcharge += y.surcharge;
            )?
            put_amount(&mut f.$annual, r, y.annual);
            if let Some(rel) = &y.relief {
                if !rel.code.is_empty() {
                    f.$code.set(r, Int::code(rel.code.as_str()));
                }
                f.$pct.set(r, fixed::<2>(rel.percent.value(), "Розмір пільги, %")?);
                f.$rel_from.set(r, rel.from);
                f.$rel_to.set(r, rel.to);
                put_amount(&mut f.$rel, r, rel.amount);
                relief += rel.amount;
            }
            put_amount(&mut f.$due, r, y.due);
            for (col, (sum, v)) in [$(&mut f.$q),+]
                .into_iter()
                .zip(quarters.iter_mut().zip(y.quarters))
            {
                put_amount(col, r, v);
                *sum += v;
            }
            area += y.area;
            annual += y.annual;
            due += y.due;
        }
        // рядок 2.0 «Усього» і рядок 3 «Нараховано на рік» the area of the declarant to the
        // hundredth of a м² (DGdecimal2)
        f.R02G9 = Some(Dec2::from(Amount::new(area.value().decimal())));
        $(
            if !surcharge.is_zero() {
                f.$sur_total = Some(whole_uah(surcharge.decimal(), "Надбавка")?);
            }
        )?
        f.$annual_total = nonzero(annual);
        f.$rel_total = nonzero(relief);
        f.$due_total = nonzero(due);
        f.$due_year = nonzero(due);
        for ((total, in_year), v) in [$((&mut f.$q_total, &mut f.$q_year)),+]
            .into_iter()
            .zip(quarters)
        {
            *total = nonzero(v);
            *in_year = nonzero(v);
        }
        let clarification: Option<AnnexClarification> = $clarification;
        let mut base = super::common::FineBase::default();
        if let Some(c) = clarification {
            let columns = vec![$(
                ClarifyColumn {
                    current: f.$cur,
                    filed: $form::$cur,
                    previous: &mut f.$prev,
                    increase: &mut f.$inc,
                    split: Some([&mut f.$obj, &mut f.$oth]),
                    decrease: &mut f.$dec,
                    fine: Some(&mut f.$fine),
                    object: c.columns.$part.object,
                    due: c.columns.$part.due,
                }
            ),+];
            let years = ClarifyYears {
                previous: None,
                increase: Some(&mut f.R05G2),
                increase_other: Some(&mut f.R052G2),
                decrease: Some(&mut f.R06G2),
            };
            base = clarify(columns, years, &c.prev, &c.fine, year)?;
        }
        let totals = [f.$due_year, f.R05G3, f.R06G3, f.R07G3];
        Ok::<_, Error>((f, totals, base))
    }};
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let asked = CommunityRequest::read(ctx, req)?;
    let year = req.period.year_of();
    let served = served_with(ctx, &asked.community)?;
    let served_ids: Vec<Ref<TerritorialCommunity>> = served.iter().map(|c| c.id).collect();
    let (estates, problems) =
        estate_rows(ctx, &req.org, year, |e| served_ids.contains(&e.community))?;
    let clarification = Clarification::load(ctx, req, &served_ids)?;
    let filed = clarification.as_ref().and(req.previous.as_ref());
    let filed_annexes: Vec<&PreviousForm> = filed.map_or_else(Vec::new, |previous| {
        [EstateKind::Residential, EstateKind::NonResidential]
            .into_iter()
            .flat_map(|kind| previous.forms_of(kind.annex_code()))
            .collect()
    });
    if estates.is_empty() && problems.is_empty() && filed_annexes.is_empty() {
        return Err(Error::business(format!(
            "У громаді «{}» немає об'єктів нерухомості організації, що оподатковуються у {} році: декларацію не подають",
            asked.community.name,
            year.get()
        )));
    }

    let mut main = J0302108::new(J0302108Required {
        HNY: req.sequence.into(),
    });
    fill_dates(&mut main, req, &asked, &estates);
    let served = with_filed(ctx, served, &filed_annexes)?;
    let mut annexes = Annexes::default();
    for community in &served {
        for kind in [EstateKind::Residential, EstateKind::NonResidential] {
            annexes.add(req, community, kind, &estates, clarification.as_ref())?;
        }
    }
    annexes.fill_main(&mut main);

    let mut filled = Filled::new(main);
    for form in annexes.forms {
        filled = filled.annex(form);
    }
    let mut filled = to_office_of(ctx, &asked.community, filled);
    for problem in problems {
        filled = filled.error("community.propertyRates", problem.message());
    }
    if let Some(notice) = common::no_number_notice(req) {
        filled = filled.notice(notice);
    }
    if let Some(left_out) = annexes
        .fine
        .notice(annexes.residential.fine + annexes.other.fine)
    {
        filled = filled.notice(left_out);
    }
    if let Some(late) =
        common::new_after_deadline_warning(ctx, req, &package(), "категорія 106.07, № 31297")?
    {
        filled = filled.notice(late);
    }
    Ok(filled)
}

/// The communities served by the tax office of `community`, itself included: one return covers
/// them all.
fn served_with(ctx: &ReadCtx<'_>, community: &Community) -> Result<Vec<Community>> {
    let all: Vec<Community> = ctx
        .catalog_items(TerritorialCommunity::CODE, None)?
        .iter()
        .map(Community::from_item)
        .collect::<Result<_>>()?;
    Ok(same_office(&all, community))
}

/// The communities of the return and those of the annexes of the filed one, which may have moved to
/// another tax office since: their annexes go down to zero.
fn with_filed(
    ctx: &ReadCtx<'_>,
    mut served: Vec<Community>,
    filed: &[&PreviousForm],
) -> Result<Vec<Community>> {
    let codes = filed.iter().filter_map(|f| community_of_annex(f));
    let missing: Vec<&str> = codes
        .filter(|code| !served.iter().any(|c| c.katottg.as_str() == *code))
        .collect();
    if missing.is_empty() {
        return Ok(served);
    }
    for item in ctx.catalog_items(TerritorialCommunity::CODE, None)? {
        let community = Community::from_item(&item)?;
        if missing.contains(&community.katottg.as_str())
            && !served.iter().any(|c| c.katottg == community.katottg)
        {
            served.push(community);
        }
    }
    Ok(served)
}

/// The КАТОТТГ code of the community of a filed annex.
fn community_of_annex(form: &PreviousForm) -> Option<&str> {
    form.text(J0312108::HKATOTTG.name())
}

/// The dates «починаючи з» and «з урахуванням уточнень з» and the year a clarifying return
/// corrects.
fn fill_dates(
    main: &mut J0302108,
    req: &FillRequest,
    asked: &CommunityRequest,
    estates: &[EstateYear],
) {
    let year = req.period.year_of().get();
    let from = asked
        .from
        .or_else(|| common::all_new_since(estates.iter().map(|y| y.estate.owned_from), year));
    main.HDAY2 = day_of(from);
    main.HMONTH2 = month_text_of(from);

    // «з урахуванням уточнень з» of a clarifying declaration left empty: the day an object arose
    // or ended after the filed declaration (ЗІР 106.07 № 31297)
    let changes = asked.changes.or_else(|| {
        common::changes_after_filed(
            req,
            estates
                .iter()
                .flat_map(|y| std::iter::once(y.estate.owned_from).chain(y.estate.owned_to)),
        )
    });
    main.HDAY1 = day_of(changes);
    main.HMONTH1 = month_text_of(changes);

    if req.state == DocState::Clarifying {
        main.HZYP = Some(year.into());
        main.HNUM_U = req.corrected_number();
    }
}

/// The two kinds of real estate, each with its own annex and its own lines of the main form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EstateKind {
    /// Житлова нерухомість: J0312108.
    Residential,
    /// Нежитлова нерухомість: J0312208.
    NonResidential,
}

impl EstateKind {
    fn annex_code(self) -> &'static str {
        match self {
            EstateKind::Residential => RESIDENTIAL,
            EstateKind::NonResidential => NON_RESIDENTIAL,
        }
    }

    /// Whether the object goes to the annex of this kind for `community`.
    fn takes(self, community: &Community, object: &EstateYear) -> bool {
        object.estate.community == community.id
            && object.estate.residential == (self == EstateKind::Residential)
    }
}

/// What a clarifying return compares and how it fines the difference (рядки 4–7 of the annexes).
struct Clarification {
    /// The objects as they stood when the declaration was filed (рядок 5.1 / 5.2).
    filed: Vec<EstateYear>,
    fine: SelfCorrectionFine,
    /// The payment deadlines of the quarterly advances (пп. 266.10.1 «б» ПКУ): the fine of п. 50.1
    /// applies only to the quarters whose advance was due before the clarification.
    dues: [Option<NaiveDate>; 4],
}

impl Clarification {
    /// `None` for a return that is not a clarifying one.
    fn load(
        ctx: &ReadCtx<'_>,
        req: &FillRequest,
        communities: &[Ref<TerritorialCommunity>],
    ) -> Result<Option<Self>> {
        if req.state != DocState::Clarifying {
            return Ok(None);
        }
        let year = req.period.year_of();
        let filed = match &req.previous {
            Some(previous) => estates_as_filed(
                ctx,
                &req.org,
                year,
                |e| communities.contains(&e.community),
                previous.d_fill,
            )?,
            None => Vec::new(),
        };
        let cal = NormCalendar::load(ctx)?;
        Ok(Some(Clarification {
            filed,
            fine: SelfCorrectionFine::of(ctx, req.state, req.today)?,
            dues: quarter_advance_dues(ctx, &cal, year)?,
        }))
    }

    /// The comparison of the community's annex with the same annex of the previous return, with
    /// zero if that return had none; `None` without a previous return.
    fn of_annex(
        &self,
        req: &FillRequest,
        community: &Community,
        kind: EstateKind,
    ) -> Option<AnnexClarification> {
        req.previous.as_ref()?;
        // An annex the filed return did not have: every sum of it is an increase from zero.
        let prev = match filed_annex(req, community, kind) {
            Some(annex) => annex.clone(),
            None => PreviousForm::default(),
        };

        let mut as_filed = [Amount::ZERO; 4];
        for object in self.filed.iter().filter(|y| kind.takes(community, y)) {
            for (total, sum) in as_filed.iter_mut().zip(object.quarters) {
                *total += sum;
            }
        }
        let [q1, q2, q3, q4] = as_filed.map(ObjectPart::AsFiled);
        let [d1, d2, d3, d4] = self.dues;
        let column = |object, due| AnnexColumn { object, due };
        Some(AnnexClarification {
            prev,
            fine: self.fine,
            columns: AnnexColumns {
                year: column(ObjectPart::SumOfColumns, None),
                q1: column(q1, d1),
                q2: column(q2, d2),
                q3: column(q3, d3),
                q4: column(q4, d4),
            },
        })
    }
}

/// The annex of the community and the kind in the previous return.
fn filed_annex<'a>(
    req: &'a FillRequest,
    community: &Community,
    kind: EstateKind,
) -> Option<&'a PreviousForm> {
    req.previous
        .as_ref()?
        .forms_of(kind.annex_code())
        .find(|f| community_of_annex(f) == Some(community.katottg.as_str()))
}

/// The filled annexes and what the main form takes from them.
#[derive(Default)]
struct Annexes {
    forms: Vec<FormData>,
    residential: AnnexTotals,
    other: AnnexTotals,
    fine: FineLeftOut,
}

/// The filled annex of one community: the form, the figures of the main form and the base of the
/// fine.
struct Annex {
    form: FormData,
    figures: [Option<Dec2>; 4],
    fine_base: common::FineBase,
}

impl Annexes {
    /// Adds the annex of the community for the objects of one kind. Without objects there is one
    /// only if the return being clarified had it: it goes down to zero.
    fn add(
        &mut self,
        req: &FillRequest,
        community: &Community,
        kind: EstateKind,
        estates: &[EstateYear],
        clarification: Option<&Clarification>,
    ) -> Result<()> {
        let rows: Vec<&EstateYear> = estates
            .iter()
            .filter(|y| kind.takes(community, y))
            .collect();
        let filed = clarification.and_then(|_| filed_annex(req, community, kind));
        if rows.is_empty() && filed.is_none() {
            return Ok(());
        }

        let compared = clarification.and_then(|c| c.of_annex(req, community, kind));
        let (totals, fill): (_, FillAnnex) = match kind {
            EstateKind::Residential => (&mut self.residential, residential_annex),
            EstateKind::NonResidential => (&mut self.other, non_residential_annex),
        };
        let number = totals.annexes + 1;
        let annex = fill(req, community, number, &rows, compared)?;
        totals.add(annex.figures);
        totals.annexes = number;
        if let Some(c) = clarification {
            self.fine.add(c.fine, annex.fine_base);
        }
        self.forms.push(annex.form.with_doc_count(number));
        Ok(())
    }

    /// The main form: the annex totals by kind (рядки 5.1–5.4, 6.1–6.4, 7).
    fn fill_main(&self, main: &mut J0302108) {
        main.R051G3 = nonzero(self.residential.due);
        main.R052G3 = nonzero(self.residential.increase);
        main.R053G3 = nonzero(self.residential.decrease);
        main.R054G3 = nonzero(self.residential.fine);
        main.R061G3 = nonzero(self.other.due);
        main.R062G3 = nonzero(self.other.increase);
        main.R063G3 = nonzero(self.other.decrease);
        main.R064G3 = nonzero(self.other.fine);

        let count = |annexes: u32| (annexes > 0).then(|| annexes.into());
        main.R07G1 = count(self.residential.annexes);
        main.R07G2 = count(self.other.annexes);
    }
}

type FillAnnex =
    fn(&FillRequest, &Community, u32, &[&EstateYear], Option<AnnexClarification>) -> Result<Annex>;

/// J0312108 of a community, number `number`.
fn residential_annex(
    req: &FillRequest,
    community: &Community,
    number: u32,
    rows: &[&EstateYear],
    clarification: Option<AnnexClarification>,
) -> Result<Annex> {
    let (form, figures, fine_base) = estate_annex!(
        J0312108, J0312108Required, number, req, community, rows, clarification,
        surcharge: (T1RXXXXG16, R02G16),
        annual: (T1RXXXXG17, R02G17),
        relief: (T1RXXXXG18, T1RXXXXG19, T1RXXXXG20D, T1RXXXXG21D, T1RXXXXG22, R02G22),
        due: (T1RXXXXG23, R02G23, R03G23),
        quarters: [
            (T1RXXXXG24, R02G24, R03G24),
            (T1RXXXXG25, R02G25, R03G25),
            (T1RXXXXG26, R02G26, R03G26),
            (T1RXXXXG27, R02G27, R03G27)
        ],
        clarify: [
            (R03G23, R04G3, R05G3, R051G3, R052G3, R06G3, R07G3, year),
            (R03G24, R04G4, R05G4, R051G4, R052G4, R06G4, R07G4, q1),
            (R03G25, R04G5, R05G5, R051G5, R052G5, R06G5, R07G5, q2),
            (R03G26, R04G6, R05G6, R051G6, R052G6, R06G6, R07G6, q3),
            (R03G27, R04G7, R05G7, R051G7, R052G7, R06G7, R07G7, q4)
        ]
    )?;
    Ok(Annex {
        form: form.into(),
        figures,
        fine_base,
    })
}

/// J0312208 of a community, number `number`.
fn non_residential_annex(
    req: &FillRequest,
    community: &Community,
    number: u32,
    rows: &[&EstateYear],
    clarification: Option<AnnexClarification>,
) -> Result<Annex> {
    let (form, figures, fine_base) = estate_annex!(
        J0312208, J0312208Required, number, req, community, rows, clarification,
        annual: (T1RXXXXG16, R02G16),
        relief: (T1RXXXXG17, T1RXXXXG18, T1RXXXXG19D, T1RXXXXG20D, T1RXXXXG21, R02G21),
        due: (T1RXXXXG22, R02G22, R03G22),
        quarters: [
            (T1RXXXXG23, R02G23, R03G23),
            (T1RXXXXG24, R02G24, R03G24),
            (T1RXXXXG25, R02G25, R03G25),
            (T1RXXXXG26, R02G26, R03G26)
        ],
        clarify: [
            (R03G22, R04G3, R05G3, R051G3, R052G3, R06G3, R07G3, year),
            (R03G23, R04G4, R05G4, R051G4, R052G4, R06G4, R07G4, q1),
            (R03G24, R04G5, R05G5, R051G5, R052G5, R06G5, R07G5, q2),
            (R03G25, R04G6, R05G6, R051G6, R052G6, R06G6, R07G6, q3),
            (R03G26, R04G7, R05G7, R051G7, R052G7, R06G7, R07G7, q4)
        ]
    )?;
    Ok(Annex {
        form: form.into(),
        figures,
        fine_base,
    })
}

/// The part of рядок 5.2 the fine of рядок 7 leaves out: the quarters whose advance is not due yet.
#[derive(Default)]
struct FineLeftOut {
    not_due: Amount,
    /// The fine by the formula of ЗІР 106.07 № 41148, over all the quarters.
    of_all_quarters: Amount,
    /// The fine of what is left out.
    skipped: Amount,
}

impl FineLeftOut {
    fn add(&mut self, fine: SelfCorrectionFine, base: common::FineBase) {
        self.not_due += base.not_due;
        self.of_all_quarters += fine.amount_of(base.fined + base.not_due);
        self.skipped = fine.amount_of(self.not_due);
    }

    /// ЗІР 106.07 № 41148 counts the fine of рядок 7 over all the quarters (графи 4–7 of рядок 5.2)
    /// and says nothing about the payment deadline: the accountant sees what the program left out
    /// and why. `fined` is the fine the annexes hold.
    fn notice(&self, fined: Amount) -> Option<Notice> {
        if !self.skipped.is_positive() {
            return None;
        }
        Some(Notice::new(
            LocaltaxNotice::SelfCorrectionFineDueQuarters,
            format!(
                "Штраф самостійного виправлення (рядок 7 додатків) — {}: лише за квартали, строк сплати авансового внеску яких на день подання минув. За квартали, строк сплати яких ще не настав, недоплати немає (п. 50.1 ПКУ: штраф — «від такої суми» недоплати), тому {} з рядка 5.2 без штрафу. ЗІР 106.07 № 41148 рахує штраф з граф 4–7 рядка 5.2 усіх кварталів — за цією відповіддю було б {}",
                module_sdk_ledger::kernel::format_amount_ua(fined),
                module_sdk_ledger::kernel::format_amount_ua(self.not_due),
                module_sdk_ledger::kernel::format_amount_ua(self.of_all_quarters)
            ),
        ))
    }
}
