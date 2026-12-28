//! The calculator `fop.supplier_expense`: the payments to suppliers in the expenses of an
//! entrepreneur on the general system. A payment is an expense as far as what it pays for is one
//! (пп. 177.4.5 ПКУ): never a fixed or intangible asset, an advance only when the goods or the
//! services are received ([`crate::domain::payment_matching`]). So it follows the settlements with
//! the supplier, not the money alone, and writes the register `fop.expense` on the later of the
//! payment and the receipt. Goods and materials are an expense when they are also sold or used:
//! `fop.goods_expense` books them.
//!
//! The payments that settle no contract, and the payments of the single tax payers, are booked by
//! `fop.income` as before.

use std::collections::{HashMap, HashSet};

use module_sdk_ledger::core_catalogs::OrgKind;

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::ports::AssetUsage;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::domain::payment_matching::{Expense, On, expenses};
use crate::model::changed_rules::SUPPLIER_PAYMENTS;
use crate::model::status::{Timeline, org_kind};
use crate::queries::supplier_deals::{
    DealKey, Money, SupplierDeal, deals, deals_of, supplier_deal,
};
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::registers::fop_status_marks::StatusMarkRecord;

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.supplier_expense";

/// The payment an expense comes from and the receipt it pays for.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidReceipt {
    pub contract: Id,
    pub payment: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Id>,
}

impl Attr for PaidReceipt {
    const KEY: &'static str = "paidReceipt";
}

/// The calculator.
pub struct SupplierExpenseCalculator;

impl Calculator for SupplierExpenseCalculator {
    fn code(&self) -> &str {
        CALC
    }

    fn label(&self) -> Option<&str> {
        Some("Витрати ФОП за оплатами постачальникам")
    }

    fn watches(&self) -> &[&str] {
        &[SettlementRecord::CODE, StatusMarkRecord::CODE]
    }

    /// A low-value object is an expense when it is put into use.
    fn watches_of_ports(&self, app: &module_sdk_ledger::App) -> Vec<&'static str> {
        app.port::<dyn AssetUsage>()
            .map(|p| p.in_use_register())
            .into_iter()
            .collect()
    }

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &["fop.tax_status", module_sdk_ledger::rule_start::RULE_START],
            cards: &["contract", "organization"],
            // The card of an asset says whether it is a low-value object.
            posted_cards: &["currency", "fixed_asset"],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &[ExpenseRecord::CODE],
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        if org_kind(&tx.read(), org)? == OrgKind::Legal {
            return Ok(());
        }
        let timeline = Timeline::load(&tx.read(), org)?;
        if !timeline.ever_general() {
            // Nothing to write; a status entered by mistake may have left rows.
            return delete_rows(tx, org, from, None);
        }
        for key in deals_of_keys(tx, org, keys)? {
            rebuild(tx, org, &timeline, key, from)?;
        }
        Ok(())
    }
}

/// The contracts whose expenses the changed keys move: a settlement names its contract, an asset
/// put into use — the contracts it was bought under; a change of the tax status moves them all.
fn deals_of_keys(tx: &DerivedTx<'_, '_>, org: &Id, keys: &[DimKey]) -> Result<Vec<DealKey>> {
    let read = tx.read();
    let mut out = Vec::new();
    let in_use = SupplierExpenseCalculator.watches_of_ports(tx.app());
    for key in keys {
        if key.register == SettlementRecord::CODE {
            out.extend(supplier_deal(key)?);
        } else if in_use.contains(&key.register.as_str()) {
            out.extend(deals_of_asset(&read, org, key)?);
        } else {
            out = deals(&read, org, None)?;
            break;
        }
    }
    let mut seen = HashSet::new();
    out.retain(|k| seen.insert(*k));
    Ok(out)
}

