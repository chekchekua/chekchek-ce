//! The calculator `inventory.off_balance`: the off-balance record of a shortage or spoilage written
//! off with no culpable person (the warehouse side of «Списання товарів»).
//!
//! **Basis.** П(С)БО 9 «Запаси» п. 27: «Суми нестач і втрат від псування цінностей до прийняття
//! рішення про конкретних винуватців відображаються на позабалансових рахунках»; Положення про
//! інвентаризацію (наказ Мінфіну № 879) розд. IV п. 4 абз. 5 — нестача цінностей понад норми
//! природного убутку і втрати від псування без установлених винних «зараховуються на позабалансовий
//! рахунок до моменту встановлення винних осіб або закриття справи»; МР № 2 п. 5.7 абз. 3 і
//! Інструкція № 291 — субрахунок 072 «Невідшкодовані нестачі і втрати від псування цінностей».
//!
//! **What the calculator does.** The cost of the spoiled goods is known only after
//! `inventory.costing` has issued them, so, like `inventory.conditional`, this calculator watches
//! `stock` and runs after `inventory.costing`. For every posted document whose costing requests
//! carry [`ATTR`] (`inventory.stock_writeoff` with the reason «Нестача» or «Псування» and no
//! culpable person, including a shortage of an inventory count written off «на підставі» it) it
//! books Dt 072 (off-balance, no credit) of the cost written off, per row. The natural loss within
//! the norms is never marked; a waybill marks the unjustified consumption of fuel above the norm
//! written off on 947. The record leaves 072 as the retail write-off does: through a manual
//! operation Кт 072 when the culprit is found (with Дт 375 Кт 716) or the case is closed.
//!
//! A shortage beyond the stock is valued provisionally; the receipt that covers it corrects its
//! cost at its own date, and 072 changes with 947 on that date with either sign
//! (`module_sdk_ledger::stock::cost_steps`).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::calc::{CalcDifference, KeptRows};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, RULE_START};
use module_sdk_ledger::stock::COSTING;
use module_sdk_ledger::stock::cost_steps::{
    self, FormerReversal, RowCosts, cost_steps, recorders_of_keys,
};
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::stock_writeoff::{StockWriteoff, StockWriteoffHeader, WriteoffReason};

/// Source of the calculator's entries.
pub const CODE: &str = "inventory.off_balance";
/// Attribute of the costing requests whose cost goes to the off-balance account. The mark belongs
/// to the engine, so a document of any module can mark its request
/// ([`module_sdk_ledger::stock::with_off_balance`]).
pub const ATTR: &str = module_sdk_ledger::stock::OFF_BALANCE;
/// The off-balance account of losses before the culprits are found (Інструкція № 291, субрах.
/// 072 «Невідшкодовані нестачі і втрати від псування цінностей»).
pub const ACCOUNT: &str = acc::UNCOMPENSATED_SHORTAGES.code();

/// A later receipt that corrects the cost of a shortage beyond the stock changes 072 at its own date,
/// as it changes 947. Formerly a dearer one rewrote the record of the write-off and a cheaper one
/// changed nothing.
pub const OFF_BALANCE_BY_COVER_DATE: ChangedRule = ChangedRule {
    code: "inventory.off_balance_by_cover_date",
    change: "нестачу на рахунку 072 виправляє дата надходження, яке закрило нестачу залишку",
    given_in: &[GivenIn::Result],
};

fn marked(req: &CostingRequest) -> bool {
    req.attrs.as_ref().and_then(|a| a.get(ATTR)).is_some()
}

pub struct OffBalanceCalculator;

impl Calculator for OffBalanceCalculator {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> Option<&str> {
        Some("Нестачі і втрати від псування до встановлення винних (072)")
    }

    /// What it reads besides the books (`Calculator::reads`).
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[RULE_START],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn watches(&self) -> &[&str] {
        &[StockRecord::CODE]
    }

    /// It reads the cost `inventory.costing` has just written off in the same round.
    fn after(&self) -> &[&'static str] {
        &[COSTING]
    }

    /// Dt 072 (off-balance).
    fn writes(&self) -> Writes {
        Writes {
            accounts: &[ACCOUNT],
            ..Writes::NOTHING
        }
    }

