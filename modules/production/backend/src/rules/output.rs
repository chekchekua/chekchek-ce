//! `production.output_matches_ledger`: a document's «Випуск продукції» (`production.output`) equals
//! its entries Дт 20 / 25 / 26 Кт 23, by quantity and amount at the planned cost per product and
//! warehouse.
//!
//! **Basis.** Інструкція № 291, рах. 23 (за кредитом — фактична собівартість виготовленої
//! продукції, у кореспонденції з рахунками 20, 25, 26), рах. 25, 26; Закон № 996-XIV ст. 9 ч. 3
//! абз. 2 (the analytical register agrees with the synthetic entries).
//!
//! **What is checked.** For a document with movements of `production.output` of the kinds that go
//! to a warehouse (products, semi-finished products, by-products): per (product, warehouse), Σ
//! `qty` and Σ `plannedAmount` of the register = Σ quantity and amount of the document's own
//! entries Дт <stock account> Кт 23 for that product. These are the entries whose debit item is
//! either the product that the credit of 23 is kept for (the output at the planned cost) or a
//! product of the register (a by-product credited to the main product). The document's returnable
//! waste (Дт 20 Кт 23 of a material that is not an output) is not output. The closing's batch
//! corrections are written by the closing document and are not compared.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RecorderData,
    RuleMeta,
};

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::typed::{Kind, RegisterRecord};
use serde::Serialize;

use super::json_of;
use crate::registers::{self, OutputRecord, ReleaseKind};

/// The key of a finding: the product and the warehouse.
#[derive(Serialize)]
struct OutputKey<'a> {
    item: &'a str,
    warehouse: &'a str,
}

/// The details of a finding.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputDetails<'a> {
    item: &'a str,
    warehouse: &'a str,
    register_qty: Qty,
    register_amount: Amount,
    ledger_qty: Qty,
    ledger_amount: Amount,
}

/// Code of the rule.
pub const OUTPUT_MATCHES_LEDGER: &str = "production.output_matches_ledger";

/// See the module documentation.
pub struct OutputMatchesLedger;

impl Invariant for OutputMatchesLedger {
    fn code(&self) -> &str {
        OUTPUT_MATCHES_LEDGER
    }

    fn label(&self) -> &str {
        "Випуск продукції в регістрі відповідає проводкам Дт 20 / 25 / 26 Кт 23"
    }

    fn norm(&self) -> &str {
        "Інструкція № 291, рах. 23, 25, 26 (кореспонденції випуску); Закон № 996-XIV ст. 9 ч. 3 абз. 2"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    /// L2 of the module (`Cm·Bug`).
    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified("Інструкція № 291", "рах. 23, 25, 26", 2025, 12, 23))
            .also(Basis::verified("Закон № 996-XIV", "ст. 9 ч. 3 абз. 2", 2026, 4, 1))
            .area("production")
            .level(Level::L2)
            .gate(Gate::Commit)
            .outcome(Outcome::Bug)
            .since("0.5.0")
            .cost(Cost::PerRecorder)
            .registers(&[registers::OUTPUT])
            .legal_paths(&[crate::documents::PRODUCTION_OUTPUT])
            .violation_test(
                "modules/production/backend/tests/it/rules.rs::an_output_without_its_entry_is_rolled_back",
            )
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let register = by_register(doc)?;
        let ledger = by_ledger(ctx, doc, &register);
        let keys: BTreeSet<&Stocked> = register.keys().chain(ledger.keys()).collect();
        for key in keys {
            // saturate: a key without movements has a zero balance
            let registered = register.get(key).copied().unwrap_or_default();
            // saturate: a key without movements has a zero balance
            let booked = ledger.get(key).copied().unwrap_or_default();
            if registered != booked {
                out.push(mismatch(ctx, key, registered, booked)?);
            }
        }
        Ok(())
    }
}

/// A product put to a warehouse; a movement without one of them forms its own key (blank).
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Stocked {
    item: String,
    warehouse: String,
}

/// The output of a [`Stocked`] key: the quantity and the planned amount.
#[derive(Clone, Copy, Default, PartialEq)]
struct Put {
    qty: Qty,
    amount: Amount,
}