/// The contracts under which the asset of a key of the assets in use was bought.
fn deals_of_asset(ctx: &ReadCtx<'_>, org: &Id, key: &DimKey) -> Result<Vec<DealKey>> {
    let Some(asset) = module_sdk_ledger::stored_id(key.dim(0), "вимір «Необоротний актив»")?
    else {
        return Ok(Vec::new());
    };
    let Some(assets) = ctx.port::<dyn AssetUsage>() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for receipt in assets.purchases(ctx, org, Ref::new(asset))? {
        out.extend(deals_of(ctx, &receipt)?);
    }
    Ok(out)
}

/// Deletes the rows from the moment `from`: of the contract, or all of them.
fn delete_rows(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    from: Moment,
    key: Option<DealKey>,
) -> Result<()> {
    let mut q = MovementQuery::new(EXPENSE, *org)
        .after(MomentBound::Before(from))
        .source(CALC);
    if let Some(key) = key {
        q = q.filter(DimFilter::new().dim(ExpenseRecord::F.counterparty, &key.supplier));
    }
    for m in tx.movements(&q)? {
        let of_deal = match key {
            Some(key) => m
                .attr::<PaidReceipt>()?
                .is_some_and(|a| a.contract == key.contract.id()),
            None => true,
        };
        if of_deal {
            tx.delete_movements(&m.recorder_id, Some(m.line_no))?;
        }
    }
    Ok(())
}

/// The lines of the rows of one line of a settlement: more than the parts one document pays for.
const PARTS_PER_LINE: i64 = 10_000;

fn rebuild(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    timeline: &Timeline,
    key: DealKey,
    from: Moment,
) -> Result<()> {
    delete_rows(tx, org, from, Some(key))?;
    let deal = SupplierDeal::load(&tx.read(), org, key, None)?;
    let former = former_rule_through(&tx.read(), org)?;
    let general = |date: Date| timeline.general_on(date);
    let mut lines = HashMap::new();
    for e in expenses(&deal.events, &deal.matching, general) {
        let (on, moment) = booked_on(&deal, &e);
        let line = lines.entry(on).or_insert(0);
        *line += 1;
        let Some(moment) = moment else {
            continue;
        };
        let paid_on = deal.steps[e.payment].at.moment.date;
        let paid_on_general = general(paid_on);
        let of_general = paid_on_general || received_on_general(&deal, &e, timeline);
        // By the former rule the payment is in the books already; what the closed months received
        // for the money paid on the single tax is a record of the closing (`ReceivedAfterSingle`).
        let booked = former.is_some_and(|last| match e.on {
            On::Payment => paid_on <= last,
            On::Receipt { .. } if !paid_on_general => moment.date <= last,
            On::Receipt { receipt, .. } => {
                paid_on <= last && !taken_out(last, paid_on, deal.steps[receipt].at.moment.date)
            }
            On::MoneyBack { .. } => moment.date <= last,
        });
        if moment < from || !general(moment.date) || !of_general || booked {
            continue;
        }
        let at = &deal.steps[on].at;
        tx.insert_movement(
            &at.recorder().at(moment),
            &row(&deal, &e).line(at.line_no * PARTS_PER_LINE + *line),
        )?;
    }
    Ok(())
}

/// Whether the expense is of something received on the general system. An expense of the general
/// system is of its days: the money paid on the single tax is one only for what is received on the
/// general system, in whatever year it was paid (TEMPORARY: the Code says nothing of it).
fn received_on_general(deal: &SupplierDeal, e: &Expense, timeline: &Timeline) -> bool {
    match e.on {
        On::Receipt { receipt, .. }
        | On::MoneyBack {
            of: Some((receipt, _)),
            ..
        } => timeline.general_on(deal.steps[receipt].at.moment.date),
        On::Payment | On::MoneyBack { of: None, .. } => false,
    }
}

/// Services paid for on the single tax and received on the general system.
pub struct ReceivedAfterSingle {
    pub paid_on: Date,
    /// The day of the expense.
    pub on: Date,
    pub money: Money,
}

