//! Vacation reserve (забезпечення виплат відпусток, 471) and vacation balances.
//!
//! * Policy `vacationReserve` with `vacationReservePercent` (НП(С)БО 11 «Зобов'язання», п. 13
//!   абз. 2: every month the accrued wage × the percent of the planned vacation pay with ESV to the
//!   planned wage fund; Інструкція № 291, субрах. 471; the step belongs to payroll, order 27,
//!   before the cost calculation 32–40). Every month the step `payroll.vacation_reserve` charges
//!   the percent of the month's wage fund to the reserve: Dt 23/91/92/93 — Ct 471. The vacation pay
//!   is then charged to the reserve (Dt 471 Ct 661) instead of the expenses: the pay of the
//!   vacations the reserve is made for and the compensation of unused vacation days on dismissal,
//!   with their ESV ([`charged_to_reserve`]).
//! * The reserve is used only within its credit balance (НП(С)БО 11 п. 4: a provision is a
//!   liability, п. 16, 17; Інструкція № 291, рах. 47). The uses of a month above the balance of 471
//!   at its end (with the accrual of the month) are expenses of the month: the step reverses them
//!   from 471 to the expense accounts of the employees ([`charge_excess`]). So 471 has no debit
//!   balance at the end of a month.
//! * The first month of a reserve introduced in the course of the accounting (НП(С)БО 6 п. 4, 11,
//!   12): the need on the start of the year goes Dt 441 Ct 471, and its growth up to the month
//!   before goes to the expenses ([`initial_provision`]).
//! * December: the inventory of the reserve (НП(С)БО 11, п. 17: reviewed on every balance date).
//!   The reserve needed on 31.12 sums, over every employee, the unused days of the vacations the
//!   right to which accumulates ([`INVENTORIED_KINDS`]) × the Order 100 daily average × (1 + ESV
//!   rate). A shortage is charged, an excess is reversed (red storno). The balance of 471 already
//!   holds every use of the year (vacation pay, compensations and their ESV), so the correction is
//!   the need minus both that balance and the accrual of the month.
//! * Vacation balances: 24 calendar days of the annual main vacation for a working year (ст. 6
//!   Закону «Про відпустки»), proportionally for an incomplete one, rounded up in favour of the
//!   employee. Time not counted for the vacation is excluded (ст. 9: leave to care for a child,
//!   suspension, leave without pay above 15 days a year). The used days are the annual vacations
//!   granted.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::closing::RunningTotal;
use module_sdk_ledger::costs::Class8Element;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::{Days, FractionalDays, Rounding};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use crate::hr::round_days;
use crate::hr::{HrPolicy, VacationDaysRounding};

use crate::hr::Employee;
use crate::hr::WageDims;
use crate::hr::{Timeline, VacationRights, vacation_rights};
use crate::model::policy::PayrollPolicy;
use crate::payroll::calc::average::{AverageInputs, AverageResult, Missing, months_span};
use crate::payroll::calc::{ACCRUAL_DOC, AccrualRow, Env, accrual_rows, doc_period};
use crate::payroll::documents::interim;
use crate::payroll::documents::posting::{SubValues, WageAccounts, entry, seeded};
use crate::payroll::model::catalogs::accrual_kind::Method;
use crate::payroll::model::rates::Rates;
use crate::payroll::rules::notices::PayrollClosingNotice as N;
use module_sdk_ledger::notice::Notice;

mod before_start;
mod excess;
mod inventory;
mod need;
mod opening;
mod parts;
mod year_end;

use before_start::{BeforeStart, before_start_diagnostic};
use excess::charge_excess;
pub use inventory::INVENTORY_TABLE;
use inventory::{InventoryRow, InventoryTable};
use need::{ReserveDaily, days_of, estimate_diagnostics, need_on};
use opening::check_opening;
// The part of the provision and its 471 analytic: the closing step, the vacation accrual and the
// opening-balance hook of the setup wizard (`SetupStep::opening_account_rows`) split a 471
// row by this one rule.
use parts::{
    PartWeights, ReserveKey, ReserveSum, by_regulated, reserve_entries, split_over, split_sets,
};
pub(crate) use parts::{ReservePart, reserve_side};
use year_end::YearEnd;

/// Account of the vacation reserve.
pub const RESERVE_ACCOUNT: &str = module_sdk_ledger::acc::VACATION_PROVISION.code();
/// Code of the step (the source of its rows on the closing document).
pub const STEP_CODE: &str = "payroll.vacation_reserve";
/// The note of the step in a month when the policy creates no reserve and 471 still has the
/// balance of one created before ([`reserve_in_use`]).
pub const RESERVE_BALANCE_USED: &str = "Забезпечення виплат відпусток не створюється, залишок рахунку 471, створений раніше, використовується за призначенням до повного вичерпання: відпускні й ЄСВ на них списуються за рахунок забезпечення, частина понад залишок — на витрати місяця; залишок не сторнується і не списується через 441 чи 719";

