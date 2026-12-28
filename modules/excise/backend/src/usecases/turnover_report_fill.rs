//! `excise.turnoverReport.fill {doc}` — a command of the report № 1-ОП: fills its tables from the
//! documents of the month and returns the document recalculated (not saved).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::{Access, DocInput, ErrorCode, Rule, Target};
use schemars::JsonSchema;
use serde::Serialize;

use crate::documents::turnover_report::model::ReportHeader;
use crate::documents::turnover_report::{FILL_COMMAND, TurnoverReport};
use crate::queries::filed::month_of;
use crate::queries::turnover::fill;

/// The report recalculated and not saved, as `doc.get` returns it: the metadata of the type
/// describe its body.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct FilledDocument(pub Value);

pub struct TurnoverReportFill;

impl Query for TurnoverReportFill {
    const NAME: &'static str = FILL_COMMAND;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Залишки й обіг звіту № 1-ОП з документів за місяць, без запису";
    /// A report already filed (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::Business];
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.fill_read(ctx, FILL_COMMAND, |mut doc| {
            if doc.doc_type != TurnoverReport::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити за даними обліку тут можна лише звіт № 1-ОП",
                ));
            }
            if month_of(&doc)?.is_none() {
                return Err(Error::field(
                    ReportHeader::F.month.name(),
                    "Вкажіть звітний місяць",
                ));
            }
            fill(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
