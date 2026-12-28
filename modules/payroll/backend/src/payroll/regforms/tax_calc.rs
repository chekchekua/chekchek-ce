//! The data of a month's tax calculation ([`TaxCalc::build`]). The month's posted documents (the
//! monthly payroll, the separate accruals: vacation pay, dismissal, first half; and the civil-law
//! acts) give the rows of Д1 (ESV by person × category × month of action × accrual type) and of 4ДФ
//! (income, PDFO and military levy by person × income code). The month's payments give columns 3,
//! 4, 5 of 4ДФ, the paid income and the taxes withheld on payment (пп. 168.1.2 ПКУ); a salary paid
//! in term in the next month goes to the month it was accrued for ([`df_payment_month`]). A payment
//! pays every accrual document of its month, as «Заповнити» fills it ([`paid_columns`]).

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldId;
use module_sdk_ledger::typed::TypedRow as _;

use crate::hr::{AbsenceKind, Absences, headcount};
use crate::payroll::calc::taxes::{PartRates, row_term};
use crate::payroll::calc::{ACCRUAL_DOC, AccrualRow, doc_period};
use crate::payroll::documents::gph_act::GPH_ACT;
use crate::payroll::documents::interim::INTERIM_TYPES;
use crate::payroll::domain::rules::{PspSize, split_by_weights};
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, ExemptRule, Kinds, Method};
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::model::rates::EsvTariff;
pub use crate::payroll::regforms::paid::{df_payment_month, paid_in_term};
use crate::payroll::regforms::paid::{paid_columns, returned_columns};
use crate::payroll::regforms::{ktn13, transferred};
use crate::payroll::rules::notices::PayrollNotice;

mod d1;
mod df;
mod diia_city;
mod staff;
mod sums;

use d1::Draft;
pub(super) use d1::{Part, Split, wage_category};
pub use df::{OtherIncome, SELF_EMPLOYED_CODE, other_income_rows};
use diia_city::Surcharges;
use staff::{ReportMonth, Staff};
use sums::MonthSums;

/// Why a Д1 row for an earlier month changes that month's wages. Порядок № 4 (ред. № 243), Д1:
/// «Внесення від'ємних значень сум нарахованої заробітної плати (нарахованого доходу) допускається
/// лише у разі відображення: сум перерахунків заробітку (доходу), що пов'язані з уточненням
/// кількості відпрацьованого часу у зв'язку з відпусткою, тимчасовою непрацездатністю, допомоги у
/// зв'язку з вагітністю та пологами, нарахованих у попередніх звітних (податкових) періодах;
/// сторнованих сум відпускних, допомоги з тимчасової непрацездатності та допомоги у зв'язку з
/// вагітністю та пологами …» (zakon.rada.gov.ua z0111-15, ред. від 17.07.2026). The variants are
/// ordered so that the time row comes first and takes the days of the month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Cause {
    /// A recalculation of an earlier month's worked time by a vacation, sickness or maternity leave
    /// posted after that month's payroll (the source of the «Перерахунок минулих періодів» row is
    /// that absence document, `payroll::calc::retro`). A decrease stays negative.
    Time,
    /// Every other accrual. A decrease of an earlier month's wages (a salary order, an error found)
    /// is a row with КТН 3 and sums without a minus.
    Other,
}

impl Cause {
    /// The cause of an accrual row in the Д1 of a later month. A salary recalculation takes it from
    /// its source document. An indexation recalculation of a month whose salary is recalculated
    /// only by the time of such absences (`by_time`) has the same cause, because indexation follows
    /// the month's worked time (абз. 6 п. 4 Порядку № 1078), and so does the difference of a regular
    /// allowance, a part of the same wages.
    fn of(method: Method, source: Option<Id>, absences: &Absences, by_time: bool) -> Self {
        if matches!(method, Method::Indexation | Method::Allowance) && by_time {
            return Cause::Time;
        }
        if method != Method::Retro {
            return Cause::Other;
        }
        let kind = source.and_then(|s| absences.list.iter().find(|a| a.doc == s).map(|a| a.kind));
        match kind {
            Some(k) if Self::time_of(k) => Cause::Time,
            _ => Cause::Other,
        }
    }

