//! `inventory.lowValue.fill {doc}` is a command of the forms «Переміщення МШП в експлуатації» and
//! «Списання МШП з експлуатації». It adds every item the responsible person has in use in the place
//! on the date of the document and returns the document recalculated (not saved).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::DocInput;
use module_sdk_ledger::usecase::{Access, Rule, Target};

use super::FilledDocument;
use crate::documents::low_value::{FILL_IN_USE, fill_in_use};
use crate::documents::{
    LowValueDisposal, LowValueTransfer, low_value_disposal, low_value_transfer,
};

pub struct LowValueFill;

impl Query for LowValueFill {
    const NAME: &'static str = FILL_IN_USE;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document. A document the body newly refers to needs its own `READ` (checked at the object
    /// stage).
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Предмети, які відповідальна особа має в експлуатації на дату документа, без запису";
    /// A form command builds the document and stores nothing, so it is a read of one register key.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.run_read(|mut doc| {
            let holder = match doc.doc_type.as_str() {
                LowValueTransfer::CODE => low_value_transfer::holder(&doc)?,
                LowValueDisposal::CODE => low_value_disposal::holder(&doc)?,
                _ => {
                    return Err(Error::field(
                        "doc.type",
                        "Заповнити предметами особи можна лише переміщення чи списання МШП в експлуатації",
                    ));
                }
            };
            fill_in_use(ctx, &mut doc, holder)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
