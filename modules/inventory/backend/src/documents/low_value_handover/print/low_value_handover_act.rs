//! «Акт передачі МШП в експлуатацію», the default print form of «Передача МШП в експлуатацію»
//! ([`crate::print::low_value`]).

use module_sdk_ledger::people;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::data::{self, Col, Frame, PersonLine, Table};
use module_sdk_ledger::print::{format, signers, words};
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::low_value_handover::{
    HandoverSource, LowValueHandover, LowValueHandoverHeader, LowValueHandoverTables,
};
use crate::print::act::ActData;
use crate::print::common::{approval, cell, document, item_text, warehouse_text};
use crate::print::low_value::{item_columns, place_text};

/// Code of the form.
pub const LOW_VALUE_HANDOVER_ACT: &str = "inventory.low_value_handover_act";

const TITLE: &str = "Акт передачі МШП в експлуатацію";

/// «Акт передачі МШП в експлуатацію».
pub struct LowValueHandoverAct;

impl PrintForm for LowValueHandoverAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(LOW_VALUE_HANDOVER_ACT, TITLE)
            .document(LowValueHandover::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = LowValueHandoverHeader::read_draft(&doc.header).strict()?;
        let in_use_before = h.source == Some(HandoverSource::InUseBefore);
        let warehouse = warehouse_text(ctx, h.warehouse, doc.date)?;
        let responsible = people::signatory_of(ctx, h.responsible, doc.date)?;

        let mut columns = item_columns();
        if !in_use_before {
            columns.push(Col::number("Сума, грн"));
        }
        let mut lines = Table::new(columns);
        let rows = doc.table_draft(LowValueHandoverTables::F.items).strict()?;
        let mut total = Amount::ZERO;
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.item)?;
            total += row.amount.into_iter().sum::<Amount>();
            let mut cells = vec![
                (i + 1).to_string(),
                item.name,
                item.code,
                item.unit,
                cell(row.qty, format::qty),
            ];
            if !in_use_before {
                cells.push(cell(row.amount, format::amount));
            }
            lines.row(cells);
        }
        lines.fit_width(data::PORTRAIT_WIDTH_MM);

        let opening = if in_use_before {
            "Предмети, вартість яких списано раніше, обліковуються в експлуатації за відповідальною особою в кількісному вираженні."
        } else {
            "Предмети передано зі складу в експлуатацію; їх вартість списано на витрати, далі вони обліковуються за відповідальною особою в кількісному вираженні."
        };
        // An entrepreneur without a storekeeper hands the items over himself: one signature.
        let alone = signers::alone(&org, &[warehouse.responsible.as_ref()], "Передав");
        let mut signatures = match &alone {
            Some(own) => vec![own.to_json()],
            None => vec![data::head_signature("Передачу дозволив", &org)],
        };
        if !in_use_before && alone.is_none() {
            signatures.push(data::signatory_signature(
                "Відпустив зі складу",
                warehouse.responsible.as_ref(),
            ));
        }
        signatures.push(data::signatory_signature(
            "Прийняв в експлуатацію",
            responsible.as_ref(),
        ));
        ActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: alone.is_none().then(|| approval(&org)),
            info: vec![
                ("Склад", warehouse.with_address()),
                (
                    "Відповідальна особа",
                    PersonLine::of(responsible.as_ref()).to_string(),
                ),
                ("Місце експлуатації", place_text(ctx, h.division)?),
            ],
            opening: opening.to_string(),
            lines,
            count: rows.len(),
            totals: vec![("Усього", format::amount(total))],
            words: match in_use_before {
                true => String::new(),
                false => words::words_uah(total),
            },
            accounts: match in_use_before {
                true => None,
                false => Some(Correspondence::document(ctx, doc)?),
            },
            comment: &doc.comment,
            signatures,
        }
        .source(data::document_file_name(TITLE, doc))
    }
}
