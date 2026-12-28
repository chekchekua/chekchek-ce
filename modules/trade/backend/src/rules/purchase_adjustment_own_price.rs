//! `trade.purchase_adjustment_own_price` (a document rule, a warning): «Коригування надходження»
//! changes the price of every row of the receipt from its own price.
//!
//! **Basis.** НП(С)БО 9 п. 9: the first cost is less the discounts of the supplier; ПКУ п. 192.1: the
//! tax credit changes with the compensation of the supply.
//!
//! **What is judged.** The amounts stored in the rows of the document against those by the rows of
//! the receipt ([`crate::documents::purchase_adjustment::own_price_change`]). An earlier release took
//! the price of the first row of the receipt for every row of the same item, so a receipt with one
//! item at 100,00 and at 80,00 gave a discount of 380,00 instead of 180,00. Reposting keeps the
//! amounts of the document; saving it again computes them anew.

use module_sdk_ledger::format;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RecorderData,
    RuleMeta,
};
use serde::Serialize;

use crate::documents::codes::PURCHASE_ADJUSTMENT;
use crate::documents::purchase_adjustment::own_price_change;

/// Code of the rule.
pub const CODE: &str = "trade.purchase_adjustment_own_price";

/// See the module documentation.
pub struct PurchaseAdjustmentOwnPrice;

/// The details of a finding: what the document has above the change it should have.
#[derive(Serialize)]
struct Details {
    amount: Amount,
    vat: Amount,
}

impl Invariant for PurchaseAdjustmentOwnPrice {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> &str {
        "Коригування надходження змінює кожен рядок від його власної ціни"
    }

    fn norm(&self) -> &str {
        "НП(С)БО 9 п. 9; ПКУ п. 192.1 (податковий кредит змінюється на зміну суми компенсації)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified("НП(С)БО 9", "п. 9", 2026, 11, 22))
            .also(Basis::verified("ПКУ", "п. 192.1", 2026, 12, 26))
            .area("trade")
            .level(Level::L2)
            .gate(Gate::Commit)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(Cost::PerRecorder)
            .legal_paths(&[PURCHASE_ADJUSTMENT])
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        if doc.doc_type != PURCHASE_ADJUSTMENT {
            return Ok(());
        }
        let Some(adjustment) = ctx.read.document_opt(&doc.id)? else {
            return Ok(());
        };
        let Some(change) = own_price_change(&ctx.read, &adjustment)? else {
            return Ok(());
        };
        if change.stored == change.own {
            return Ok(());
        }

        let (stored, own) = (change.stored, change.own);
        let extra = Details {
            amount: stored.0 - own.0,
            vat: stored.1 - own.1,
        };
        let magnitude = extra.amount.abs() + extra.vat.abs();
        let sums = |(net, vat): (Amount, Amount)| {
            format!(
                "{} і ПДВ {}",
                format::amount(net.abs()),
                format::amount(vat.abs())
            )
        };
        out.push(
            Finding::new(format!(
                "Зміну ціни пораховано від ціни іншого рядка надходження: враховано {}, має бути {}",
                sums(stored),
                sums(own),
            ))
            .key(Value::from("price"))
            .magnitude(magnitude.decimal())
            .cause("Той самий товар прийшов кількома рядками за різними цінами, а попередня версія програми брала ціну «до» з першого з них")
            .fix("Відкрийте документ і запишіть його знову: ціни «до» й суми перерахуються. Якщо один рядок охоплює кілька рядків надходження, ціна «до» тепер середня: спершу звірте «Ціну після» з документом постачальника (10 шт. по 100,00 і 10 шт. по 80,00 зі знижкою 10 % — це 81,00). Якщо місяць закрито або подано звітність, виправте різницю «Ручною операцією» поточного місяця за тим самим постачальником і договором: товар, собівартість проданого і ПДВ на 644 — у кореспонденції з 631")
            .details(serde_json::to_value(&extra)?),
        );
        Ok(())
    }
}
