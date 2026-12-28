//! The calculator `consignment.off_balance`: the off-balance record of a shortage of our
//! inventories at a commission agent or a processor while the claim is not recognised yet.
//!
//! **Basis.** МР № 2 з обліку запасів (наказ Мінфіну від 10.01.2007 № 2) п. 5.10: the owner writes
//! off the stock that the custodian lost «з включенням до інших операційних витрат за дебетом
//! субрахунку 947 … і внесенням даних до позабалансового субрахунку 072». The receivable and the
//! income of 716 are recorded only «на підставі документів про задоволення позову або інших
//! документів досудового врегулювання», with «одночасним виключенням даних з позабалансового
//! субрахунку 072». This applies to goods at a processor and a commission agent (206 / 283) by
//! analogy with the custody of п. 5.10. See also П(С)БО 9 п. 27 and Інструкція № 291, субрах. 072.
//!
//! **What the calculator does.** The cost of the shortage is known only after the costing protocol
//! provider has issued it, so, like `consignment.conditional`, it watches
//! `consignment.stock_at_agents` and runs after that provider. For every posted «Списання запасів у
//! комісіонера (переробника)» whose costing requests carry [`ATTR`] (a write-off without an amount
//! to compensate, that is, the claim not recognised), it books Dt 072 (off-balance, no credit) of
//! the cost written off, per row. When the counterparty agrees or the court decides, a manual
//! operation takes the record off 072 (Кт 072) with Дт 375 Кт 716. The same rule for the warehouse
//! is `inventory.off_balance` of «Списання товарів». A receipt that later covers goods handed over
//! beyond the stock changes 072 with 947 at its own date.

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::calc::{CalcDifference, CalculatorKind, KeptRows};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, RULE_START};
use module_sdk_ledger::stock::COSTING;
use module_sdk_ledger::stock::cost_steps::{
    self, FormerReversal, RowCosts, cost_steps, recorders_of_keys,
};
use module_sdk_ledger::typed::Kind;

use crate::documents::codes::AgentStockWriteoff;
use crate::registers::AgentStockRecord;

module_sdk_ledger::calculator_kind!(
    /// `consignment.off_balance`: Dt 072 of a shortage at an agent before the claim is recognised.
    pub ConsignmentOffBalance = "consignment.off_balance"
);

/// Source of the calculator's entries.
pub const CODE: &str = ConsignmentOffBalance::CODE;
/// Attribute of the costing requests whose cost goes to the off-balance account.
pub const ATTR: &str = "offBalance";
/// The off-balance account of losses before the culprit compensates them (Інструкція № 291,
/// субрах. 072 «Невідшкодовані нестачі і втрати від псування цінностей»).
pub const ACCOUNT: &str = acc::UNCOMPENSATED_SHORTAGES.code();

/// A later receipt that corrects the cost of goods handed over beyond the stock changes 072 at its
/// own date, as it changes 947. Formerly a dearer one rewrote the record of the write-off and a
/// cheaper one changed nothing.
pub const AGENT_SHORTAGE_BY_COVER_DATE: ChangedRule = ChangedRule {
    code: "consignment.shortage_by_cover_date",
    change: "нестачу в комісіонера чи переробника на рахунку 072 виправляє дата надходження, яке закрило нестачу залишку",
    given_in: &[GivenIn::Result],
};

/// A costing request with [`ATTR`] added to its other attributes.
pub fn mark(req: CostingRequest) -> CostingRequest {
    req.attr_value(ATTR, json!(ACCOUNT))
}

fn marked(req: &CostingRequest) -> bool {
    req.attrs.as_ref().and_then(|a| a.get(ATTR)).is_some()
}

/// `consignment.off_balance`.
pub struct OffBalanceCalculator;

impl Calculator for OffBalanceCalculator {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> Option<&str> {
        Some("Нестачі в комісіонерів і переробників до визнання претензії (072)")
    }

    /// What it reads besides the books (`Calculator::reads`).
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[RULE_START],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn watches(&self) -> &[&str] {
        &[AgentStockRecord::CODE]
    }

    /// It reads the cost the provider has just written off in the same round.
    fn after_if_registered(&self) -> &[&'static str] {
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
        let rule = &AGENT_SHORTAGE_BY_COVER_DATE;
        cost_steps::before_repost(ctx, CODE, recorder, AgentStockRecord::CODE, rule, amounts)
    }

    fn verify(&self, tx: &mut DerivedTx<'_, '_>, org: &Id) -> Result<Vec<CalcDifference>> {
        cost_steps::verify(self, tx, org, &AGENT_SHORTAGE_BY_COVER_DATE)
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let registers = &[AgentStockRecord::CODE];
        let recorders = recorders_of_keys(tx, org, keys, from, registers, |r| Ok(marked(r)))?;
        for id in recorders {
            rebuild(tx, &id)?;
        }
        Ok(())
    }
}

/// The marked lines of a document.
fn lines_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<BTreeSet<i64>> {
    Ok(ctx
        .recorder_costing_requests(recorder)?
        .into_iter()
        .map(|r| r.request)
        .filter(marked)
        .map(|r| r.line_no)
        .collect())
}

/// The costs of the marked rows.
fn of_rows(lines: &BTreeSet<i64>, costs: &RowCosts) -> Vec<Amount> {
    lines.iter().filter_map(|l| costs.get(l).copied()).collect()
}

/// Rebuilds the off-balance record of one write-off: its own cost with the document, and each
/// correction of the cost at the date of the receipt that made it.
fn rebuild(tx: &mut DerivedTx<'_, '_>, id: &Id) -> Result<()> {
    let doc = tx
        .document_opt(id)?
        .filter(|doc| doc.doc_type == AgentStockWriteoff::CODE);
    let Some(doc) = doc else {
        tx.delete_gl_entries(id, None)?;
        return Ok(());
    };
    let lines = lines_of(&tx.read(), id)?;
    let rule = (&AGENT_SHORTAGE_BY_COVER_DATE, FormerReversal::LeftOut);
    let steps = cost_steps(tx, &doc, AgentStockRecord::CODE, rule, |costs| {
        Ok(of_rows(&lines, costs))
    })?;
    tx.delete_gl_entries(id, None)?;
    let mut set = MovementSet::new();
    for step in &steps {
        for line in &lines {
            let amount = step.change_of(*line);
            if amount.is_zero() {
                continue;
            }
            let correction = if step.correction {
                ": коригування собівартості переданого понад залишок"
            } else {
                ""
            };
            set.entry(
                GlEntry::debit_only(ACCOUNT, amount)
                    .content(format!(
                        "Нестача в контрагента до визнання претензії, {}{correction}",
                        doc.number
                    ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_joins_the_other_attributes() {
        let req = CostingRequest::new(
            module_sdk_ledger::typed::Ref::new(Id::new()),
            module_sdk_ledger::typed::Ref::new(Id::new()),
            Qty::from_int(1),
            "947",
        )
        .with(&module_sdk_ledger::vat::conditional::attrs(
            module_sdk_ledger::vat::VatRate::Twenty,
            None,
        ));
        let req = mark(req);
        assert!(marked(&req));
        assert!(
            req.attrs
                .as_ref()
                .and_then(|a| a.get(module_sdk_ledger::vat::conditional::ATTR))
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
