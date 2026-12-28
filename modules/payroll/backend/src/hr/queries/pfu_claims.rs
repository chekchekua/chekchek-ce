//! The data of sick leaves and maternity leaves for the portal of the Pension Fund: the
//! заява-розрахунок (додаток 1) and the повідомлення про виплату страхових коштів (додаток 2) of
//! the Порядок фінансування страхувальників для надання страхових виплат (постанова правління ПФУ
//! від 19.08.2025 № 28-1, z1476-25, чинний з 07.11.2025). The program does not exchange data with
//! the Fund: the accountant types the rows into the portal.
//!
//! * Section I «Допомога по тимчасовій непрацездатності» (row 1 of the summary): a sick leave with
//!   days at the expense of the Fund. Section IV (row 4): a sick leave for an accident at work or
//!   an occupational disease (ЕЛН codes 11, 12). Section II (row 2): a maternity leave. A sick
//!   leave paid by the employer only (the first five days) needs no claim.
//! * Deadlines: the claim is due «не пізніше 5 робочих днів з дати прийняття рішення
//!   страхувальником про призначення страхової виплати» (п. 4), and the notice «не пізніше 30
//!   календарних днів з дати зарахування страхових коштів на окремий рахунок» (п. 11). Working days
//!   follow the production calendar of the program (martial law: holidays are working days).
//! * «Сума виплати» of the notice is the benefit at the expense of the Fund before the taxes are
//!   withheld (the sum financed). The date is the last posted salary payment of the month in which
//!   the payroll accrued the leave, with a row of the account 663 for the employee. A gig
//!   specialist is code 4 «за цивільно-правовим договором» (графа 6, unverified).
//! * The warnings about the sum at the expense of the Fund are the reasons of tone «warning» in the
//!   stored explanation of that sum in the posted document (`pfuAmount` of a sick leave, `amount`
//!   of a maternity leave): the Fund may finance a different sum (its examples round the daily
//!   payment to the kopeck, round the share of the cap, and compute a specialist of a Дія Сіті
//!   resident from the minimum wage).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::explain::Lookup;
use module_sdk_ledger::explain::Tone;
use module_sdk_ledger::explain::text;
use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use crate::hr::model::calendar::Calendar;
use crate::hr::model::catalogs::employee::{Employee, EmploymentType};
use crate::hr::model::norms::keys;
use crate::hr::model::person::PersonInfo;
use crate::hr::queries::employment::doc_types;
use crate::payroll::{
    AccrualLine, MaternityLeaveHeader, PaymentLine, SalaryPaymentHeader, SickLeaveHeader,
};
use crate::payroll::{PAYMENT_DOC, SickCause, T_PAYMENTS};
use crate::payroll::{PayrollDocs, T_ACCRUALS, doc_period};

/// A section of the заява-розрахунок: its row of the summary table and the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// Розділ I: row 1.
    Sick,
    /// Розділ II: row 2.
    Maternity,
    /// Розділ IV: row 4.
    Accident,
}

impl Section {
    pub fn row(self) -> &'static str {
        match self {
            Section::Sick => "1",
            Section::Maternity => "2",
            Section::Accident => "4",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Sick => "Допомога по тимчасовій непрацездатності (розділ I)",
            Section::Maternity => "Допомога по вагітності та пологах (розділ II)",
            Section::Accident => {
                "Допомога по тимчасовій непрацездатності внаслідок нещасного випадку або професійного захворювання (розділ IV)"
            }
        }
    }
}

/// The ЕЛН code of the cause (Порядок № 28-1, дод. 1, примітки 3, 5, 8: «сформованого / виданого
/// в Електронному реєстрі листків непрацездатності»).
pub fn eln_cause_code(cause: &str) -> &'static str {
    match SickCause::of_code(cause) {
        Some(c) => c.eln_code(),
        // A code off the list (the typed check of the document refuses one): захворювання або
        // травма, не пов'язані з нещасним випадком на виробництві.
        None => "1",
    }
}

/// Графа 6: «Основне місце роботи — 1; сумісництво — 2; фізична особа — підприємець — 3; за
/// цивільно-правовим договором — 4».
pub fn employment_code(e: EmploymentType) -> &'static str {
    match e {
        EmploymentType::Main => "1",
        EmploymentType::InternalCombo | EmploymentType::ExternalCombo => "2",
        EmploymentType::Gph | EmploymentType::Gig => "4",
    }
}