/// The output to stock by the movements of the register: products, semis and by-products.
fn by_register(doc: &RecorderData) -> Result<BTreeMap<Stocked, Put>> {
    let mut register: BTreeMap<Stocked, Put> = BTreeMap::new();
    for movement in doc
        .movements
        .iter()
        .filter(|movement| movement.register == registers::OUTPUT)
    {
        let output = OutputRecord::from_reg_row(&movement.row)?;
        let to_stock = match output.kind {
            Some(ReleaseKind::Product | ReleaseKind::Semi | ReleaseKind::ByProduct) => true,
            Some(ReleaseKind::Service) | None => false,
        };
        if !to_stock {
            continue;
        }
        let key = Stocked {
            // saturate: a row without an item forms its own key
            item: output.item.map(|x| x.to_string()).unwrap_or_default(),
            // saturate: a row without a warehouse forms its own key
            warehouse: output.warehouse.map(|x| x.to_string()).unwrap_or_default(),
        };
        let put = register.entry(key).or_default();
        if movement.sign < 0 {
            put.qty -= output.qty;
            put.amount -= output.planned_amount;
        } else {
            put.qty += output.qty;
            put.amount += output.planned_amount;
        }
    }
    Ok(register)
}

/// The output to stock by the entries Дт 20 / 25 / 26 Кт 23. The returnable waste of a product is
/// not output: the entry credits 23 of another product, and the register does not have the item.
fn by_ledger(
    ctx: &CheckCtx<'_>,
    doc: &RecorderData,
    register: &BTreeMap<Stocked, Put>,
) -> BTreeMap<Stocked, Put> {
    let produced: BTreeSet<&str> = register.keys().map(|key| key.item.as_str()).collect();
    let chart = &ctx.chart;
    let at = |account: &str, kind: &str, sub: &[Option<String>; 3]| -> Option<String> {
        chart
            .get(account)
            .and_then(|account| account.subconto_index(kind))
            .and_then(|i| sub[i].clone())
            .filter(|value| !value.is_empty())
    };
    let mut ledger: BTreeMap<Stocked, Put> = BTreeMap::new();
    for entry in doc.entries.iter().filter(|entry| entry.source == "primary") {
        let g = &entry.entry;
        if !chart.is_under(&g.cr, acc::PRODUCTION.code())
            || !module_sdk_ledger::invariants::is_stock_account(chart, &g.dr)
        {
            continue;
        }
        let Some(item) = at(&g.dr, Item::CODE, &g.dr_sub) else {
            continue;
        };
        let credited = at(&g.cr, Item::CODE, &g.cr_sub);
        if credited.as_deref() != Some(item.as_str()) && !produced.contains(item.as_str()) {
            continue;
        }
        // saturate: an entry without a warehouse subconto forms its own key
        let warehouse = at(&g.dr, Warehouse::CODE, &g.dr_sub).unwrap_or_default();
        let put = ledger.entry(Stocked { item, warehouse }).or_default();
        // saturate: an entry without a quantity moves none
        put.qty += g.dr_qty.unwrap_or(Qty::ZERO);
        put.amount += g.amount;
    }
    ledger
}

fn mismatch(ctx: &CheckCtx<'_>, key: &Stocked, registered: Put, booked: Put) -> Result<Finding> {
    Ok(Finding::new(format!(
        "Випуск «{}» на склад «{}»: у регістрі «Випуск продукції» {} на {}, у проводках Дт 20 / 25 / 26 Кт 23 — {} на {}",
        ctx.name(&key.item),
        ctx.name(&key.warehouse),
        module_sdk_ledger::kernel::format_qty_ua(registered.qty),
        module_sdk_ledger::kernel::format_amount_ua(registered.amount),
        module_sdk_ledger::kernel::format_qty_ua(booked.qty),
        module_sdk_ledger::kernel::format_amount_ua(booked.amount),
    ))
    .key(json_of(&OutputKey {
        item: &key.item,
        warehouse: &key.warehouse,
    })?)
    .magnitude(
        (registered.amount - booked.amount).decimal().abs()
            + (registered.qty - booked.qty).decimal().abs(),
    )
    .details(json_of(&OutputDetails {
        item: &key.item,
        warehouse: &key.warehouse,
        register_qty: registered.qty,
        register_amount: registered.amount,
        ledger_qty: booked.qty,
        ledger_amount: booked.amount,
    })?))
}
