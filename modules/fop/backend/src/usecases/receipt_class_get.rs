//! `fop.receiptClass.get {id}` — how a money document is classified for the income book of a payer
//! of the single tax or of a ФОП on the general system: by the accountant or by the nature of its
//! money (`fop.receipt.classify` changes it).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::usecase::Target;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::classify::Class;
use crate::model::overrides::{self, OverrideKind};
use crate::model::status::{Timeline, org_kind};
use crate::queries::income;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ReceiptClassInput {
        id: ["required", "uuid"],
    }
}

/// The classification of a money document.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "FopReceiptClass")]
pub struct ReceiptClassOutput {
    /// Whether the income book depends on it: the document moves money on a day of the tax status.
    pub applies: bool,
    /// The classification set by the accountant, `AUTO` without one.
    pub kind: String,
    /// The accountant set it: `kind` is not the one by the operation.
    pub manual: bool,
    /// The classifications to choose from (`fop.receipt.classify {kind}`).
    pub kinds: Vec<ReceiptKind>,
    /// What the document is for the income book now.
    pub label: String,
    /// The nature of the money is unknown: the month does not close until it is classified.
    pub needs_decision: bool,
}

/// A classification the accountant may set.
#[derive(Debug, Serialize, JsonSchema)]
#[schemars(rename = "FopReceiptKind")]
pub struct ReceiptKind {
    /// The code (`fop.receipt.classify {kind}`).
    pub value: &'static str,
    pub label: &'static str,
    /// What it means.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<&'static str>,
}

pub struct ReceiptClassGet;

impl Query for ReceiptClassGet {
    const NAME: &'static str = "fop.receiptClass.get";
    const ACCESS: Access = Access::document(DocAction::Read, Target::Id("id"));
    const DESCRIPTION: &'static str = "Чим грошовий документ є для книги обліку доходів";
    const LABELS: &'static [(&'static str, &'static str)] = &[("id", "Документ")];
    /// No such document (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = ReceiptClassInput;
    type Output = ReceiptClassOutput;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: ReceiptClassInput, ctx: &ReadCtx<'_>) -> Result<ReceiptClassOutput> {
        let doc = ctx.document(&input.id)?;
        let kind = org_kind(ctx, &doc.org)?;
        let mut labels: Vec<String> = Vec::new();
        let mut needs_decision = false;
        for (fact, _) in income::money_of(ctx, &doc.org, kind, AnyDocRef(doc.id))? {
            let class = income::class_of(ctx, &doc.org, kind, &fact)?;
            needs_decision |= class == Class::NeedsDecision;
            let label = class.label();
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        // The closing asks to classify the money of any status (`fop.income_check`).
        let has_book = Timeline::load(ctx, &doc.org)?.on(doc.date).is_some();
        let set = overrides::get(ctx, &doc.id)?;
        Ok(ReceiptClassOutput {
            applies: has_book && !labels.is_empty(),
            manual: set.is_some(),
            kind: set.map_or_else(|| OverrideKind::Auto.code().to_string(), |o| o.kind),
            kinds: OverrideKind::ALL
                .iter()
                .map(|k| ReceiptKind {
                    value: k.code(),
                    label: k.label(),
                    hint: k.hint(),
                })
                .collect(),
            label: labels.join("; "),
            needs_decision,
        })
    }
}