/// Kinds of vacations (`vacation.vacationKind`) whose pay the reserve does not cover. The right to
/// them does not pass to future periods, so they are not «виплати за невідпрацьований час, що
/// підлягають накопиченню» (НП(С)БО 26 п. 3). They are an obligation of the period the absence is
/// paid for (НП(С)БО 26 п. 7 абз. 2), not a use of the provision (НП(С)БО 11 п. 16: «лише тих
/// витрат, для покриття яких воно було створено»). The criterion is whether the right accumulates,
/// not the kind of the vacation: unused days are used later or compensated on dismissal (ст. 24
/// ч. 1 Закону «Про відпустки» names only the annual vacations and the additional one of ст. 19).
/// * The study vacations (ст. 13–15) and the creative one (ст. 16) are kinds apart from the annual
///   ones (ст. 4 п. 2, 3), granted for a session or a work and not compensated.
/// * The additional Chornobyl vacation (Закон № 796-XII ст. 20 ч. 1 п. 22: «14 робочих днів на
///   рік»; ст. 24 Закону «Про відпустки» does not name it) is not compensated on dismissal. The
///   state budget finances its pay through the Pension Fund (ст. 63 Закону № 796-XII; Порядок № 936
///   п. 4 пп. 9, п. 5), so it is not even an obligation that the employer's reserve covers (how the
///   reimbursement is posted is not covered, unverified).
///
/// * The additional leave of ст. 16-2 Закону «Про відпустки» (учасники бойових дій та ін.): «14
///   календарних днів на рік», not an annual vacation. It is not carried over and not compensated
///   (ч. 3 ст. 2, ч. 1 ст. 24), so the right does not accumulate: an expense of the period.
/// * The leave at the birth of a child (ст. 19-1) is granted once and not compensated (п. 5 Порядку
///   № 693), so no right accumulates either.
/// * The leave in connection with the adoption of a child (ст. 18-1) is a one-off social leave
///   (ст. 4 п. 4). It is granted on an event, not earned by the time worked, and not compensated on
///   dismissal (ч. 1 ст. 24 names the annual ones and ст. 19), so no right accumulates.
///
/// The other paid kinds keep their pay on 471: the annual main and additional ones (ст. 6–8) and
/// the additional one for employees with children (ст. 19).
pub const NOT_ACCUMULATING_KINDS: &[&str] = &[
    "STUDY",
    "CREATIVE",
    "CHORNOBYL",
    "VETERAN",
    "BIRTH",
    "ADOPTION",
];

/// The kind of the additional leave of a person affected by the Chornobyl disaster (Закон № 796-XII
/// ст. 20 ч. 1 п. 22, ст. 21 ч. 1 п. 1). The employer pays it at the expense of the State Budget
/// through the body of the Pension Fund (ст. 63; Порядок № 936 п. 4 пп. 9, п. 5, 6).
pub const CHORNOBYL_KIND: &str = "CHORNOBYL";

/// The account of the right to the budget money for the Chornobyl leave: «інші дебітори», with the
/// body of the Pension Fund as the counterparty.
pub const CHORNOBYL_RECEIVABLE_ACCOUNT: &str = module_sdk_ledger::acc::OTHER_DEBTORS.code();
/// The income of that compensation (Кт 718).
pub const CHORNOBYL_INCOME_ACCOUNT: &str =
    module_sdk_ledger::acc::DONATED_CURRENT_ASSETS_INCOME.code();

/// The budget money for the Chornobyl leave compensates expenses already borne, so it is a
/// receivable and income in the period of the expense (НП(С)БО 15 п. 19): Дт 377 [орган ПФУ] Кт 718
/// for the vacation pay (the vacation document) and for the ESV charged on it (the monthly payroll
/// of the month of action). The money received is Дт 311 Кт 377 (the bank receipt). Whether the ESV
/// is part of the financing is unverified: the form of the calculation (наказ Мінсоцполітики
/// № 110-Н) is not checked. Returns the entry of an `amount` (the content names what it
/// compensates).
pub fn chornobyl_compensation_entry(
    ctx: &dyn PostingReads,
    chart: &Chart,
    amount: Amount,
    content: String,
) -> Result<Option<GlEntry>> {
    if amount.is_zero() {
        return Ok(None);
    }
    let Some(pfu) = ctx
        .catalog_by_code(
            "counterparty",
            crate::payroll::documents::payroll_accrual::PFU_CODE,
        )?
        .map(|c| c.id)
    else {
        return Err(Error::business(
            "Не знайдено контрагента «Пенсійний фонд України» (код pfu) для рахунку 377: компенсація «чорнобильської» відпустки з бюджету",
        ));
    };
    let dr = SubValues {
        counterparty: Some(pfu),
        ..Default::default()
    };
    Ok(Some(entry(
        chart,
        CHORNOBYL_RECEIVABLE_ACCOUNT,
        &dr,
        CHORNOBYL_INCOME_ACCOUNT,
        &SubValues::default(),
        amount,
        content,
    )?))
}

