//! `doc.requisites.refresh {id}` — «Оновити реквізити з карток»: the document prints with the
//! requisites of the cards now. The document, its version and its entries do not change, so the
//! command works in a closed month and does not mark the month for a new closing
//! ([`crate::document::requisites`]).

use crate::platform::api::openrpc;
use serde_json::Value;

use super::DocIdInput;
use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::usecase::{Command, Consent, DocReceipt};

pub struct DocRequisitesRefresh;

impl Command for DocRequisitesRefresh {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const DRY_RUN: crate::usecase::DryRun = crate::usecase::DryRun::Never;
    const NAME: &'static str = "doc.requisites.refresh";
    /// `EDIT` of the document's type.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::document(
        crate::platform::access::DocAction::Edit,
        crate::usecase::Target::Id("id"),
    );
    const DESCRIPTION: &'static str = "Узяти реквізити сторін з карток";
    const DETAILS: &'static str = "Після цього документ друкується з назвами, кодами, адресами й підписантами з карток на зараз. Сам документ і його проводки не змінюються; попередні реквізити лишаються в історії.";
    const LABELS: &'static [(&'static str, &'static str)] = &[("id", "Документ")];
    const AUDIT_KIND: Option<crate::audit::AuditKind> = Some(crate::audit::AuditKind::Document);
    const CONSENT: Consent = Consent::Ask(
        "Друкувати документ з реквізитами з карток на зараз (попередні лишаться в історії)",
    );
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::Business,
    ];
    type Input = DocIdInput;
    type Output = DocReceipt;

    /// The `Document` envelope of the OpenRPC document.
    fn result_schema() -> Option<Value> {
        openrpc::result_component("Document")
    }

    fn respond(&self, done: &DocReceipt, ctx: &dyn crate::InteractiveReads) -> Result<Value> {
        done.respond(ctx)
    }

    fn execute(&self, input: DocIdInput, ctx: &mut WriteCtx<'_>) -> Result<DocReceipt> {
        let doc = ctx.refresh_requisites(&input.id)?;
        Ok(DocReceipt::of(&doc, Vec::new()))
    }
}