    fn before_repost(&self, ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<KeptRows>> {
        let lines = lines_of(ctx, recorder)?;
        let amounts = |costs: &RowCosts| Ok(of_rows(&lines, costs));
        let rule = &OFF_BALANCE_BY_COVER_DATE;
        cost_steps::before_repost(ctx, CODE, recorder, StockRecord::CODE, rule, amounts)
    }

    fn verify(&self, tx: &mut DerivedTx<'_, '_>, org: &Id) -> Result<Vec<CalcDifference>> {
        cost_steps::verify(self, tx, org, &OFF_BALANCE_BY_COVER_DATE)
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let recorders = recorders_of_keys(tx, org, keys, from, &[StockRecord::CODE], |req| {
            Ok(marked(req))
        })?;
        for id in recorders {
            rebuild(tx, &id)?;
        }
        Ok(())
    }
}

/// The marked lines of a document and the content of their requests. A document of another module
/// (the unjustified consumption of fuel on 947) names its loss itself.
fn lines_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<BTreeMap<i64, String>> {
    Ok(ctx
        .recorder_costing_requests(recorder)?
        .into_iter()
        .map(|r| r.request)
        .filter(marked)
        .map(|r| (r.line_no, r.content))
        .collect())
}

/// The costs of the marked rows.
fn of_rows(lines: &BTreeMap<i64, String>, costs: &RowCosts) -> Vec<Amount> {
    lines.keys().filter_map(|l| costs.get(l).copied()).collect()
}

/// Rebuilds the off-balance record of one write-off: its own cost with the document, and each
/// correction of the cost at the date of the receipt that made it.
fn rebuild(tx: &mut DerivedTx<'_, '_>, id: &Id) -> Result<()> {
    let Some(doc) = tx.document_opt(id)? else {
        tx.delete_gl_entries(id, None)?;
        return Ok(());
    };
    let lines = lines_of(&tx.read(), id)?;
    let rule = (&OFF_BALANCE_BY_COVER_DATE, FormerReversal::LeftOut);
    let steps = cost_steps(tx, &doc, StockRecord::CODE, rule, |costs| {
        Ok(of_rows(&lines, costs))
    })?;
    tx.delete_gl_entries(id, None)?;
    let writeoff = if doc.doc_type == StockWriteoff::CODE {
        Some(content(doc.header.read(StockWriteoffHeader::F.reason)?))
    } else {
        None
    };
    let mut set = MovementSet::new();
    for step in &steps {
        for (line, of_request) in &lines {
            let amount = step.change_of(*line);
            if amount.is_zero() {
                continue;
            }
            let mut text = match writeoff {
                Some(what) => format!("{what}, {}", doc.number),
                None => format!("{of_request} — до встановлення винних"),
            };
            if step.correction {
                text = format!("{text}: коригування собівартості списаного понад залишок");
            }
            set.entry(
                GlEntry::debit_only(ACCOUNT, amount)
                    .content(text)
                    .line(*line)
                    .at(step.at),
            );
        }
    }
    if set.is_empty() {
        return Ok(());
    }
    let recorder = Recorder::of(&doc);
    tx.write_movements(&recorder, set)
}

/// The content of the off-balance entry for each write-off reason.
fn content(reason: Option<WriteoffReason>) -> &'static str {
    match reason {
        Some(WriteoffReason::Spoilage) => "Втрати від псування до встановлення винних",
        // A shortage or spoilage goes to 072, and the part of a natural loss beyond the norms is a
        // shortage. An entry for another reason (none is written) would count as a shortage too.
        Some(
            WriteoffReason::Shortage
            | WriteoffReason::NaturalLoss
            | WriteoffReason::Admin
            | WriteoffReason::Selling
            | WriteoffReason::Production
            | WriteoffReason::Overhead
            | WriteoffReason::WarrantyRepair
            | WriteoffReason::Capital
            | WriteoffReason::MartialDestruction
            | WriteoffReason::DefenseTransfer,
        )
        | None => "Нестача до встановлення винних",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attribute_joins_the_others() {
        let rate = module_sdk_ledger::registers::attrs::with_attr(
            None,
            &crate::calculators::inventory_conditional::attrs(
                module_sdk_ledger::vat::VatRate::Twenty,
                None,
            ),
        );
        let req = CostingRequest::new(
            module_sdk_ledger::typed::Ref::new(Id::new()),
            module_sdk_ledger::typed::Ref::new(Id::new()),
            Qty::from_int(1),
            "947",
        )
        .attrs(module_sdk_ledger::stock::with_off_balance(Some(rate)));
        assert!(marked(&req));
        assert!(
            req.attrs
                .as_ref()
                .unwrap()
                .get(crate::calculators::inventory_conditional::ATTR)
                .is_some()
        );
        let plain = CostingRequest::new(
            module_sdk_ledger::typed::Ref::new(Id::new()),
            module_sdk_ledger::typed::Ref::new(Id::new()),
            Qty::from_int(1),
            "947",
        );
        assert!(!marked(&plain));
    }
}