/// The balance kinds of vacations whose unused days the inventory of 31.12 counts: the vacations
/// the right to which accumulates (НП(С)БО 26 п. 3, 7). These are the annual main and additional
/// ones (Положення № 879 розд. III п. 8.2: «днів невикористаної працівниками підприємства щорічної
/// відпустки»; Закон «Про відпустки» ст. 4 п. 1: ст. 6, 7, 8 and other laws) and the additional one
/// for employees with children (ст. 19: compensated for all unused days on dismissal, ст. 24 ч. 1;
/// the narrower words of п. 8.2 do not cancel the recognition of the liability by the standard).
/// The vacation pay of these kinds is charged to the reserve ([`charged_to_reserve`]). The
/// inventory counts neither the Chornobyl days nor those of ст. 16-2 ([`NOT_ACCUMULATING_KINDS`]).
pub const INVENTORIED_KINDS: &[&str] = &["ANNUAL", "ADDITIONAL", "CHILDREN"];

/// Whether an accrual of method `method` is charged to the vacation reserve (Dt 471) when the
/// policy keeps one. `vacation_kind` is the kind of the vacation document of the row, or `None` if
/// the row is not from a vacation document (the monthly payroll, the dismissal).
///
/// * The vacation pay is charged unless the vacation is of [`NOT_ACCUMULATING_KINDS`].
/// * The compensation of unused vacation days (on dismissal, ст. 24 Закону «Про відпустки», or
///   entered in the payroll) pays the days the reserve was made for (Положення № 879 розд. III
///   п. 8.2; НП(С)БО 26 п. 3: not a «виплата при звільненні», the right was earned before;
///   Інструкція № 5 п. 2.2.12 puts it with the vacation pay; НП(С)БО 11 п. 16).
///
/// The ESV on these amounts follows them (Інструкція № 291, субрах. 471: «забезпечення обов'язкових
/// відрахувань … на загальнообов'язкове державне соціальне страхування»). The documents charge them
/// to 471 in full. If the uses of a month exceed the balance of 471 at its end, the closing step
/// moves the excess to the expenses of the month ([`charge_excess`]), the same for the vacation pay
/// and the compensation.
pub fn charged_to_reserve(method: Method, vacation_kind: Option<&str>) -> bool {
    match method {
        Method::Compensation => true,
        Method::Vacation => !vacation_kind.is_some_and(|k| NOT_ACCUMULATING_KINDS.contains(&k)),
        Method::Salary
        | Method::SickEmployer
        | Method::SickPfu
        | Method::Topup
        | Method::Retro
        | Method::Benefit
        | Method::AdvanceOffset
        | Method::Indexation
        | Method::Maternity
        | Method::Gph
        | Method::Overtime
        | Method::Night
        | Method::Evening
        | Method::Weekend
        | Method::Allowance
        | Method::PieceWork
        | Method::AverageOther
        | Method::Severance
        | Method::Idle
        | Method::Manual
        | Method::DelayCompensation
        | Method::ForcedAbsence
        | Method::LowerPaidDifference => false,
    }
}

/// Whether the vacation pay and the compensations ([`charged_to_reserve`]) of a document dated
/// `date` are charged to 471. They are charged if the policy keeps the reserve (`policy_keeps`), or
/// if it no longer does but 471 still has a credit balance at the end of the month before (in a
/// base that starts later than that, the opening balance). The balance of a reserve created before
/// the enterprise became a micro-enterprise (НП(С)БО 25 розд. I п. 7 grants the right «не
/// створювати забезпечення») is not reversed and not written off through 441 or 719: it is used for
/// its purpose until it is spent. After the transition, only the creation of a new reserve stops
/// (НП(С)БО 11 п. 16: «Забезпечення використовується для відшкодування лише тих витрат, для
/// покриття яких воно було створено»). The uses of the month above the balance go to the expenses
/// at the closing ([`charge_excess`]), so the balance is used to the kopeck and 471 never turns
/// debit.
pub fn reserve_in_use(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    date: NaiveDate,
    policy_keeps: bool,
) -> Result<bool> {
    if policy_keeps {
        return Ok(true);
    }
    let Some(mut eve) = date.with_day(1).and_then(|d| d.pred_opt()) else {
        return Ok(false);
    };
    // A base that starts later than that month uses its opening balance (the day before the start).
    if let Some(opening) =
        module_sdk_ledger::closing::accounting_start(ctx, org)?.and_then(|d| d.pred_opt())
        && opening > eve
    {
        eve = opening;
    }
    Ok(ctx
        .account_net(
            org,
            &AccountQuery::new(RESERVE_ACCOUNT),
            MomentBound::end_of_day(eve),
        )?
        .is_negative())
}

