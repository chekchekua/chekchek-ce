//! The rules of the payroll that a release changed and that a database of an earlier release takes
//! up from the first month neither closed nor filed ([`module_sdk_ledger::rule_start`]).

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{
    ChangedRule, GivenIn, RULE_START, changed, changed_formerly, fixed_through,
};

/// The salary of a week longer than the normal one at critical infrastructure grows in proportion
/// (ч. 7 ст. 6 Закону № 2136-IX). Formerly the program paid the salary of the card, and the
/// accountant entered it already increased: the recalculation of the past months must not raise it
/// once more in the months closed that way.
pub const LONGER_WEEK_SALARY: ChangedRule = ChangedRule {
    code: "payroll.longer_week_salary",
    change: "оклад за довший робочий тиждень зростає пропорційно (ч. 7 ст. 6 Закону № 2136-IX)",
    given_in: &[GivenIn::TaxCalculation, GivenIn::Result],
};

/// The salary of a longer week grows only when the schedule says it is set for the normal week.
/// An earlier release raised it without asking; its databases keep doing so in the open months until
/// the accountant states the week, and their closed months stay as they were paid.
pub const SALARY_WEEK_STATED: ChangedRule = ChangedRule {
    code: "payroll.salary_week_stated",
    change: "оклад за довший робочий тиждень зростає, лише якщо графік каже, що оклад установлено за звичайний тиждень",
    given_in: &[GivenIn::TaxCalculation, GivenIn::Result],
};

/// What a payment pays off of a debt that no act stands for (an opening balance of 663) is not an
/// advance, so the next act does not take the taxes withheld on it
/// ([`crate::payroll::documents::gph_act`]). Formerly it took them, and the act withheld less than
/// the tax of its fee.
pub const ADVANCE_OVER_DEBT: ChangedRule = ChangedRule {
    code: "payroll.advance_over_debt",
    change: "виплата в рахунок боргу за вступними залишками не вважається авансом, тож наступний акт утримує податки з усієї винагороди",
    given_in: &[GivenIn::TaxCalculation, GivenIn::Result],
};

/// The benefit for a child with a disability is added to the benefit for the other children
/// (пп. 169.3.1 ПКУ). Formerly the larger of the two applied, and the tax was withheld in excess.
pub const PSP_CHILDREN_SUM: ChangedRule = ChangedRule {
    code: "payroll.psp_children_sum",
    change: "податкова соціальна пільга на дитину з інвалідністю додається до пільги на інших дітей (пп. 169.3.1 ПКУ)",
    given_in: &[GivenIn::TaxCalculation],
};

/// No deduction is taken from the severance, the maternity benefit and the other income of ст. 73
/// Закону № 1404-VIII (ст. 129 КЗпП). Formerly they were in the base of the writs and of the
/// limits. What is withheld by the writs is in no form of the reports.
pub const WRIT_PROTECTED_INCOME: ChangedRule = ChangedRule {
    code: "payroll.writ_protected_income",
    change: "утримання за виконавчими документами й наказами не беруться з вихідної допомоги, допомоги по вагітності та пологах та інших виплат, на які стягнення не звертають (ст. 73 Закону № 1404-VIII, ст. 129 КЗпП)",
    given_in: &[],
};

/// The payroll of the month of the decision accrues the sick pay (ч. 3 ст. 22, п. 1 ч. 2 ст. 24
/// Закону № 1105-XIV). Formerly it was accrued in the month the leaf was closed in, also when the
/// decision was made in the next one.
pub const SICK_PAY_BY_ASSIGNMENT: ChangedRule = ChangedRule {
    code: "payroll.sick_pay_by_assignment",
    change: "лікарняні нараховує зарплата місяця, у якому ухвалено рішення про призначення допомоги",
    given_in: &[GivenIn::TaxCalculation, GivenIn::Result],
};

/// How the books of an organization paid a longer week before [`SALARY_WEEK_STATED`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LongerWeekHistory {
    /// The last day paid by a release that did not raise the salary at all.
    pub plain_through: Option<NaiveDate>,
    /// The release that raised without asking took over older books and raised the salaries of their
    /// schedules, which have no mark of their own.
    pub raised_unmarked: bool,
    /// The last day fixed when the statement became necessary: paid by the former rule.
    pub former_through: Option<NaiveDate>,
}

impl LongerWeekHistory {
    pub fn load(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id) -> Result<Self> {
        let taken_over = ctx.info_history(RULE_START, Some(org), &[LONGER_WEEK_SALARY.code])?;
        Ok(LongerWeekHistory {
            plain_through: fixed_through(ctx, org, &LONGER_WEEK_SALARY)?,
            raised_unmarked: !taken_over.is_empty(),
            former_through: fixed_through(ctx, org, &SALARY_WEEK_STATED)?,
        })
    }
}

/// Registers the rules. The start of [`LONGER_WEEK_SALARY`] is not recorded any more: its record
/// tells the books that the release raising without asking has opened.
pub fn register(m: &mut ModuleBuilder<'_>) {
    changed_formerly(m, &LONGER_WEEK_SALARY);
    changed(m, &SALARY_WEEK_STATED);
    changed(m, &ADVANCE_OVER_DEBT);
    changed(m, &PSP_CHILDREN_SUM);
    changed(m, &WRIT_PROTECTED_INCOME);
    changed(m, &SICK_PAY_BY_ASSIGNMENT);
}
