//! The labour costs of the piece workers on the products of their orders, when the production module
//! costs 23 itself: Дт 23 [the item; the division; the product] Кт 23 [the same without a product],
//! an internal turnover (НП(С)БО 16 п. 11, 13, 14). It is a part of the step
//! `closing.labor_allocation`, so it runs before the steps of production divide the costs without a
//! product and the overheads by their bases: the pay is in a base once, on its product.
//!
//! The formula is [`crate::domain::piece_work`].

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::LaborHours;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::domain::format::money;
use crate::domain::piece_work::{by_product, within_balances};
use crate::rules::notices::ClosingNotice;

/// Moves the costs of the orders of `period` to their products.
pub(super) fn to_products(
    read: &ReadCtx<'_>,
    port: &dyn LaborHours,
    org: &Id,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    let work = port.piece_work(read, Ref::new(*org), period)?;
    if work.pay.is_empty() {
        return Ok(());
    }
    let mut balances: BTreeMap<CarriedSide, Amount> = BTreeMap::new();
    let production = AccountQuery::new(acc::PRODUCTION.code());
    for row in read.account_balance_by_side(org, &production, end_of(period))? {
        *balances.entry(row.side).or_default() += row.net;
    }
    let (moved, missing) = within_balances(by_product(&work)?, &balances)?;

    let account = acc::PRODUCTION.account();
    let names = read.names();
    let mut total = Amount::ZERO;
    for ((side, product), amount) in moved {
        let product = product.to_string();
        let [article, division, _] = side.sub.clone();
        let content = format!("Оплата праці за нарядами: «{}»", names.opt(Some(&product)));
        out.movements.entry(
            GlEntry::between(account.clone(), account.clone(), amount)
                // The set of the pool says nothing about the product.
                .dr_carried(
                    &side
                        .regulated()
                        .with_sub([article, division, Some(product)]),
                )
                .cr_carried(&side)
                .internal_turnover()
                .content(content),
        );
        total += amount;
    }

    if !total.is_zero() {
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::PieceWorkAllocated,
            format!(
                "Оплату праці за нарядами з рахунку 23 віднесено на вироби: {}",
                money(total)
            ),
        )));
    }
    if missing.is_positive() {
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::PieceWorkOverBalance,
            format!(
                "Оплати праці за нарядами на {} не віднесено на вироби: на рахунку 23 без виробу її вже немає. Перевірте, чи не перенесено її ручною операцією",
                money(missing)
            ),
        )));
    }
    Ok(())
}