/// The accounts the step posts to: the expenses (23, 91–93) against the provision (471), the
/// initial provision (Дт 441 Кт 471), the ЄСВ on its card (the group 65) and the uses of the
/// provision (Дт 471 Кт 661 / 663).
const POSTS_TO: &[&str] = &[
    module_sdk_ledger::acc::PRODUCTION.code(),
    module_sdk_ledger::acc::OVERHEADS.code(),
    module_sdk_ledger::acc::ADMINISTRATIVE_EXPENSES.code(),
    module_sdk_ledger::acc::SELLING_EXPENSES.code(),
    module_sdk_ledger::acc::RETAINED_PROFIT.code(),
    module_sdk_ledger::acc::VACATION_PROVISION.code(),
    module_sdk_ledger::core_catalogs::INSURANCE_GROUP,
    module_sdk_ledger::acc::WAGES.code(),
    module_sdk_ledger::acc::OTHER_EMPLOYEE_PAYMENTS.code(),
];

pub struct ReserveOfDocument<'c> {
    /// [`reserve_in_use`] for the rows of one document: it is read at the first row charged to the
    /// reserve and kept, and never read for a document without one, because the balance of 471
    /// decides nothing for the other rows (a payroll, a first-half accrual or its ESV without
    /// vacation pay reads no balance).
    ctx: &'c dyn module_sdk_ledger::PostingReads,
    org: Id,
    date: NaiveDate,
    policy_keeps: bool,
    known: Option<bool>,
}

impl<'c> ReserveOfDocument<'c> {
    /// The reserve of a document of `org` dated `date` (see [`reserve_in_use`]), not read yet.
    pub fn new(
        ctx: &'c dyn module_sdk_ledger::PostingReads,
        org: Id,
        date: NaiveDate,
        policy_keeps: bool,
    ) -> Self {
        ReserveOfDocument {
            ctx,
            org,
            date,
            policy_keeps,
            known: None,
        }
    }

    /// Whether the rows of the document charged to the reserve go to 471 ([`reserve_in_use`]).
    pub fn in_use(&mut self) -> Result<bool> {
        if let Some(known) = self.known {
            return Ok(known);
        }
        let known = reserve_in_use(self.ctx, &self.org, self.date, self.policy_keeps)?;
        self.known = Some(known);
        Ok(known)
    }
}

/// Unused days of the [`INVENTORIED_KINDS`] of an employee on `on`: the days the inventory of
/// 31.12 provides for.
pub fn reserve_days(env: &Env<'_>, emp: &Employee, tl: &Timeline, on: NaiveDate) -> Result<i64> {
    let r = vacation_rights(env.ctx, &env.org, emp, tl, on, None)?;
    days_of(env.ctx, &env.org, on, &r)
}

/// The rounding of the vacation days of the organization on `on` (`hr.vacationDaysRounding`).
fn days_rounding(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    on: NaiveDate,
) -> Result<VacationDaysRounding> {
    Ok(HrPolicy::for_org(ctx, org, on)?.vacation_days_rounding)
}

/// Whole days for an exact number of days by the policy `hr.vacationDaysRounding` (`ARITHMETIC`
/// rounds half up, `UP` rounds up). They are the days the program would compensate on the same date
/// (НП(С)БО 11, п. 15: the resources needed to settle the obligation; Положення № 879, розд. III
/// п. 8.2; **(unverified)**).
fn whole_days(days: FractionalDays, rounding: VacationDaysRounding) -> Result<i64> {
    round_days(days, rounding)
        .whole_days()
        .map(Days::get)
        .ok_or_else(|| Error::internal(format!("днів відпустки {} забагато", days.decimal())))
}

/// Vacation balance of an employee on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct VacationBalance {
    /// Days of employment counted for the vacation.
    pub counted_days: i64,
    pub entitled: i64,
    pub used: i64,
    pub unused: i64,
}

/// Vacation balance on `on` (the annual main vacation) by working years
/// ([`crate::hr::queries::vacation_rights`]). It takes into account the length of service under
/// ст. 9, the duration under ст. 6 (24, 26, 30, 31 days or by the collective agreement), the
/// opening balances and the days compensated on dismissal. It adds up the exact days of all the
/// working years and rounds only the totals by the policy `hr.vacationDaysRounding`, so «належить −
/// використано = невикористано» holds. The used days are whole (vacations are granted in whole
/// days).
pub fn vacation_balance(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    on: NaiveDate,
) -> Result<VacationBalance> {
    let r = vacation_rights(env.ctx, &env.org, emp, tl, on, None)?;
    let rounding = days_rounding(env.ctx, &env.org, on)?;
    let mut counted_days = 0;
    let (mut entitled, mut used) = (FractionalDays::ZERO, FractionalDays::ZERO);
    for y in r.working_years() {
        counted_days += y.counted;
        if let Some(k) = y.kinds.iter().find(|k| k.kind == "ANNUAL") {
            entitled += k.accrued + k.opening - k.compensated;
            used += k.used;
        }
    }
    let unused = r
        .total("ANNUAL")
        .map(|t| t.balance)
        // saturate: an employee without a right to the annual vacation (no record of it) has no unused days
        .unwrap_or_default()
        .positive_part();
    Ok(VacationBalance {
        counted_days,
        entitled: whole_days(entitled, rounding)?,
        used: whole_days(used, rounding)?,
        unused: whole_days(unused, rounding)?,
    })
}