    /// The absences whose worked-time recalculation the Порядок lets be negative: a vacation of any
    /// kind, a temporary disability, a maternity leave.
    fn time_of(kind: AbsenceKind) -> bool {
        match kind {
            AbsenceKind::PaidVacation
            | AbsenceKind::UnpaidVacation
            | AbsenceKind::UnpaidMandatory
            | AbsenceKind::ChildCare
            | AbsenceKind::Sick
            | AbsenceKind::Maternity => true,
            AbsenceKind::Suspension
            | AbsenceKind::Mobilization
            | AbsenceKind::MilitaryAverage
            | AbsenceKind::AveragePaid => false,
        }
    }
}

/// A row of annex Д1.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the attributes of a person of a row of table 1 of the Розрахунок (citizenship, sex, main job, part time, disability…): independent columns of the form"
)]
pub struct D1Row {
    pub employee: Id,
    pub rnokpp: String,
    pub last_name: String,
    pub first_name: String,
    pub middle_name: String,
    pub citizen: bool,
    pub female: bool,
    pub category: String,
    pub accrual_type: String,
    pub action: Option<Period>,
    pub sick_days: u32,
    pub unpaid_days: u32,
    pub employed_days: u32,
    pub maternity_days: u32,
    pub accrued: Amount,
    pub within_max: Amount,
    pub min_add: Amount,
    pub esv: Amount,
    /// Графа 21: the main place of work (`EmploymentType::is_main_place`).
    pub main: bool,
    pub part_time: bool,
    /// Графа 26: the contract with non-fixed working hours (ст. 21-1 КЗпП).
    pub nonfixed_hours: bool,
    /// The rate of the ESV of the row (22 %, 8,41 %, 5,3 %, 5,5 %).
    pub rate: Percent,
    /// Which of the rates of ст. 8 Закону № 2464-VI it is in its month of action.
    pub tariff: EsvTariff,
    /// Row of section I (`1.1`…`1.5`).
    pub esv_row: String,
    /// Дія Сіті preferential income of the row (wages, gig fee) within `accrued`.
    pub pref: Amount,
    /// The row carries the minimum contribution for a specialist of a Дія Сіті resident (ч. 14¹
    /// ст. 8 Закону № 2464-VI): графа 17 holds the minimum wage, графа 20 the minimum contribution.
    pub diia: bool,
    /// A row without sums: the person is in labour relations in the month, but nothing was accrued.
    /// It holds only the category, the days in labour relations and the days without pay; графи 16,
    /// 17, 18, 20 stay empty ([`days_only_rows`]).
    pub days_only: bool,
}

/// Д1 графа 09, код типу нарахувань 3: the payer decreased the ESV of an earlier period. The row is
/// outside рядки 1–3 of розділ I and gives рядок 6.1.
pub const DECREASE_KTN: &str = "3";

impl D1Row {
    /// A row of КТН 3: its sums are positive and decrease the ESV of the month.
    pub fn is_decrease(&self) -> bool {
        self.accrual_type == DECREASE_KTN
    }

    /// Makes the row a decrease of an earlier period: КТН 3, the sums without the minus.
    pub(super) fn turn_into_decrease(&mut self) {
        self.accrual_type = DECREASE_KTN.to_string();
        for sum in [
            &mut self.accrued,
            &mut self.within_max,
            &mut self.min_add,
            &mut self.esv,
            &mut self.pref,
        ] {
            *sum = -*sum;
        }
    }

