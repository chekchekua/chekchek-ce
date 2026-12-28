//! Calculator `trade.return_diff`: the price difference on returns to suppliers.
//!
//! A supplier return writes goods off at cost through costing requests Dt 631 / 632 Ct 281 (the
//! amount is known only after the `inventory.costing` calculator of `mod-inventory` has valued
//! them), while the debt to the supplier decreases by the return price. This calculator watches
//! `stock`, and for every supplier return whose write-off was (re)valued it books the difference
//! **by row** ([`crate::domain::return_diff`]: НП(С)БО 1 розд. IV п. 3 абз. 2 forbids netting
//! income and expense): Dt 631 / 632 Ct 719 for the rows above cost, Dt 949 Ct 631 / 632 for the
//! rows below cost. For a currency contract the return price of a row is taken at the rate of the
//! receipt (the request carries it as `net`), and the entry on 632 has the currency amount 0: the
//! document itself books the exchange part of the debt reduction (714 / 945).
//!
//! Goods returned beyond the stock are valued provisionally; the receipt that covers the shortage
//! corrects their cost at its own date, and the difference changes on that date with either sign, so
//! the debt to the supplier decreases by the return price on any day
//! (`module_sdk_ledger::stock::cost_steps`).
//!
//! Nothing is booked while the write-off has not been valued (no derived `stock` movements, e.g.
//! without `mod-inventory`).

use module_sdk_ledger::calc::{CalcDifference, KeptRows};
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, RULE_START};
use module_sdk_ledger::stock::STOCK;
use module_sdk_ledger::stock::cost_steps::{
    self, FormerReversal, RowCosts, cost_steps, recorders_of_keys,
};
use module_sdk_ledger::typed::TypedRow;

use crate::documents::supplier_return::SupplierReturnHeader;

use crate::documents::supplier_return::RETURN_ATTR;
use crate::domain::return_diff::{ReturnDifferences, return_differences};
use crate::model::accounts::TradeAccounts;
use crate::setup::seed::{RETURN_GAIN_ITEM, RETURN_LOSS_ITEM};

/// Source code of the calculator's entries.
pub const CODE: &str = "trade.return_diff";

/// A later receipt that corrects the cost of goods returned beyond the stock changes the difference
/// at its own date. Formerly the difference of the return itself was rewritten.
pub const RETURN_DIFF_BY_COVER_DATE: ChangedRule = ChangedRule {
    code: "trade.return_diff_by_cover_date",
    change: "різницю ціни повернення постачальнику виправляє дата надходження, яке закрило нестачу залишку",
    given_in: &[GivenIn::Result],
};

/// See the module documentation.
pub struct ReturnPriceDifference;

/// Data a supplier-return costing request carries for the calculator.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReturnLine {
    net: Amount,
    /// The contract currency (a currency contract).
    currency: Option<String>,
}

/// The return line of a costing request of a supplier return (`None` for a request of another
/// document). The posting of the return writes the attribute, so an amount that does not read is an
/// error, not «no return» (otherwise the price difference would silently not be booked). So is a
/// currency line without its currency: the posting writes the currency of every currency line, so
/// such a line is a defect.
fn return_line(req: &CostingRequest) -> Result<Option<ReturnLine>> {
    let Some(obj) = req
        .attrs
        .as_ref()
        .and_then(|a| a.get(RETURN_ATTR))
        .and_then(Value::as_object)
    else {
        return Ok(None);
    };
    // The attribute carries the currency of the contract and the flag of a document in it: the
    // errors name them by the labels of those fields.
    let prices = crate::documents::model::ContractCurrencyFields::F;
    let currency = obj
        .opt_text_of("currency", prices.currency_code.label())?
        .filter(|c| !c.is_empty());
    if obj.flag_of("foreign", prices.foreign_currency.label())? && currency.is_none() {
        return Err(Error::internal(
            "повернення постачальнику: валютний рядок запиту собівартості без валюти",
        ));
    }
    Ok(Some(ReturnLine {
        net: obj.get_amount("net")?,
        currency,
    }))
}

impl Calculator for ReturnPriceDifference {
    fn code(&self) -> &str {
        CODE
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &["accounting_policy", RULE_START],
            cards: &[],
            posted_cards: &["counterparty", "expense_item", "income_item"],
            tables: &[],
            document_tables: &[],
        }
    }
    fn label(&self) -> Option<&str> {
        Some("Різниця ціни повернення")
    }

    fn watches(&self) -> &[&str] {
        &[STOCK]
    }

    // No `after`: the calculator reads the write-off valued by `inventory.costing` (derived `stock`
    // movements), and those movements re-trigger it, so it converges in the next round. It is
    // registered before `inventory.costing` (module order: trade, then inventory) and so runs before it in
    // every round.

    /// The difference entries: Dt 631 Ct 719 / Dt 949 Ct 631 (632 for a nonresident,
    /// and for a currency contract); the policy `trade_accounts` may name other accounts.
    fn writes(&self) -> Writes {
        Writes {
            accounts: const {
                &[
                    module_sdk_ledger::acc::SUPPLIERS.code(),
                    module_sdk_ledger::acc::FOREIGN_SUPPLIERS.code(),
                    module_sdk_ledger::acc::OTHER_OPERATING_INCOME_ITEMS.code(),
                    module_sdk_ledger::acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
                ]
            },
            ..Writes::NOTHING
        }
    }

    fn before_repost(&self, ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<KeptRows>> {
        let lines = lines_of(ctx, recorder)?;
        let amounts = |costs: &RowCosts| Ok(amounts(&lines, costs));
        cost_steps::before_repost(
            ctx,
            CODE,
            recorder,
            STOCK,
            &RETURN_DIFF_BY_COVER_DATE,
            amounts,
        )
    }

    fn verify(&self, tx: &mut DerivedTx<'_, '_>, org: &Id) -> Result<Vec<CalcDifference>> {
        cost_steps::verify(self, tx, org, &RETURN_DIFF_BY_COVER_DATE)
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let recorders = recorders_of_keys(tx, org, keys, from, &[STOCK], |req| {
            Ok(return_line(req)?.is_some())
        })?;
        for id in recorders {
            rebuild(tx, &id)?;
        }
        Ok(())
    }
}

