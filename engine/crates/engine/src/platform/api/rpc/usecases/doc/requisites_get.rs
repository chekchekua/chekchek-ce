//! `doc.requisites.get {id}` — the requisites of the parties a document prints with, against their
//! cards ([`crate::document::requisites`]).

use serde_json::Value;

use super::DocIdInput;
use crate::document::requisites::DocumentRequisites;
use crate::error::Result;
use crate::usecase::Query;

pub struct DocRequisitesGet;

impl Query for DocRequisitesGet {
    const NAME: &'static str = "doc.requisites.get";
    /// `READ` of the document's type.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::document(
        crate::platform::access::DocAction::Read,
        crate::usecase::Target::Id("id"),
    );
    const DESCRIPTION: &'static str = "Реквізити сторін документа проти карток";
    const DETAILS: &'static str = "Документ друкується з реквізитами організації та контрагентів на день, коли його провели вперше. Відповідь називає, чим картки відрізняються тепер, які порожні тоді реквізити друк бере з картки і коли реквізити оновлювали.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    type Speed = crate::usecase::Fast;
    type Input = DocIdInput;
    type Output = DocumentRequisites;

    fn result_schema() -> Option<Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DocIdInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<DocumentRequisites> {
        let doc = ctx.document(&input.id)?;
        ctx.document_requisites(&doc)
    }
}