    /// The row has only the difference up to the minimum wage, in графи 18 and 20: графи 16 and 17
    /// are empty (Порядок № 4, перелік КТН, коди 13, 14; a decrease of the difference with КТН 3 —
    /// [`super::ktn13::turn_decrease`]).
    pub fn difference_only(&self) -> bool {
        match self.accrual_type.as_str() {
            "13" | "14" => true,
            DECREASE_KTN => {
                self.accrued.is_zero() && self.within_max.is_zero() && !self.min_add.is_zero()
            }
            _ => false,
        }
    }

    /// The ESV of the row as it changes the ESV charged in the month: negative for КТН 3.
    pub fn signed_esv(&self) -> Amount {
        if self.is_decrease() {
            -self.esv
        } else {
            self.esv
        }
    }

    /// The base within the maximum, signed by its effect on the month's base: negative for КТН 3.
    pub fn signed_within(&self) -> Amount {
        if self.is_decrease() {
            -self.within_max
        } else {
            self.within_max
        }
    }

    /// The minimum-base addition, signed by its effect on the month's base: negative for КТН 3.
    pub fn signed_min_add(&self) -> Amount {
        if self.is_decrease() {
            -self.min_add
        } else {
            self.min_add
        }
    }
}

/// The Д1 row of an accrual, from the section I row of its kind. Sick pay at the employer's expense
/// (рядок 1.3) and at the Pension Fund's expense (рядок 1.4) is one temporary disability benefit
/// with one category (29 / 36) and one day count (графа 12), so it makes one Д1 row for the month
/// (Порядок № 4, Д1: «Суми виплат, нараховані за дні тимчасової непрацездатності … відображаються в
/// окремих рядках з кодами категорій застрахованої особи»; Д1 has no column for the source of the
/// money) **(unverified:** практику ДПС**)**.
pub fn d1_row_group(esv_row: &str) -> String {
    match esv_row {
        "1.4" => "1.3".to_string(),
        other => other.to_string(),
    }
}

/// A row of annex 4ДФ.
#[derive(Debug, Clone, PartialEq)]
pub struct DfRow {
    pub employee: Id,
    pub rnokpp: String,
    /// The natural person the row is of: the РНОКПП, or the person card for a person who refused
    /// the РНОКПП, so that two such persons stay two rows.
    pub person: String,
    pub income_code: IncomeFeature,
    pub accrued: Amount,
    pub paid: Amount,
    pub pdfo_accrued: Amount,
    pub pdfo_paid: Amount,
    pub ml_accrued: Amount,
    pub ml_paid: Amount,
    pub hired: Option<NaiveDate>,
    pub dismissed: Option<NaiveDate>,
    pub psp_code: String,
}

impl DfRow {
    /// The row has only the money the person returned in the month: the columns of the taxes stay
    /// empty (ЗІР 103.25 № 44707).
    pub fn only_returned(&self) -> bool {
        self.paid.is_negative()
            && [
                self.accrued,
                self.pdfo_accrued,
                self.pdfo_paid,
                self.ml_accrued,
                self.ml_paid,
            ]
            .iter()
            .all(|a| a.is_zero())
    }

    pub(super) fn new(employee: Id, rnokpp: &str, income_code: IncomeFeature) -> Self {
        DfRow {
            employee,
            rnokpp: rnokpp.to_string(),
            person: rnokpp.to_string(),
            income_code,
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            pdfo_accrued: Amount::ZERO,
            pdfo_paid: Amount::ZERO,
            ml_accrued: Amount::ZERO,
            ml_paid: Amount::ZERO,
            hired: None,
            dismissed: None,
            psp_code: String::new(),
        }
    }
}

/// The ЄСВ rate of ч. 5 ст. 8 Закону № 2464-VI in force on `date`.
fn general_esv_rate(ctx: &dyn PostingReads, date: NaiveDate) -> Result<Percent> {
    // Before 01.01.2016 not in force: the payroll of those periods is refused.
    keys::ESV_RATE
        .on(ctx, date)?
        .ok_or_else(|| Error::business(keys::PAYROLL_BEFORE_2016))
}

