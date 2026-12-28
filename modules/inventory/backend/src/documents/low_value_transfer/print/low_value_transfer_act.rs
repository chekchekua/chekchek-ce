//! «Акт переміщення МШП в експлуатації», the default print form of «Переміщення МШП в експлуатації»
//! ([`crate::print::low_value`]).

use module_sdk_ledger::people;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{self, Frame, PersonLine};
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::low_value::InUseTables;
use crate::documents::low_value_transfer::{LowValueTransfer, LowValueTransferHeader};
use crate::print::act::ActData;
use crate::print::common::document;
use crate::print::low_value::{in_use_table, place_text};

/// Code of the form.
pub const LOW_VALUE_TRANSFER_ACT: &str = "inventory.low_value_transfer_act";

const TITLE: &str = "Акт переміщення МШП в експлуатації";

/// «Акт переміщення МШП в експлуатації».
pub struct LowValueTransferAct;

impl PrintForm for LowValueTransferAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(LOW_VALUE_TRANSFER_ACT, TITLE)
            .document(LowValueTransfer::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = LowValueTransferHeader::read_draft(&doc.header).strict()?;
        let from = people::signatory_of(ctx, h.responsible_from, doc.date)?;
        let to = people::signatory_of(ctx, h.responsible_to, doc.date)?;
        let rows = doc.table_draft(InUseTables::F.items).strict()?;
        let mut lines = in_use_table(ctx, &rows)?;
        lines.fit_width(data::PORTRAIT_WIDTH_MM);
        ActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: None,
            info: vec![
                ("Здав", PersonLine::of(from.as_ref()).to_string()),
                ("Звідки", place_text(ctx, h.division_from)?),
                ("Прийняв", PersonLine::of(to.as_ref()).to_string()),
                ("Куди", place_text(ctx, h.division_to)?),
            ],
            opening: "Предмети, що перебувають в експлуатації, передано іншій відповідальній особі чи в інше місце. Їх вартість списано під час передачі в експлуатацію."
                .to_string(),
            lines,
            count: rows.len(),
            totals: Vec::new(),
            words: String::new(),
            accounts: None,
            comment: &doc.comment,
            signatures: vec![
                data::signatory_signature("Здав", from.as_ref()),
                data::signatory_signature("Прийняв", to.as_ref()),
            ],
        }
        .source(data::document_file_name(TITLE, doc))
    }
}
