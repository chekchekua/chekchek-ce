//! «Акт комплектації», the default print form of «Комплектація»: the components at cost, the
//! services of the contractor, the kits and their initial cost (НП(С)БО 9 п. 9; the mandatory
//! details of a primary document, ст. 9 ч. 2 Закону № 996-XIV).

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::data::{self, Col, Frame, Table};
use module_sdk_ledger::print::{format, signers, words};
use module_sdk_ledger::typed::{FieldSet, Kind};

use super::super::services;
use crate::documents::kit_assembly::{KitAssembly, KitAssemblyHeader, KitAssemblyTables};
use crate::print::act::ActData;
use crate::print::common::{approval, cell, document, item_text, unit_price, warehouse_text};

/// Code of the form.
pub const KIT_ASSEMBLY_ACT: &str = "inventory.kit_assembly_act";

const TITLE: &str = "Акт комплектації";

/// «Акт комплектації».
pub struct KitAssemblyAct;

impl PrintForm for KitAssemblyAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(KIT_ASSEMBLY_ACT, TITLE)
            .document(KitAssembly::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = KitAssemblyHeader::read_draft(&doc.header).strict()?;
        let warehouse = warehouse_text(ctx, h.warehouse, doc.date)?;
        let alone = signers::alone(&org, &[warehouse.responsible.as_ref()], "Склав");
        let kit = item_text(ctx, h.kit)?;

        let mut lines = Table::new(vec![
            Col::center("№"),
            Col::text("Комплектуючі та послуги", 2),
            Col::center("Номенкл. номер"),
            Col::center("Од. вим."),
            Col::number("Кількість"),
            Col::number("Сума, грн"),
        ]);
        let mut total = Amount::ZERO;
        let mut count = 0;
        let components = doc.table_draft(KitAssemblyTables::F.components).strict()?;
        for row in &components {
            let item = item_text(ctx, row.item)?;
            total += row.amount.into_iter().sum::<Amount>();
            count += 1;
            lines.row(vec![
                count.to_string(),
                item.name,
                item.code,
                item.unit,
                cell(row.qty, format::qty),
                cell(row.amount, format::amount),
            ]);
        }

        let costs = services::services(ctx, doc)?;
        let rows = doc.table_draft(KitAssemblyTables::F.services).strict()?;
        for (row, amount) in rows.iter().zip(costs.costs()) {
            let item = item_text(ctx, row.item)?;
            total += amount.into_iter().sum::<Amount>();
            count += 1;
            lines.row(vec![
                count.to_string(),
                item.name,
                item.code,
                item.unit,
                String::new(),
                cell(amount, format::amount),
            ]);
        }
        lines.fit_width(data::PORTRAIT_WIDTH_MM);
        let contractor = match h.counterparty {
            Some(cp) => ctx.repr(&cp.id().to_string())?,
            None => String::new(),
        };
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
                ("Підрядник", contractor),
            ],
            opening: "Зі складу взято комплектуючі; зібрані набори оприбутковано за їх первісною вартістю — собівартістю комплектуючих і прямими витратами на комплектацію."
                .to_string(),
            lines,
            count,
            totals: vec![
                ("Первісна вартість наборів", format::amount(total)),
                (
                    "Вартість одного набору",
                    cell(h.qty.filter(|q| q.is_positive()), |kits| {
                        format::price(unit_price(total, kits))
                    }),
                ),
            ],
            words: words::words_uah(total),
            accounts: Some(Correspondence::document(ctx, doc)?),
            comment: &doc.comment,
            signatures: match &alone {
                Some(own) => vec![own.to_json()],
                None => vec![
                    data::head_signature("Комплектацію дозволив", &org),
                    data::signatory_signature(
                        "Комплектуючі видав, набори прийняв",
                        warehouse.responsible.as_ref(),
                    ),
                    data::signature("Набори зібрав", "", &SignatoryName::BLANK),
                ],
            },
        }
        .source(data::document_file_name(TITLE, doc))
    }
}