/// An individual in Д1 with no «Стать» on the card counts as a man, and the export is rejected.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SexUnset {
    pub name: String,
    /// The individual's card, which the notice links to.
    pub person: Id,
}

/// The notices about individuals without «Стать» (`payroll.person_sex_unknown`), one per individual
/// with a link to the card. `rows` says where the form uses the sex («У Д1 (графа 06)»).
pub fn sex_notices(unset: &[SexUnset], rows: &str) -> Vec<Notice> {
    let mut seen = BTreeSet::new();
    unset
        .iter()
        .filter(|u| seen.insert(u.person))
        .map(|u| {
            Notice::new(
                PayrollNotice::PersonSexUnknown,
                format!(
                    "Стать невідома: у картці фізичної особи «{}» не вказано стать, а РНОКПП немає або він не проходить перевірку контрольної цифри. {rows} стать обов'язкова, вигадувати її не можна. Заповніть «Стать» у картці і сформуйте розрахунок знову",
                    u.name
                ),
            )
            .link(module_sdk_ledger::Link::Catalog {
                catalog_type: module_sdk_ledger::people::PERSON.to_string(),
                id: u.person,
            })
        })
        .collect()
}

/// The data of J0500111 for a month.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaxCalc {
    /// Section I of the return, рядки 1.1–1.5: the month's ESV-able accruals by the row of their
    /// kind (`esvRow`). Sick pay from both sources makes one Д1 row ([`d1_row_group`]), so рядки
    /// 1.3 і 1.4 come from here, not from the Д1 rows.
    pub section1: BTreeMap<String, Amount>,
    pub d1: Vec<D1Row>,
    pub df: Vec<DfRow>,
    /// The month's ЄСВ rate of ч. 5 ст. 8 Закону № 2464-VI (`esv_rate`), for the ESV that the
    /// Pension Fund did not receive because of the preferential rate (п. 9-7 розд. VIII).
    pub esv_rate: Percent,
    /// Average number of staff (рядок 091, [`crate::hr::queries::headcount`]).
    pub average_staff: i64,
    pub average_staff_disabled: i64,
    /// Persons with wages accrued in the month (рядок 092; J0500110 — рядок 103).
    pub wage_persons: i64,
    /// Of them women and men (J0500110 рядки 106, 107).
    pub wage_women: i64,
    pub wage_men: i64,
    /// Д1 individuals whose card has no sex; the form warns about them ([`sex_notices`]).
    pub sex_unset: Vec<SexUnset>,
    /// Staff on the list on the last day of the month (J0500110 рядок 102).
    pub staff_on_last_day: i64,
    /// No monthly payroll of the month is posted: a Д1 of rows without sums only may mean the
    /// payroll was forgotten (the form warns).
    pub payroll_missing: bool,
    /// The 4ДФ notices: about income outside the payroll ([`other_income_rows`]: a warning for a
    /// ФОП without confirmation of registration, п. 177.8 ПКУ; an error for an individual without a
    /// РНОКПП, because the row cannot be filed), and about the paid and transferred columns.
    pub df_notices: Vec<Notice>,
    /// The part of [`TaxCalc::df`] and of the notices that is outside the payroll.
    pub other: OtherIncome,
}

/// The social tax benefit code in 4ДФ графа 9 (01: 100 %, 02: 150 %, 03: 200 %, 04: на дітей;
/// unverified against the filing procedure of № 4 у ред. № 243).
pub fn psp_code(kind: &str) -> &'static str {
    match PspSize::of_code(kind) {
        PspSize::Basic => "01",
        PspSize::Children => "04",
        PspSize::Children150 | PspSize::P150 => "02",
        PspSize::P200 => "03",
    }
}

