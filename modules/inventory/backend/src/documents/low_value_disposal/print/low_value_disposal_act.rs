//! «Акт списання МШП з експлуатації», the default print form of «Списання МШП з експлуатації»
//! ([`crate::print::low_value`]). For a shortage it is the act of Положення № 879 розд. III п. 4.1
//! абз. 2.

use module_sdk_ledger::people;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::commission;
use module_sdk_ledger::print::data::{self, Frame, PersonLine};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::signers::ActSigners;
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::low_value_disposal::{
    LowValueDisposal, LowValueDisposalHeader, LowValueDisposalReason, LowValueDisposalTables,
};
use crate::print::act::ActData;
use crate::print::common::{act_approval, cell, document};
use crate::print::low_value::{in_use_table, place_text};

/// Code of the form.
pub const LOW_VALUE_DISPOSAL_ACT: &str = "inventory.low_value_disposal_act";

const TITLE: &str = "Акт списання МШП з експлуатації";

/// «Акт списання МШП з експлуатації».
pub struct LowValueDisposalAct;

/// What the commission states, by the reason.
fn finding(reason: Option<LowValueDisposalReason>) -> &'static str {
    match reason {
        Some(LowValueDisposalReason::Shortage) => {
            "звіряння фактичної наявності предметів в експлуатації з відомістю оперативного обліку виявило нестачу наведених нижче предметів"
        }
        Some(LowValueDisposalReason::Return) => {
            "наведені нижче предмети, придатні для подальшого використання, повернено з експлуатації на склад"
        }
        Some(
            LowValueDisposalReason::WornOut
            | LowValueDisposalReason::Breakage
            | LowValueDisposalReason::Other,
        )
        | None => {
            "наведені нижче предмети не придатні для подальшого використання і підлягають списанню з оперативного обліку"
        }
    }
}

impl PrintForm for LowValueDisposalAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(LOW_VALUE_DISPOSAL_ACT, TITLE)
            .document(LowValueDisposal::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = LowValueDisposalHeader::read_draft(&doc.header).strict()?;
        let responsible = people::signatory_of(ctx, h.responsible, doc.date)?;
        let rows = doc.table_draft(LowValueDisposalTables::F.items).strict()?;

        let mut lines = in_use_table(ctx, &rows)?;
        lines.fit_width(data::PORTRAIT_WIDTH_MM);
        let members = commission::members_of(
            ctx,
            &doc.table(LowValueDisposalTables::F.commission)?,
            doc.date,
        )?;
        let signers = ActSigners::of(&org, members, responsible);
        ActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approval: act_approval(&org, &signers),
            info: vec![
                (
                    "Відповідальна особа",
                    PersonLine::of(signers.responsible()).to_string(),
                ),
                ("Місце експлуатації", place_text(ctx, h.division)?),
                ("Причина", cell(h.reason, |r| r.label().to_string())),
                ("Обставини", cell(h.note, |note| note)),
            ],
            opening: signers.statement(&format!(
                "{}. Вартість предметів списано під час передачі в експлуатацію.",
                finding(h.reason),
            )),
            lines,
            count: rows.len(),
            totals: Vec::new(),
            words: String::new(),
            accounts: None,
            comment: &doc.comment,
            signatures: signers.signatures("Відповідальна особа"),
        }
        .source(data::document_file_name(TITLE, doc))
    }
}
