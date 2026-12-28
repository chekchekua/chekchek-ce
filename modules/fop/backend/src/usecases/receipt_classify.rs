//! `fop.receipt.classify {id, kind, comment?}`: manual classification, for the income book, of a
//! money document (any document that moves money). `AUTO` returns to the classification by the
//! nature of the money. A closed period cannot be changed (1002).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::cash::nature;
use module_sdk_ledger::meta::RelatedKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::Target;
use module_sdk_ledger::usecase::{DryRun, ErrorCode};
use schemars::JsonSchema;
use serde::Serialize;

use crate::model::overrides::{self, OverrideKind};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ClassifyReceiptInput {
        id: ["required", "uuid"],
        kind: ["required", {"one_of": OverrideKind}],
        comment: ["trim", "string"],
    }
}

/// The classification set for the income book.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "FopReceiptClassification")]
pub struct ClassifyReceiptOutput {
    /// The money document.
    pub doc_id: Id,
    /// `AUTO` (by the operation), `SALE`, `OTHER`, `VIOLATION`, `PASSIVE`, `NONE`, `REFUND`.
    pub kind: String,
}

pub struct ReceiptClassify;

impl Command for ReceiptClassify {
    const NAME: &'static str = "fop.receipt.classify";
    /// Sets the income kind of a receipt (a «Банк і каса» document) for the income book: needs
    /// `EDIT` on that document.
    const ACCESS: Access = Access::document(DocAction::Edit, Target::Id("id"));
    const DESCRIPTION: &'static str = "Класифікація надходження для книги обліку доходів";
    /// The command writes documents, so it belongs to the «Документи» group of the journal of
    /// changes.
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Document);
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("id", "Документ надходження"),
        ("kind", "Класифікація"),
        ("comment", "Коментар"),
    ];
    /// No such document (1004); its date is in a closed period (1002).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::PeriodLocked];
    /// It recalculates the income register of the book from the document date.
    const EFFECT: WriteEffect = WriteEffect::Ledger;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = ClassifyReceiptInput;
    /// The receipt: the money document classified.
    type Output = Id;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<ClassifyReceiptOutput>()
    }

    fn execute(&self, input: ClassifyReceiptInput, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let doc = ctx.read().document(&input.id)?;
        // Any document that moves money (the recorders of `money_nature`: a money document, a
        // manual operation, a Z-report …; an unclassified receipt is decided here).
        let moves_money = ctx.app().document_meta(&doc.doc_type).is_some_and(|m| {
            m.related.iter().any(|r| {
                r.kind == RelatedKind::Register && r.code.as_deref() == Some(nature::REGISTER)
            })
        });
        if !moves_money {
            return Err(Error::field(
                "id",
                "Класифікацію для книги доходів змінюють лише в документах, що рухають грошові кошти",
            ));
        }
        overrides::set(
            ctx,
            &input.id,
            input.kind.get(),
            input.comment.as_deref().filter(|c| !c.is_empty()),
        )?;
        Ok(*input.id)
    }

    /// The document and its classification as the database holds it (`AUTO` if there is no manual
    /// one).
    fn respond(&self, done: &Id, ctx: &dyn InteractiveReads) -> Result<Value> {
        let kind = overrides::get(ctx, done)?
            .map_or_else(|| OverrideKind::Auto.code().to_string(), |o| o.kind);
        Ok(serde_json::to_value(ClassifyReceiptOutput {
            doc_id: *done,
            kind,
        })?)
    }
}