/// The state of a deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// The base date (of the decision or of the funds) is not entered.
    Unknown,
    /// Not filed yet, the deadline has not passed.
    Pending(NaiveDate),
    /// Not filed, the deadline has passed.
    Overdue(NaiveDate),
    /// Filed on time.
    Filed(NaiveDate, NaiveDate),
    /// Filed after the deadline.
    Late(NaiveDate, NaiveDate),
}

impl Term {
    fn of(deadline: Option<NaiveDate>, filed: Option<NaiveDate>, today: NaiveDate) -> Self {
        match (deadline, filed) {
            (None, _) => Term::Unknown,
            (Some(d), Some(f)) if f <= d => Term::Filed(d, f),
            (Some(d), Some(f)) => Term::Late(d, f),
            (Some(d), None) if today > d => Term::Overdue(d),
            (Some(d), None) => Term::Pending(d),
        }
    }

    pub fn deadline(&self) -> Option<NaiveDate> {
        match self {
            Term::Unknown => None,
            Term::Pending(d) | Term::Overdue(d) | Term::Filed(d, _) | Term::Late(d, _) => Some(*d),
        }
    }

    /// Whether the deadline was missed (not filed in time).
    pub fn missed(&self) -> bool {
        matches!(self, Term::Overdue(_) | Term::Late(..))
    }

    pub fn text(&self, unknown: &str) -> String {
        let f = module_sdk_ledger::kernel::format_date_ua;
        match self {
            Term::Unknown => unknown.to_string(),
            Term::Pending(d) => format!("До {}", f(*d)),
            Term::Overdue(d) => format!("Строк минув {}", f(*d)),
            Term::Filed(_, x) => format!("Подано {}", f(*x)),
            Term::Late(d, x) => format!("Подано із запізненням {} (строк {})", f(*x), f(*d)),
        }
    }
}

/// One sheet of incapacity for work.
#[derive(Debug, Clone)]
pub struct ClaimRow {
    pub doc: Id,
    pub doc_number: String,
    pub doc_date: NaiveDate,
    pub section: Section,
    pub employee: Id,
    pub person: PersonInfo,
    /// Графа 6.
    pub employment: &'static str,
    /// Графа 8: the number of the ЕЛН (the series is not used for an ЕЛН).
    pub certificate: String,
    /// Графа 9: 1 — primary, 2 — continuation.
    pub continuation: &'static str,
    /// Графа 10.
    pub cause: &'static str,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Графи 13, 14: days to be paid, of them at the expense of the Fund.
    pub days: i64,
    pub pfu_days: i64,
    /// Графи 15, 16.
    pub amount: Amount,
    pub pfu_amount: Amount,
    /// Графи 21, 22 (in section II, only the last 12 months).
    pub tenure: Option<i64>,
    pub tenure12: Option<i64>,
    pub decision: Option<NaiveDate>,
    pub claim: Term,
    pub claim_ref: String,
    pub funds: Option<NaiveDate>,
    pub notice: Term,
    /// Додаток 2, графи 8, 9.
    pub paid_on: Option<NaiveDate>,
    pub paid_amount: Amount,
    /// The warnings about the sum at the expense of the Fund ([`pfu_warnings`]).
    pub warnings: Vec<String>,
    /// The subject of the stored explanation of the sum at the expense of the Fund
    /// ([`PFU_AMOUNT_SUBJECT`] of a sick leave, [`MATERNITY_AMOUNT_SUBJECT`] of a maternity leave);
    /// `None` if it is not explained.
    pub explained: Option<&'static str>,
}

/// The explanation subject of a sick leave's sum at the expense of the Fund.
pub const PFU_AMOUNT_SUBJECT: &str = "field:pfuAmount";

/// The explanation subject of a maternity benefit (all of it is at the expense of the Fund).
pub const MATERNITY_AMOUNT_SUBJECT: &str = "field:amount";

