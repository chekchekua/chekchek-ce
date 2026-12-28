//! The commission an intermediary (a platform, a payment agent) kept of the payment of a buyer. The
//! buyer settled the whole price in money, so the settlements take the whole payment; the holder
//! gets what was credited, and the commission is an expense of the sale: Дт 93 Кт 361/362/681
//! (П(С)БО 16 п. 19; Інструкція № 291, рахунок 93).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::kernel::{Currency, Valued};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind};

use super::{Input, Plan, expense_account};
use crate::documents::common::seeded_ref;

/// The code of the seeded expense item «Комісія платіжного агента».
const INTERMEDIARY_FEE_ITEM: &str = "payment_agent_fee";

/// Moves `withheld` of the payment in `plan` from the money holder to the expenses.
pub(super) fn withhold(i: &Input<'_>, withheld: Valued, plan: &mut Plan) -> Result<()> {
    if withheld.is_zero() {
        return Ok(());
    }
    let item = seeded_ref::<ExpenseItem>(i.ctx, INTERMEDIARY_FEE_ITEM)?.map(|r| r.id());
    let account = match item {
        Some(id) => expense_account(&i.ctx.catalog_item_of(ExpenseItem::CODE, &id)?)?,
        None => acc::SELLING_EXPENSES.code().to_string(),
    };
    let subs: Vec<String> = resolve::slots_of(i.chart, &account, &[(ExpenseItem::CODE, item)])
        .map(Option::unwrap_or_default)
        .to_vec();
    let expense = Account::parse(&account, i.chart)?;

    // The commission settles the debt first, then the advance, in the order of the payment.
    let mut left = withheld;
    for leg in &mut plan.legs {
        if left.is_zero() {
            break;
        }
        let whole = leg.money.cur().amount() <= left.cur().amount();
        let part = if whole { leg.money } else { left };
        leg.money = leg.money.checked_sub(part)?;
        left = left.checked_sub(part)?;

        let settled = Account::parse(&leg.account, i.chart)?;
        let mut entry = GlEntry::between(expense.clone(), settled, part.uah())
            .dr_subs(subs.clone())
            .cr_subs(leg.subs.clone())
            .content("Комісія, утримана посередником з оплати покупця");
        if i.foreign && i.chart.get(&leg.account).is_some_and(|a| a.currency) {
            entry = entry.cr_cur_read(Currency::parse(&i.holder.currency), part.cur().amount());
        }
        plan.extra.push(entry);
    }
    Ok(())
}