/// The price differences of the rows `lines` at the cost `costs` (none for a row not valued yet).
fn differences(lines: &[(i64, ReturnLine)], costs: &RowCosts) -> ReturnDifferences {
    return_differences(
        lines
            .iter()
            .filter_map(|(line, l)| costs.get(line).map(|c| (l.net, *c))),
    )
}

/// The return lines of a document by the line of the costing request.
fn lines_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Vec<(i64, ReturnLine)>> {
    let mut lines = Vec::new();
    for r in ctx.recorder_costing_requests(recorder)? {
        if let Some(l) = return_line(&r.request)? {
            lines.push((r.request.line_no, l));
        }
    }
    Ok(lines)
}

/// The amounts of the entries at the cost `costs`.
fn amounts(lines: &[(i64, ReturnLine)], costs: &RowCosts) -> Vec<Amount> {
    let d = differences(lines, costs);
    vec![d.gain, d.loss]
}

/// Rebuilds the difference entries of one supplier return: of its own cost at the return, and the
/// change of each correction of the cost at the date of the receipt that made it.
fn rebuild(tx: &mut DerivedTx<'_, '_>, id: &Id) -> Result<()> {
    let Some(doc) = tx.document_opt(id)? else {
        tx.delete_gl_entries(id, None)?;
        return Ok(());
    };
    let lines = lines_of(&tx.read(), id)?;
    // The former rule refused a receipt cheaper than the goods returned beyond the stock.
    let rule = (&RETURN_DIFF_BY_COVER_DATE, FormerReversal::Refused);
    let steps = cost_steps(tx, &doc, STOCK, rule, |costs| Ok(amounts(&lines, costs)))?;
    tx.delete_gl_entries(id, None)?;
    if lines.is_empty() || steps.is_empty() {
        return Ok(());
    }
    // The currency of the debt on 632 for a currency contract (the difference carries no amount in
    // it: the price difference is in hryvnias).
    let currency = lines
        .iter()
        .find_map(|(_, l)| l.currency.as_deref())
        .map(|c| Currency::parse(c.trim()).map_err(|e| Error::validation(e.to_string())))
        .transpose()?;
    let acc = TradeAccounts::for_org(tx, &doc.org, doc.date)?;
    let chart = tx.chart()?;
    let f = SupplierReturnHeader::F;
    let cp = doc.header.read_req(f.counterparty)?.id();
    let contract = doc.header.read_req(f.contract)?.id();
    let gain = tx.require_catalog_by_code("income_item", RETURN_GAIN_ITEM)?;
    let loss = tx.require_catalog_by_code("expense_item", RETURN_LOSS_ITEM)?;
    // The payable of the party (632 for a nonresident also under a hryvnia contract).
    let party = module_sdk_ledger::settlements::foreign_accounts(tx, &cp)?;
    let payable = module_sdk_ledger::typed::Account::parse(acc.supplier_account(party), &chart)?;
    let mut entries = Vec::new();
    for step in steps {
        let content = if step.correction {
            format!(
                "Коригування різниці між ціною повернення та собівартістю: товар, повернутий понад залишок, покрило надходження, {}",
                doc.number
            )
        } else {
            format!(
                "Різниця між ціною повернення та собівартістю, {}",
                doc.number
            )
        };
        let before = differences(&lines, &step.before);
        let after = differences(&lines, &step.after);
        let (more_gain, more_loss) = (after.gain - before.gain, after.loss - before.loss);
        if !more_gain.is_zero() {
            let mut e = GlEntry::between(payable.clone(), acc.other_income.clone(), more_gain)
                .dr_subs([cp, contract])
                .cr_subs([gain.id]);
            if let Some(c) = currency {
                e = e.dr_cur(CurAmount::zero(c));
            }
            entries.push(e.content(content.clone()).at(step.at));
        }
        if !more_loss.is_zero() {
            let mut e = GlEntry::between(acc.other_expense.clone(), payable.clone(), more_loss)
                .dr_subs([loss.id])
                .cr_subs([cp, contract]);
            if let Some(c) = currency {
                e = e.cr_cur(CurAmount::zero(c));
            }
            entries.push(e.content(content).at(step.at));
        }
    }
    let recorder = Recorder::of(&doc);
    for (line, entry) in (1i64..).zip(entries) {
        tx.insert_gl_entry(&recorder, &entry.line(line), &chart)?;
    }
    Ok(())
}