/// The warnings about the sum at the expense of the Fund in the posted version of a document (a
/// sick leave or a maternity leave; `subject` is its sum): the texts of the reasons of tone
/// «warning» in its stored explanation, and the subject when it has one.
fn pfu_warnings(
    ctx: &ReadCtx<'_>,
    d: &Document,
    subject: &'static str,
) -> Result<(Vec<String>, Option<&'static str>)> {
    let trace = match ctx.explanation(&d.id, d.version, subject)? {
        Lookup::Explained { trace, .. } => trace,
        Lookup::NoSet | Lookup::NotCalculated { .. } | Lookup::NotReproduced { .. } => {
            return Ok((Vec::new(), None));
        }
    };
    let rule = ctx.app().calc_rule(trace.rule());
    let texts = trace
        .reasons()
        .iter()
        .filter(|x| {
            rule.and_then(|r| r.reason_def(x.code()))
                .is_some_and(|def| def.tone == Tone::Warning)
        })
        .map(|x| text::reason_text(x, rule))
        .collect();
    Ok((texts, Some(subject)))
}

/// The deadline of the claim: the `working_days`-th working day after the decision (п. 4 Порядку
/// № 28-1: 5, `hr.pfu_claim_working_days`).
pub fn claim_deadline(cal: &Calendar, decision: NaiveDate, working_days: u32) -> NaiveDate {
    let mut d = decision;
    let mut n = 0;
    while n < working_days {
        d = dates::next_day(d);
        if cal.is_working_day(d) {
            n += 1;
        }
    }
    d
}

/// The deadline of the payment notice: `days` calendar days after the funds arrive (п. 11 Порядку
/// № 28-1: 30, `hr.pfu_notice_days`).
pub fn notice_deadline(funds: NaiveDate, days: module_sdk_ledger::kernel::Days) -> NaiveDate {
    dates::add_days(funds, days.get())
}

/// The payment of the leave: the month in which the payroll accrued it, then the last posted salary
/// payment of that month with a row of 663 for the employee (any row when none has 663).
struct Payments {
    /// Source document → the month of the payroll that accrued it.
    accrued: BTreeMap<Id, Period>,
    /// (employee, month) → (date, pays 663) of the posted payments.
    paid: BTreeMap<(Id, Period), Vec<(NaiveDate, bool)>>,
}

impl Payments {
    fn load(ctx: &ReadCtx<'_>, org: &Id) -> Result<Self> {
        let mut accrued = BTreeMap::new();
        let docs = PayrollDocs::load(ctx, org, None)?;
        for (p, ids) in &docs.by_period {
            for id in ids {
                let d = ctx.document(id)?;
                // saturate: a document without a month of its own is of the month it is listed in
                let p = doc_period(&d)?.unwrap_or(*p);
                for r in d.rows(T_ACCRUALS) {
                    if let Some(s) = r.read(AccrualLine::F.source_doc)? {
                        accrued.entry(s.id()).or_insert(p);
                    }
                }
            }
        }
        let mut paid: BTreeMap<(Id, Period), Vec<(NaiveDate, bool)>> = BTreeMap::new();
        if ctx.app().document_meta(PAYMENT_DOC).is_some() {
            let pays = ctx.all_documents(&DocFilter {
                org: Some(*org),
                types: Some(vec![PAYMENT_DOC.into()]),
                status: Some(DocStatus::Posted),
                include_deleted: Some(false),
                ascending: true,
                ..Default::default()
            })?;
            for d in pays {
                let Some(p) = d.header.read(SalaryPaymentHeader::F.period)? else {
                    continue;
                };
                for r in d.rows(T_PAYMENTS) {
                    let Some(emp) = r.read(PaymentLine::F.employee)? else {
                        continue;
                    };
                    paid.entry((emp.id(), p)).or_default().push((
                        d.date,
                        module_sdk_ledger::acc::OTHER_EMPLOYEE_PAYMENTS
                            .is(&r.text_at(PaymentLine::F.account)?),
                    ));
                }
            }
        }

        Ok(Payments { accrued, paid })
    }

    fn paid_on(
        &self,
        doc: AnyDocRef,
        emp: Ref<module_sdk_ledger::kinds::Employee>,
    ) -> Option<NaiveDate> {
        let p = self.accrued.get(&doc.id())?;
        let list = self.paid.get(&(emp.id(), *p))?;
        list.iter()
            .filter(|(_, s663)| *s663)
            .map(|(d, _)| *d)
            .max()
            .or_else(|| list.iter().map(|(d, _)| *d).max())
    }
}

