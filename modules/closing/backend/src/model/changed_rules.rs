//! The rules of the closing that a release changed and that a database of an earlier release takes up
//! from the first month neither closed nor filed ([`module_sdk_ledger::rule_start`]): a closed month keeps its
//! closing, and a new step does not make it «потребує перезакриття».

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, acts_on, changed};

use crate::regforms::j0100130::J0100130;

/// The receivables without a debtor are in the base of the reserve of doubtful debts (НП(С)БО 10
/// п. 8, 9). Formerly the step only warned about them.
pub const RESERVE_WITHOUT_DEBTOR: ChangedRule = ChangedRule {
    code: "closing.reserve_without_debtor",
    change: "резерв сумнівних боргів нараховується й на борг, у якому не вказано контрагента",
    given_in: &[GivenIn::Result],
};

/// The reserve by the act of the assessment is not above the debt on the balance date (НП(С)БО 10
/// п. 8). Formerly a debt paid after the act kept the whole reserve.
pub const RESERVE_WITHIN_DEBT: ChangedRule = ChangedRule {
    code: "closing.reserve_within_debt",
    change: "резерв сумнівних боргів за актом оцінки не більший за борг дебітора на дату балансу",
    given_in: &[GivenIn::Result],
};

/// The dividends a parent company received lower the base of the advance on those it pays (ПКУ
/// пп. 57.1-1.3 абз. 2). Formerly the advance was levied from all of them.
pub const DIVIDENDS_RECEIVED_OFFSET: ChangedRule = ChangedRule {
    code: "closing.dividends_received_offset",
    change: "авансовий внесок із дивідендів зменшують одержані дивіденди (пп. 57.1-1.3 ПКУ)",
    given_in: &[GivenIn::Form(J0100130)],
};

/// The step `closing.deferrals` writes off 39 and recognizes 69. Formerly there was no such step.
pub const DEFERRALS_BY_SCHEDULE: ChangedRule = ChangedRule {
    code: "closing.deferrals_by_schedule",
    change: "закриття списує витрати (рахунок 39) і визнає доходи (рахунок 69) майбутніх періодів за строком із картки",
    given_in: &[GivenIn::Result],
};

/// The step `closing.provisions` accrues and reviews 472–474. Formerly there was no such step.
pub const PROVISIONS_BY_POLICY: ChangedRule = ChangedRule {
    code: "closing.provisions_by_policy",
    change: "закриття нараховує забезпечення гарантій та інших витрат (рахунки 472–474) за обліковою політикою",
    given_in: &[GivenIn::Result],
};

/// The closing by cost objects: the new steps `closing.labor_allocation`, `closing.accrued_revenue`
/// and `closing.capitalization`, and the changed rules of `closing.overhead_allocation` and
/// `closing.services_cost`. A month closed before the update keeps the entries it
/// was closed with, also when it is closed again.
pub const COST_OBJECTS: ChangedRule = ChangedRule {
    code: "closing.cost_objects",
    change: "витрати закриваються за об'єктами витрат: зарплата, загальновиробничі витрати, дохід без акта, капіталізація",
    given_in: &[GivenIn::Result],
};

/// Whether the closing of `period` goes by the rules of the cost objects.
pub fn by_cost_objects(ctx: &dyn BoundedReads, org: &Id, period: Period) -> Result<bool> {
    acts_on(ctx, org, &COST_OBJECTS, period.last_day())
}

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &RESERVE_WITHOUT_DEBTOR);
    changed(m, &RESERVE_WITHIN_DEBT);
    changed(m, &DIVIDENDS_RECEIVED_OFFSET);
    changed(m, &DEFERRALS_BY_SCHEDULE);
    changed(m, &PROVISIONS_BY_POLICY);
    changed(m, &COST_OBJECTS);
}