/// The services of the contract paid for on the single tax and received on the general system.
pub fn received_after_single(deal: &SupplierDeal, timeline: &Timeline) -> Vec<ReceivedAfterSingle> {
    let general = |date: Date| timeline.general_on(date);
    let mut out = Vec::new();
    for e in expenses(&deal.events, &deal.matching, general) {
        let paid_on = deal.steps[e.payment].at.moment.date;
        let (_, Some(moment)) = booked_on(deal, &e) else {
            continue;
        };
        if matches!(e.on, On::Receipt { .. })
            && timeline.taxed_single_on(paid_on)
            && received_on_general(deal, &e, timeline)
            && general(moment.date)
        {
            out.push(ReceivedAfterSingle {
                paid_on,
                on: moment.date,
                money: deal.money(e.payment, e.amount, e.before),
            });
        }
    }
    out
}

/// The step an expense is booked on and its moment: the later of the payment and the receipt, and
/// for a low-value object not before it is put into use. No moment: it is not in use yet.
fn booked_on(deal: &SupplierDeal, e: &Expense) -> (usize, Option<Moment>) {
    let (step, in_use) = match e.on {
        On::Payment => (e.payment, None),
        On::MoneyBack { at, of } => (
            at,
            of.and_then(|(receipt, part)| deal.steps[receipt].parts[part].low_value.as_ref()),
        ),
        On::Receipt { receipt, part } => (
            e.payment.max(receipt),
            deal.steps[receipt].parts[part].low_value.as_ref(),
        ),
    };
    let at = deal.steps[step].at.moment;
    let moment = match in_use {
        None => Some(at),
        Some(first_use) => first_use.as_ref().map(|m| m.moment.max(at)),
    };
    (step, moment)
}

fn row(deal: &SupplierDeal, e: &Expense) -> RegMovement {
    let money = deal.money(e.payment, e.amount, e.before);
    let (receipt, asset) = match e.on {
        On::Receipt { receipt, part }
        | On::MoneyBack {
            of: Some((receipt, part)),
            ..
        } => (
            Some(deal.steps[receipt].at.recorder_id),
            deal.steps[receipt].parts[part].asset,
        ),
        On::Payment | On::MoneyBack { of: None, .. } => (None, None),
    };
    ExpenseRecord {
        kind: ExpenseKind::Goods,
        counterparty: Some(deal.key.supplier),
        employee: None,
        tax: None,
        amount: money.gross - money.vat,
        gross: money.gross,
        vat: money.vat,
        asset,
    }
    .receipt()
    .with(&PaidReceipt {
        contract: deal.key.contract.id(),
        payment: deal.steps[e.payment].at.recorder_id,
        receipt,
    })
}

/// The last day whose payments to suppliers are expenses in full: a database of an earlier
/// release, its periods closed before the update ([`SUPPLIER_PAYMENTS`]).
pub fn former_rule_through(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
) -> Result<Option<Date>> {
    module_sdk_ledger::rule_start::fixed_through(ctx, org, &SUPPLIER_PAYMENTS)
}

/// The last day of the years that were over when the former rule ended (its last day `former`):
/// only a clarifying return corrects them.
pub fn past_through(former: Date) -> Date {
    Period::of(dates::next_day(former))
        .year_start()
        .prev()
        .last_day()
}

/// Whether an advance that the former rule booked is taken out of the expenses of its year by the
/// closing of the first open month, for nothing was received for it by the month's end: what is
/// received later follows the rule in force.
pub fn taken_out(former: Date, paid_on: Date, received_on: Date) -> bool {
    paid_on > past_through(former) && received_on > Period::of(dates::next_day(former)).last_day()
}

/// Whether the calculator books the payment of the movement `paid` of an entrepreneur on the
/// general system: a payment under a contract, after the day the former rule acts through.
pub fn books_payment(ctx: &ReadCtx<'_>, org: &Id, paid: &StoredMovement) -> Result<bool> {
    let former = former_rule_through(ctx, org)?.is_some_and(|last| paid.moment.date <= last);
    Ok(!former && !deals_of(ctx, &paid.recorder_id)?.is_empty())
}