/// A posted leave as a claim reads it, each field by its document type (a blank one counts as none;
/// a damaged one is an error of its field).
struct Leave {
    employee: Option<Id>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    certificate: String,
    commission_date: Option<NaiveDate>,
    funds_date: Option<NaiveDate>,
    payment_notice_date: Option<NaiveDate>,
    tenure: Option<i64>,
    tenure12: Option<i64>,
    section: Section,
    cause: &'static str,
    continuation: bool,
    /// The days at the expense of the Fund; none means all the days of the leave.
    pfu_days: Option<i64>,
    amount: Amount,
    pfu_amount: Amount,
    claim_date: Option<NaiveDate>,
    claim_ref: String,
    /// The explanation subject of the sum at the expense of the Fund.
    subject: &'static str,
}

impl Leave {
    fn of(d: &Document) -> Result<Self> {
        if d.doc_type == doc_types::SICK_LEAVE {
            Self::of_sick(d)
        } else {
            Self::of_maternity(d)
        }
    }

    fn of_sick(d: &Document) -> Result<Self> {
        let (h, f) = (&d.header, SickLeaveHeader::F);
        let cause = eln_cause_code(&h.text_at(f.cause)?);
        let pfu_amount = h.read_or_default(f.pfu_amount)?;
        Ok(Leave {
            employee: h.read(f.employee)?.map(|e| e.id()),
            from: h.read(f.start_date)?,
            to: h.read(f.end_date)?,
            certificate: h.read_or_default(f.certificate)?,
            commission_date: h.read(f.commission_date)?,
            funds_date: h.read(f.funds_date)?,
            payment_notice_date: h.read(f.payment_notice_date)?,
            tenure: h.read(f.tenure_months)?,
            tenure12: h.read(f.tenure_months12)?,
            section: if matches!(cause, "11" | "12") {
                Section::Accident
            } else {
                Section::Sick
            },
            cause,
            continuation: h.read_or_default(f.continuation)?,
            // saturate: a sick leave without days of the fund claims none
            pfu_days: Some(h.read(f.pfu_days)?.map_or(0, Days::get)),
            amount: h.read_or_default(f.employer_amount)? + pfu_amount,
            pfu_amount,
            claim_date: h.read(f.claim_date)?,
            claim_ref: h.read_or_default(f.claim_ref)?,
            subject: PFU_AMOUNT_SUBJECT,
        })
    }

    /// The whole maternity benefit is financed by the Fund; ЕЛН code 2.
    fn of_maternity(d: &Document) -> Result<Self> {
        let (h, f) = (&d.header, MaternityLeaveHeader::F);
        let amount = h.read_or_default(f.amount)?;
        Ok(Leave {
            employee: h.read(f.employee)?.map(|e| e.id()),
            from: h.read(f.start_date)?,
            to: h.read(f.end_date)?,
            certificate: h.read_or_default(f.certificate)?,
            commission_date: h.read(f.commission_date)?,
            funds_date: h.read(f.funds_date)?,
            payment_notice_date: h.read(f.payment_notice_date)?,
            tenure: None,
            tenure12: h.read(f.tenure_months12)?,
            section: Section::Maternity,
            cause: "2",
            continuation: h.read(f.extends)?.is_some(),
            pfu_days: None,
            amount,
            pfu_amount: amount,
            claim_date: h.read(f.application_date)?,
            claim_ref: h.read_or_default(f.application_number)?,
            subject: MATERNITY_AMOUNT_SUBJECT,
        })
    }

    /// The term of the claim, by the decision on the payment.
    fn claim_term(&self, ctx: &ReadCtx<'_>, cal: &Calendar) -> Result<Term> {
        let deadline = match self.commission_date {
            Some(decision) => keys::PFU_CLAIM_WORKING_DAYS
                .on(ctx, decision)?
                .map(|days| claim_deadline(cal, decision, days)),
            None => None,
        };
        Ok(Term::of(deadline, self.claim_date, ctx.today()))
    }