pub(super) fn posted(
    ctx: &ReadCtx<'_>,
    org: &Id,
    types: &[&str],
    p: Period,
) -> Result<Vec<Document>> {
    let types: Vec<String> = types
        .iter()
        .filter(|t| ctx.app().document_meta(t).is_some())
        .map(|t| t.to_string())
        .collect();
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        from: Some(p.first_day()),
        to: Some(p.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    Ok(docs)
}

/// The accrual documents of a month: the monthly payroll of the month, the separate accruals
/// and the civil-law acts dated in it.
pub fn month_documents(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Vec<Document>> {
    let mut types = vec![ACCRUAL_DOC, GPH_ACT];
    types.extend(INTERIM_TYPES.iter().copied());
    let mut out = Vec::new();
    for d in posted(ctx, org, &types, p)? {
        if d.doc_type != ACCRUAL_DOC || doc_period(&d)? == Some(p) {
            out.push(d);
        }
    }
    Ok(out)
}

/// A payroll document row's amount by its field: zero if blank, an error naming the field if
/// damaged.
pub(super) fn amount_of(r: &Row, field: FieldId<Amount, impl Sized>) -> Result<Amount> {
    r.read_or_default(field)
}

impl TaxCalc {
    /// Builds the data of the month from the posted documents.
    pub fn build(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Self> {
        let kinds = Kinds::load(ctx)?;
        let absences = Absences::load(ctx, org, None)?;
        let docs = month_documents(ctx, org, p)?;
        let month = ReportMonth {
            ctx,
            org,
            p,
            kinds: &kinds,
            absences: &absences,
        };
        let Accrued {
            mut staff,
            mut sums,
            d1,
            surcharges,
        } = Accrued::read(month, &docs)?;
        let d1 = finished_d1(d1, p);

        // Графа 3, and графи 4, 5 by the actual transfer to the budget.
        let paid = paid_columns(ctx, org, p, &kinds, &mut sums.df)?;
        returned_columns(ctx, org, p, &kinds, &mut sums.df)?;
        let transferred = transferred::transferred_columns(ctx, org, p, &kinds)?;
        transferred::apply(ctx, &mut sums.df, &transferred)?;
        let mut df: Vec<DfRow> = sums.df.into_values().collect();
        df::add_card_columns(&mut df, &sums.psp_kind, &mut staff, p)?;
        let mut df = df::merge_by_person(df);
        surcharges.apply_to_df(&mut df, &sums.df_pref, &mut staff)?;
        df::drop_empty(&mut df);
        // The income outside the payroll: the ФОП (ознака 157), the dividends (ознака 109), the
        // interest of the lenders.
        let mut other = other_income_rows(ctx, org, p)?;
        transferred::apply_to_other(&mut other, &transferred);
        df::add_other(&mut df, other.rows.clone());
        df.sort_by_key(|r| (r.rnokpp.clone(), r.income_code));

        let headcount = headcount(ctx, org, p)?;
        let wage_persons = df::WagePersons::count(&df, &staff)?;
        Ok(TaxCalc {
            section1: sums.section1,
            sex_unset: sex_unset(&d1, &staff)?,
            d1,
            df,
            esv_rate: general_esv_rate(ctx, p.first_day())?,
            average_staff: headcount.average_rounded(),
            average_staff_disabled: headcount.disabled(),
            wage_persons: wage_persons.all(),
            wage_women: wage_persons.women,
            wage_men: wage_persons.men,
            staff_on_last_day: headcount.on_last_day(),
            payroll_missing: !docs.iter().any(|d| d.doc_type == ACCRUAL_DOC),
            df_notices: other
                .notices
                .iter()
                .cloned()
                .chain(paid.warnings)
                .chain(transferred.warnings)
                .collect(),
            other,
        })
    }
}

/// What the accrual documents of a month give before its payments and transfers to the budget: the
/// sums of their rows and the rows of Д1. It reads the documents of the month alone.
struct Accrued<'a, 'r> {
    staff: Staff<'a, 'r>,
    sums: MonthSums,
    d1: Vec<Draft>,
    surcharges: Surcharges,
}

impl<'a, 'r> Accrued<'a, 'r> {
    fn read(month: ReportMonth<'a, 'r>, docs: &[Document]) -> Result<Self> {
        let mut staff = Staff::new(month.ctx, month.org);
        let mut sums = MonthSums::read(month, docs, &mut staff)?;

        let mut d1 = d1::rows(month, &sums, &mut staff)?;
        let surcharges = Surcharges::read(month)?;
        surcharges.apply_to_d1(month, &mut d1, &staff)?;
        d1::mark_pay_after_dismissal(&mut d1, &staff, month.p)?;
        d1::turn_decreases(&mut d1, &mut sums.section1, month.p);
        Ok(Accrued {
            staff,
            sums,
            d1,
            surcharges,
        })
    }
}

/// The accrued pay of a month as [`TaxCalc`] has it, for a reader that needs no annex: section I
/// and the persons with wages. The columns of the payments and of the transfers to the budget
/// change neither, and the transfers read every month since the start of the books, so they are not
/// read here.
#[derive(Debug, Clone, PartialEq)]
pub struct AccruedPay {
    /// [`TaxCalc::section1`].
    pub section1: BTreeMap<String, Amount>,
    /// [`TaxCalc::wage_persons`].
    pub wage_persons: i64,
}

impl AccruedPay {
    pub fn read(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Self> {
        let kinds = Kinds::load(ctx)?;
        let absences = Absences::load(ctx, org, None)?;
        let docs = month_documents(ctx, org, p)?;
        let month = ReportMonth {
            ctx,
            org,
            p,
            kinds: &kinds,
            absences: &absences,
        };
        let Accrued {
            mut staff, sums, ..
        } = Accrued::read(month, &docs)?;
        let mut df: Vec<DfRow> = sums.df.into_values().collect();
        df::add_card_columns(&mut df, &sums.psp_kind, &mut staff, p)?;
        let df = df::merge_by_person(df);
        Ok(AccruedPay {
            section1: sums.section1,
            wage_persons: df::WagePersons::count(&df, &staff)?.all(),
        })
    }
}

/// The rows of Д1 in the order of the form, with the addition up to the minimum wage of the
/// reporting month in a row of its own.
fn finished_d1(drafts: Vec<Draft>, p: Period) -> Vec<D1Row> {
    let mut rows: Vec<D1Row> = drafts.into_iter().map(|d| d.row).collect();
    ktn13::split_reporting_month(&mut rows, p);
    for row in &mut rows {
        if let Some(category) = d1::relief_category(&row.category, row.tariff) {
            row.category = category.to_string();
        }
    }
    rows.sort_by_cached_key(|r| {
        (
            uk_sort_key(&r.last_name),
            uk_sort_key(&r.first_name),
            r.rnokpp.clone(),
            r.action,
            r.category.clone(),
            r.accrual_type.clone(),
        )
    });
    rows
}

/// The individuals of Д1 whose card has no sex, by name.
fn sex_unset(d1: &[D1Row], staff: &Staff<'_, '_>) -> Result<Vec<SexUnset>> {
    let mut out = Vec::new();
    for row in d1 {
        let record = staff.get(&row.employee)?;
        if !record.info.sex_known() {
            let name = format!("{} {} {}", row.last_name, row.first_name, row.middle_name);
            out.push(SexUnset {
                name: name.trim().to_string(),
                person: record.emp.person.id(),
            });
        }
    }
    out.sort_by_cached_key(|p| (uk_sort_key(&p.name), p.person));
    out.dedup();
    Ok(out)
}

pub(super) fn allocate(total: Amount, weights: &[Amount]) -> Vec<Amount> {
    if weights.is_empty() {
        return Vec::new();
    }
    let first = || {
        let mut out = vec![Amount::ZERO; weights.len()];
        out[0] = total;
        out
    };
    if weights.iter().all(|w| w.is_zero()) {
        return first();
    }
    if weights.iter().any(|w| w.is_negative()) {
        // Rows of both signs in one month of action: a decrease for an earlier month next to that
        // month's sick or vacation pay accrued now. Each row keeps its own share (its base within
        // the maximum, its ESV at the line's rate): the total divided by the sum of the weights,
        // times the row's weight, with the rounding rest going to the largest row. A zero sum has
        // no ratio, so the total stays with the first row.
        let sum: Amount = weights.iter().copied().sum();
        if sum.is_zero() {
            return first();
        }
        let ratio = total.decimal() / sum.decimal();
        let mut out: Vec<Amount> = weights
            .iter()
            .map(|w| {
                Amount::new((w.decimal() * ratio).round_dp_with_strategy(
                    2,
                    rust_decimal::RoundingStrategy::MidpointAwayFromZero,
                ))
            })
            .collect();
        let rest = total - out.iter().copied().sum::<Amount>();
        // The weights are not empty (above): the largest row exists.
        if let Some(big) = (0..weights.len()).max_by_key(|i| weights[*i].decimal().abs()) {
            out[big] += rest;
        }
        return out;
    }
    split_by_weights(total, weights)
}

/// The 4ДФ rows of an accrual: `(income code, amount)`. A limit with a code of its own
/// ([`ExemptRule`]) gives the exempt part under that code (169 for the aid, 160 for the gifts) and
/// the taxable excess under the code of the kind. Any other kind, the burial aid (code 146) and
/// the insurance (125, 204) included, both for the whole amount, gives the whole amount if its income is reported in 4ДФ (taxable income
/// and the maternity benefit, code 128).
pub fn df_parts(k: &AccrualKind, r: &AccrualRow) -> Vec<(IncomeFeature, Amount)> {
    let mut out = Vec::new();
    let within_limit = match k.exempt {
        Some(ExemptRule::AnnualAid) => Some(IncomeFeature::EXEMPT_AID),
        Some(ExemptRule::MonthlyGifts) => Some(IncomeFeature::GIFT),
        Some(ExemptRule::BurialAid | ExemptRule::Insurance) | None => None,
    };
    if let Some(code) = within_limit {
        if !r.exempt.is_zero() {
            out.push((code, r.exempt));
        }
        let taxable = r.amount - r.exempt;
        if !taxable.is_zero() {
            out.push((k.income_feature, taxable));
        }
    } else if k.pdfo || k.military_levy || k.income_feature == IncomeFeature::MATERNITY {
        out.push((k.income_feature, r.amount));
    }
    out
}

/// Графа 3а of 4ДФ of an accrual: the parts of [`df_parts`], the taxable one with the natural
/// coefficient of п. 164.5 ПКУ (ЗІР 103.25 № 44672) if the income is in kind.
pub fn df_accrued(
    k: &AccrualKind,
    r: &AccrualRow,
    rates: &PartRates,
) -> Vec<(IncomeFeature, Amount)> {
    let excess = r.amount - r.exempt;
    let grossed = if k.pdfo {
        row_term(k, r, rates).pdfo_base
    } else {
        excess
    };
    df_parts(k, r)
        .into_iter()
        .map(|(code, amount)| {
            let taxable = code == k.income_feature;
            let accrued = if taxable {
                amount - excess + grossed
            } else {
                amount
            };
            (code, accrued)
        })
        .collect()
}

/// Values of J0500111 for the report and tests: the computed data of the month.
pub fn tax_calc(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<TaxCalc> {
    TaxCalc::build(ctx, org, p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psp_codes_of_4df() {
        assert_eq!(psp_code("CHILDREN"), "04");
        assert_eq!(psp_code("BASIC"), "01");
        assert_eq!(psp_code("PP_200"), "03");
        assert_eq!(psp_code("STUDENT"), "02");
    }
}
