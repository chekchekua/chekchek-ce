//! «Акт розукомплектування», the default print form of «Розукомплектування»: the parts with the
//! base of the division and their cost from the entries, and the cost that no part took (the
//! mandatory details of a primary document, ст. 9 ч. 2 Закону № 996-XIV).

use std::collections::HashMap;

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::data::{self, Col, Frame, Table};
use module_sdk_ledger::print::{format, signers, words};
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::kit_disassembly::{
    KitDisassembly, KitDisassemblyHeader, KitDisassemblyTables,
};
use crate::print::act::ActData;
use crate::print::common::{approval, cell, document, item_text, warehouse_text};

/// Code of the form.
pub const KIT_DISASSEMBLY_ACT: &str = "inventory.kit_disassembly_act";

const TITLE: &str = "Акт розукомплектування";

/// «Акт розукомплектування».
pub struct KitDisassemblyAct;

impl PrintForm for KitDisassemblyAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(KIT_DISASSEMBLY_ACT, TITLE)
            .document(KitDisassembly::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = KitDisassemblyHeader::read_draft(&doc.header).strict()?;
        let warehouse = warehouse_text(ctx, h.warehouse, doc.date)?;
        let alone = signers::alone(&org, &[warehouse.responsible.as_ref()], "Склав");
        let kit = item_text(ctx, h.kit)?;
        let cost = posted_costs(ctx, doc)?;
        let mut lines = Table::new(vec![
            Col::center("№"),
            Col::text("Частини набору", 2),
            Col::center("Номенкл. номер"),
            Col::center("Од. вим."),
            Col::number("Кількість"),
            Col::number("Ціна для розподілу"),
            Col::number("Собівартість, грн"),
        ]);

        let rows = doc.table_draft(KitDisassemblyTables::F.parts).strict()?;
        let mut parts = Amount::ZERO;
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.item)?;
            // A draft has no entries: the cost is known after the posting.
            let amount = row.item.and_then(|id| cost.parts.get(&id.id()).copied());
            parts += amount.into_iter().sum::<Amount>();
            lines.row(vec![
                (i + 1).to_string(),
                item.name,
                item.code,
                item.unit,
                cell(row.qty, format::qty),
                cell(row.base_price, format::price),
                cell(amount, format::amount),
            ]);
        }
        lines.fit_width(data::PORTRAIT_WIDTH_MM);
        ActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: alone.is_none().then(|| approval(&org)),
            info: vec![
                ("Склад", warehouse.with_address()),
                ("Набір", kit.name),
                (
                    "Кількість наборів",
                    format!("{} {}", cell(h.qty, format::qty), kit.unit),
                ),
                (
                    "База розподілу вартості",
                    cell(h.basis, |b| b.label().to_string()),
                ),
            ],
            opening: "Набори розібрано; частини оприбутковано на склад, вартість наборів розподілено між ними."
                .to_string(),
            lines,
            count: rows.len(),
            totals: vec![
                ("Вартість наборів", format::amount(cost.kits)),
                ("Вартість частин", format::amount(parts)),
                (
                    "Витрати, що не повертаються",
                    format::amount(cost.kits - parts),
                ),
            ],
            words: words::words_uah(cost.kits),
            accounts: Some(Correspondence::document(ctx, doc)?),
            comment: &doc.comment,
            signatures: match &alone {
                Some(own) => vec![own.to_json()],
                None => vec![
                    data::head_signature("Розукомплектування дозволив", &org),
                    data::signatory_signature(
                        "Набори видав, частини прийняв",
                        warehouse.responsible.as_ref(),
                    ),
                    data::signature("Набори розібрав", "", &SignatoryName::BLANK),
                ],
            },
        }
        .source(data::document_file_name(TITLE, doc))
    }
}

/// The cost of the kits issued and of each part received, from the movements of the stock.
#[derive(Default)]
struct PostedCosts {
    kits: Amount,
    parts: HashMap<Id, Amount>,
}

fn posted_costs(ctx: &PrintCtx<'_>, doc: &Document) -> Result<PostedCosts> {
    let f = StockRecord::F;
    let mut out = PostedCosts::default();
    for m in ctx.recorder_movements(&doc.id)? {
        if m.register != StockRecord::CODE {
            continue;
        }
        let amount = m.row.amount(f.amount.name())?;
        if m.sign < 0 {
            out.kits += amount;
        } else if let Some(item) = m.row.ref_id(f.item)? {
            *out.parts.entry(item).or_insert(Amount::ZERO) += amount;
        }
    }
    Ok(out)
}