/// The wages of a month the provision is made of, with the employees they are accrued to.
struct FundWages {
    employees: BTreeMap<Id, Employee>,
    /// The amounts by employee and place, a row of an accrual split by its places.
    rows: Vec<(Id, WageDims, Amount)>,
}

/// The wages the provision of a month is a percent of, by employee and place: the accruals of the
/// posted payroll and of separate documents dated in the month. Vacation pay, compensations, sick
/// pay, maternity and civil-law fees are not in the base (НП(С)БО 11 п. 13 абз. 2: «фактично
/// нарахованої заробітної плати працівникам»).
fn fund_wages(env: &Env<'_>, p: Period) -> Result<FundWages> {
    let mut docs = Vec::new();
    // Reads the monthly payrolls of the month through the index of accounting months.
    for id in env
        .ctx
        .posted_document_heads_of_period(&env.org, &[ACCRUAL_DOC], p, p)?
        .into_iter()
        .map(|d| d.id)
    {
        let d = env.ctx.document(&id)?;
        if d.doc_type == ACCRUAL_DOC {
            // saturate: a stored monthly payroll that has no month counts in the month `p` it is
            // read for.
            let month = doc_period(&d)?.unwrap_or(p);
            docs.extend(accrual_rows(&d, month)?);
        }
    }
    let offset = interim::offset_with_days(&env.kinds, &docs);
    // The rows with whether the split of the others may rely on them.
    let mut docs: Vec<(AccrualRow, bool)> = docs.into_iter().map(|r| (r, true)).collect();
    for d in interim::load_month(env.ctx, &env.org, p)? {
        let of_time = !offset.contains(&d.id);
        docs.extend(d.rows.into_iter().map(|r| (r, of_time)));
    }

    let mut employees: BTreeMap<Id, Employee> = BTreeMap::new();
    let mut timelines: BTreeMap<Id, Timeline> = BTreeMap::new();
    let mut counted: Vec<(AccrualRow, bool)> = Vec::new();
    for (r, of_time) in docs {
        let k = env.kinds.require(&r.kind)?;
        if k.credit_account != module_sdk_ledger::acc::WAGES.code()
            || !k.esv
            || matches!(k.method, Method::Vacation | Method::Compensation)
        {
            continue;
        }
        if let std::collections::btree_map::Entry::Vacant(v) = employees.entry(r.employee) {
            let e = Employee::load(env.ctx, &r.employee)?;
            timelines.insert(r.employee, Timeline::load(env.ctx, &env.org, &e)?);
            v.insert(e);
        }
        counted.push((r, of_time));
    }
    let mut rows = Vec::new();
    for (id, e) in &employees {
        let places = timelines[id].wage_places(e);
        let of_time = counted.iter().filter(|(_, of_time)| *of_time);
        let accounts = WageAccounts::new(&places, &env.kinds, of_time.map(|(r, _)| r))?;
        for (r, _) in counted.iter().filter(|(r, _)| r.employee == *id) {
            for (place, amount) in accounts.of(r)? {
                rows.push((*id, place, amount));
            }
        }
    }
    Ok(FundWages { employees, rows })
}

/// Whose wages they are and where they are posted.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WagePlace {
    pub(crate) employee: Id,
    pub(crate) account: String,
    pub(crate) division: Option<Id>,
}