    /// The term of the payment notice, by the day the funds arrived.
    fn notice_term(&self, ctx: &ReadCtx<'_>) -> Result<Term> {
        let deadline = match self.funds_date {
            Some(funds) => keys::PFU_NOTICE_DAYS
                .on(ctx, funds)?
                .map(|days| notice_deadline(funds, days)),
            None => None,
        };
        Ok(Term::of(deadline, self.payment_notice_date, ctx.today()))
    }
}

/// An organization's posted sick leaves and maternity leaves that the Fund finances, ordered by
/// section, start and name.
pub fn load(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<ClaimRow>> {
    let types: Vec<String> = [doc_types::SICK_LEAVE, doc_types::MATERNITY_LEAVE]
        .into_iter()
        .filter(|t| ctx.app().document_meta(t).is_some())
        .map(str::to_string)
        .collect();
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let cal = Calendar::load(ctx)?;
    let payments = Payments::load(ctx, org)?;
    let mut out = Vec::new();
    for d in docs {
        let leave = Leave::of(&d)?;
        let (Some(employee), Some(from)) = (leave.employee, leave.from) else {
            continue;
        };
        // Paid by the employer only: there is nothing to finance.
        if !leave.pfu_amount.is_positive() {
            continue;
        }
        let emp = Employee::load(ctx, &employee)?;
        // saturate: a leave without the last day is of one day
        let to = leave.to.unwrap_or(from);
        let days = (to - from).num_days() + 1;
        let (warnings, explained) = pfu_warnings(ctx, &d, leave.subject)?;
        out.push(ClaimRow {
            doc: d.id,
            doc_number: d.number.clone(),
            doc_date: d.date,
            section: leave.section,
            employee,
            employment: employment_code(emp.employment),
            certificate: leave.certificate.trim().to_string(),
            continuation: if leave.continuation { "2" } else { "1" },
            cause: leave.cause,
            from,
            to,
            days,
            // saturate: the fund pays all the days of a leave that names no share of the employer
            pfu_days: leave.pfu_days.unwrap_or(days),
            amount: leave.amount,
            pfu_amount: leave.pfu_amount,
            tenure: leave.tenure,
            tenure12: leave.tenure12,
            decision: leave.commission_date,
            claim: leave.claim_term(ctx, &cal)?,
            funds: leave.funds_date,
            notice: leave.notice_term(ctx)?,
            claim_ref: leave.claim_ref,
            paid_on: payments.paid_on(AnyDocRef(d.id), Ref::new(employee)),
            paid_amount: leave.pfu_amount,
            warnings,
            explained,
            person: PersonInfo::of(ctx, &emp)?,
        });
    }
    out.sort_by_cached_key(|c| {
        (
            c.section,
            c.from,
            module_sdk_ledger::catalog::uk_sort_key(&c.person.last_name),
        )
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn the_claim_is_due_on_the_fifth_working_day_after_the_decision() {
        let cal = Calendar::martial();
        // Sat 14.11.2026 → Mon 16 … Fri 20.11.2026
        assert_eq!(
            claim_deadline(&cal, day(2026, 11, 14), 5),
            day(2026, 11, 20)
        );
        // Wed 11.11.2026 → 12, 13, 16, 17, 18
        assert_eq!(
            claim_deadline(&cal, day(2026, 11, 11), 5),
            day(2026, 11, 18)
        );
    }

    #[test]
    fn the_notice_is_due_30_calendar_days_after_the_funds() {
        assert_eq!(
            notice_deadline(day(2026, 8, 20), module_sdk_ledger::kernel::Days::new(30)),
            day(2026, 9, 19)
        );
    }

    #[test]
    fn terms() {
        let t = day(2026, 11, 20);
        assert_eq!(Term::of(None, None, t), Term::Unknown);
        assert!(Term::of(Some(day(2026, 11, 19)), None, t).missed());
        assert!(!Term::of(Some(day(2026, 11, 20)), None, t).missed());
        assert!(Term::of(Some(day(2026, 11, 18)), Some(day(2026, 11, 19)), t).missed());
        assert!(!Term::of(Some(day(2026, 11, 18)), Some(day(2026, 11, 18)), t).missed());
    }
}