/// The wages the provision of the month is a percent of ([`fund_wages`]), by employee, expense
/// account and division: whose wages a provision of a division is made for.
pub(crate) fn provision_base(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<BTreeMap<WagePlace, Amount>> {
    let mut out: BTreeMap<WagePlace, Amount> = BTreeMap::new();
    for (employee, place, amount) in fund_wages(&Env::load(ctx, *org)?, period)?.rows {
        let place = WagePlace {
            employee,
            account: place.expense_account,
            division: place.division,
        };
        *out.entry(place).or_default() += amount;
    }
    Ok(out)
}

/// The wage fund of a month by the place of the wages ([`ReserveKey`]: the expense account, the
/// division, the values of R of the address).
fn wage_fund(ctx: &ReadCtx<'_>, env: &Env<'_>, p: Period) -> Result<BTreeMap<ReserveKey, Fund>> {
    let wages = fund_wages(env, p)?;
    let mut out: BTreeMap<ReserveKey, Fund> = BTreeMap::new();
    // The fund of a month goes by the expense accounts of the accruals: the wages after a transfer
    // to the sales division are on 93, and so is their reserve. The ESV that the planned pay of an
    // employee carries is counted as the inventory counts it ([`need_on`]): the general rate, the
    // rate of a person with a disability, or none for a specialist of a Дія Сіті resident in a
    // month the minimum contribution covers.
    let rates = Rates::on(env.ctx, p.first_day())?.with_relief(env.ctx, &env.org, p)?;
    let diia_covered =
        crate::payroll::queries::diia::surcharge::esv_covered_by_minimum(ctx, &env.org, p)?;
    for (id, place, amount) in &wages.rows {
        let e = &wages.employees[id];
        let rate = if diia_covered && crate::payroll::queries::diia::is_specialist(e) {
            Percent::ZERO
        } else {
            rates.esv_percent_for(e, e.disabled)
        };
        let f = out.entry(ReserveKey::of(place)).or_default();
        f.fund += *amount;
        f.pay_base += amount.decimal() / (Decimal::ONE + rate.fraction());
    }
    Ok(out)
}

/// The wage fund of a place of the wages and its part without the ESV the planned pay carries
/// (the pay part of the monthly provision, [`ReservePart`]).
#[derive(Debug, Clone, Copy, Default)]
struct Fund {
    fund: Amount,
    /// Σ fund of an employee / (1 + his ESV rate), unrounded.
    pay_base: Decimal,
}

impl Fund {
    /// The weights of the two parts of this fund's provision within its regulated key: the pay part
    /// of the fund and its ESV (the rest).
    fn weights(self) -> PartWeights {
        PartWeights::new(self.pay_base, self.fund.decimal() - self.pay_base)
    }

    /// The provision of the month at `percent`, rounded once: the pay part to the kopeck, the ESV
    /// as the rest (НП(С)БО 11 п. 13 абз. 2: the percent includes the ESV).
    fn provision(self, percent: module_sdk_ledger::kernel::Percent) -> ReserveSum {
        let amount = self.fund.percent(percent, Rounding::Kopeck);
        let pay = Amount::new(self.pay_base * percent.fraction()).min(amount);
        ReserveSum {
            pay,
            esv: amount - pay,
        }
    }
}

/// Closing step `payroll.vacation_reserve` (order 27). The reserve of production workers is a
/// production cost of the month (НП(С)БО 16 п. 11, 13, 14; НП(С)БО 11 п. 13; Інструкція 291,
/// рахунок 47: Дт 23/91/92/93 Кт 471). So the step runs before the allocation of the labour
/// costs between the cost objects (31), the production closing (32–39) and
/// the allocation of 91 (40): at order 58 the reserve would stay on 23 / 91 after them. It still
/// runs before `payroll.check` (60).
pub struct VacationReserveStep;

impl ClosingStep for VacationReserveStep {
    // 2: the reserve is charged by the place of the wages with the values of R of the cost address
    // (`ReserveKey`)
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        STEP_CODE
    }

    fn label(&self) -> &str {
        "Забезпечення виплат відпусток"
    }

    fn order(&self) -> u32 {
        27
    }

    fn running_total(&self, period: Period) -> RunningTotal {
        // The inventory of the provision on the date of the balance.
        if period.is_year_end() {
            RunningTotal::OfBooks
        } else {
            RunningTotal::None
        }
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn posts_to(&self) -> &[&str] {
        // The ЄСВ goes to the account of its card, in group 65.
        POSTS_TO
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = cx.read();
        let policy = PayrollPolicy::for_org(&ctx, org, period.last_day())?;
        let Some(percent) = policy.reserve_percent() else {
            return without_reserve(&ctx, org, period);
        };
        let env = Env::load(&ctx, *org)?;
        let chart = ctx.chart()?;
        let mut out = StepOutcome::default();
        let accrued = accrue_month(&ctx, &env, &chart, period, percent, &mut out)?;
        // The reserve introduced in the course of the accounting: the need of the past.
        let initial = initial_provision(&ctx, &env, org, &policy, period, &chart, &mut out)?;
        // The uses of the month above the balance become expenses of the month.
        let excess = charge_excess(&ctx, org, period, accrued + initial, &chart, &mut out)?;
        check_opening(&ctx, &env, org, period, &mut out)?;
        if period.month() == 12 {
            // What 471 holds after the entries this step made before the inventory.
            let on = period.last_day();
            let balance = -ctx.account_net(
                org,
                &AccountQuery::new(RESERVE_ACCOUNT),
                MomentBound::end_of_day(on),
            )? + initial
                + excess
                + accrued;
            YearEnd {
                ctx: &ctx,
                env: &env,
                org,
                chart: &chart,
                on,
                balance,
            }
            .take_inventory(&policy, &mut out)?;
        }
        if out.movements.is_empty() && out.diagnostics.is_empty() {
            out.skipped = true;
        }
        Ok(out)
    }
}

/// The step in a month whose policy keeps no reserve.
fn without_reserve(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<StepOutcome> {
    // Without the right to do without the reserve (НП(С)БО 25 розд. I п. 7), the step warns in a
    // month with a wage fund instead of passing silently. The month is still closed, because the
    // choice is the enterprise's.
    let mut diagnostics = Vec::new();
    if crate::model::policy::reserve_required(ctx, org, period.last_day())?
        && !wage_fund(ctx, &Env::load(ctx, *org)?, period)?.is_empty()
    {
        diagnostics.push(
            Notice::new(
                N::VacationReserveOff,
                crate::model::policy::NO_RESERVE_WARNING,
            )
            .into(),
        );
    }
    // The balance of a reserve created before is used until it is spent, with no accrual and no
    // inventory that would reverse it. The uses of the month above the balance go to the expenses
    // of the month.
    if reserve_in_use(ctx, org, period.first_day(), false)? {
        let chart = ctx.chart()?;
        let mut used = StepOutcome {
            diagnostics,
            ..StepOutcome::default()
        };
        // The amount reversed is in the entries the step returns.
        let _reversed = charge_excess(ctx, org, period, Amount::ZERO, &chart, &mut used)?;
        used.diagnostics
            .push(Notice::new(N::VacationReserveBalanceUsed, RESERVE_BALANCE_USED).into());
        return Ok(used);
    }
    Ok(StepOutcome {
        diagnostics,
        ..StepOutcome::skipped()
    })
}

/// Accrues the percent of the wage fund of the month and returns the amount credited to 471.
///
/// Counts and rounds the provision by the regulated key (the account and the division), then splits
/// each part between the sets of the values of R. So 23 / 91–93 and 471 are the same to the kopeck
/// as in the books without the types of R.
fn accrue_month(
    ctx: &ReadCtx<'_>,
    env: &Env<'_>,
    chart: &Chart,
    period: Period,
    percent: module_sdk_ledger::kernel::Percent,
    out: &mut StepOutcome,
) -> Result<Amount> {
    let mut accrued = Amount::ZERO;
    for (_, sets) in by_regulated(&wage_fund(ctx, env, period)?) {
        let mut fund = Fund::default();
        for (_, f) in &sets {
            fund.fund += f.fund;
            fund.pay_base += f.pay_base;
        }
        // The percent includes the ESV of the planned pay (НП(С)БО 11 п. 13 абз. 2), so there are
        // two parts.
        let sum = fund.provision(percent);
        if sum.total().is_zero() {
            continue;
        }
        accrued += sum.total();
        let text = format!(
            "Забезпечення виплат відпусток за {}: {} % від фонду оплати праці {}",
            period.label_ua(),
            percent.value().normalize(),
            module_sdk_ledger::kernel::format_amount_ua(fund.fund)
        );
        let weights: Vec<(ReserveKey, PartWeights)> =
            sets.iter().map(|(k, f)| (k.clone(), f.weights())).collect();
        for (key, part) in split_sets(sum, &weights) {
            reserve_entries(
                ctx,
                chart,
                &key,
                part,
                |p| format!("{text} — {}", p.label()),
                out,
            )?;
        }
    }
    if accrued.is_positive() {
        out.diagnostics.push(
            Notice::new(
                N::VacationReserveAccrued,
                format!(
                    "Нараховано забезпечення виплат відпусток: {} грн",
                    module_sdk_ledger::kernel::format_amount_ua(accrued)
                ),
            )
            .into(),
        );
    }
    Ok(accrued)
}

/// A month is the first month of a reserve introduced in the course of the accounting in this base
/// if the month before it is accounted here (on or after the start of accounting), the policy kept
/// no reserve then, and 471 was left at zero. Had the reserve been kept, 471 would hold the need of
/// the unused days then. Either the enterprise had to keep it (an error of past years, НП(С)БО 6
/// п. 4), or it changes its policy (п. 9, 11, 12.1: applied as if always applied, that is
/// retrospectively, with the effect on the past years through the retained earnings at the start of
/// the year). So at the end of the month:
/// * the need on 31.12 of the previous year goes Dt 441 Ct 471 (the movement of equity «Виправлення
///   помилок» when the reserve is required, НП(С)БО 25 розд. I п. 7, otherwise «Коригування: зміна
///   облікової політики»; Ф4 р. 4010 / 4005);
/// * its growth up to the end of the month before goes to the expenses of the current year (НП(С)БО
///   6 п. 11), by the expense accounts of the need on that day (a decrease is red storno).
///
/// The need is that of the inventory ([`need_on`]): the days of the vacations the right to which
/// accumulates. Returns the amount credited to 471. If the month before is not accounted here (the
/// base starts with this month), the opening balance of 471 carries the provision of the previous
/// accounting, and nothing is charged ([`check_opening`] says when that balance is missing).
fn initial_provision(
    ctx: &ReadCtx<'_>,
    env: &Env<'_>,
    org: &Id,
    policy: &PayrollPolicy,
    period: Period,
    chart: &Chart,
    out: &mut StepOutcome,
) -> Result<Amount> {
    let Some(eve) = period.first_day().pred_opt() else {
        return Ok(Amount::ZERO);
    };
    let Some(start) = module_sdk_ledger::closing::accounting_start(ctx, org)? else {
        return Ok(Amount::ZERO);
    };
    if eve < start
        || PayrollPolicy::for_org(ctx, org, eve)?.vacation_reserve
        || !ctx
            .account_net(
                org,
                &AccountQuery::new(RESERVE_ACCOUNT),
                MomentBound::end_of_day(eve),
            )?
            .is_zero()
    {
        return Ok(Amount::ZERO);
    }
    let year_eve = NaiveDate::from_ymd_opt(period.year(), 1, 1)
        .and_then(|d| d.pred_opt())
        // saturate: the eve of 1 January of a year of the program
        // (`module_sdk_ledger::kernel::MIN_YEAR…MAX_YEAR`) always exists; the fallback is never
        // taken
        .unwrap_or(eve);
    let at_eve = need_on(ctx, env, org, policy, eve, None)?;
    // The need on 31.12 of the previous year by its parts, the pay and the ESV, each exactly (two
    // entries Дт 441 Кт 471, with the part on 471).
    let parts_of = |n: &need::Need| {
        let mut s = ReserveSum::default();
        for v in n.by_key.values() {
            s += *v;
        }
        s
    };
    let year_parts = if year_eve == eve {
        parts_of(&at_eve)
    } else {
        parts_of(&need_on(ctx, env, org, policy, year_eve, None)?)
    };
    let at_year = year_parts.total();
    if at_eve.total.is_zero() && at_year.is_zero() {
        return Ok(Amount::ZERO);
    }
    let required = crate::model::policy::reserve_required(ctx, org, eve)?;
    let movement = correction_movement(ctx, required)?;
    let what = if required {
        "виправлення помилки минулих років (НП(С)БО 6 п. 4)"
    } else {
        "зміна облікової політики (НП(С)БО 6 п. 12.1)"
    };
    year_need_entries(ctx, chart, &year_parts, year_eve, (&movement, what), out)?;
    estimate_diagnostics(&at_eve, eve, out);
    before_start_diagnostic(&at_eve.before_start, out);
    let growth = at_eve.total - at_year;
    if !growth.is_zero() {
        let text = format!(
            "Початкове забезпечення виплат відпусток: приріст потреби з {} до {}",
            module_sdk_ledger::kernel::format_date_ua(year_eve),
            module_sdk_ledger::kernel::format_date_ua(eve)
        );
        for (key, sum) in split_over(growth, &at_eve.by_key)? {
            reserve_entries(
                ctx,
                chart,
                &key,
                sum,
                |part| format!("{text} — {}", part.label()),
                out,
            )?;
        }
    }
    out.diagnostics.push(Diagnostic::from(Notice::new(
        N::VacationReserveInitial,
        format!(
            "Забезпечення виплат відпусток запроваджено з {}: початкове забезпечення {} грн — потреба на {} {} грн (Дт 441 Кт 471, {what}) і приріст потреби до {} {} грн (на витрати поточного року, НП(С)БО 6 п. 11)",
            module_sdk_ledger::kernel::format_date_ua(period.first_day()),
            module_sdk_ledger::kernel::format_amount_ua(at_eve.total),
            module_sdk_ledger::kernel::format_date_ua(year_eve),
            module_sdk_ledger::kernel::format_amount_ua(at_year),
            module_sdk_ledger::kernel::format_date_ua(eve),
            module_sdk_ledger::kernel::format_amount_ua(growth)
        ),
    )));
    Ok(at_eve.total)
}

/// The movement of equity of the correction.
fn correction_movement(ctx: &ReadCtx<'_>, required: bool) -> Result<String> {
    Ok(ctx
        .catalog_by_code(
            "equity_movement",
            if required {
                "error_correction"
            } else {
                "policy_change"
            },
        )?
        .map(|c| c.id.to_string())
        // saturate: the id of the card for the reason of the correction: if the catalog has no such
        // reason, the link stays empty.
        .unwrap_or_default())
}

/// The need on 31.12 of the previous year (Дт 441 Кт 471), the pay and the ESV apart.
fn year_need_entries(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    year_parts: &ReserveSum,
    year_eve: NaiveDate,
    (movement, what): (&str, &str),
    out: &mut StepOutcome,
) -> Result<()> {
    for part in ReservePart::ALL {
        let amount = year_parts.part(part);
        if amount.is_zero() {
            continue;
        }
        out.movements.entry(
            GlEntry::between(
                module_sdk_ledger::acc::RETAINED_PROFIT.account(),
                module_sdk_ledger::acc::VACATION_PROVISION.account(),
                amount,
            )
            .dr_subs(vec![movement.to_string()])
            .cr_analytics(chart, &reserve_side(ctx, part)?.analytics()?)
            .content(format!(
                "Початкове забезпечення виплат відпусток: потреба на {} — {what} — {}",
                module_sdk_ledger::kernel::format_date_ua(year_eve),
                part.label()
            )),
        );
    }
    Ok(())
}
