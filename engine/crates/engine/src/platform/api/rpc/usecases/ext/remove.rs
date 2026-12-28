//! `ext.remove {service?, targetKind, target}` — removes the fields and buttons a service declared
//! for a document type or a catalog. The values stay in the documents and cards that hold them.

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::platform::ext::defs::TargetKind;
use crate::usecase::Command;

crate::input! {
    #[derive(Debug)]
    pub struct ExtRemoveInput {
        service: ["trim", "string"],
        targetKind: ["required", {"one_of": TargetKind}],
        target: ["trim", "required", "string"],
    }
}

pub struct ExtRemove;

impl Command for ExtRemove {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "ext.remove";
    const DESCRIPTION: &'static str = "Вилучити поля й дії сервісу";
    const DETAILS: &'static str = "З документа чи довідника. Збережені значення лишаються в документах і картках: програма їх більше не показує у формі, а нових не приймає.";
    /// A service declares its own fields whatever its role is.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::self_or(
        &crate::platform::access::ADMIN_USERS,
        crate::usecase::Subject::Service("service"),
    );
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const SINCE: &'static str = crate::usecase::API_NEXT;
    const API_ONLY: Option<&'static str> =
        Some("Поля й дії вилучає сам сервіс своїм токеном, екрана для цього немає");
    type Input = ExtRemoveInput;
    type Output = ();

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<()>()
    }

    fn execute(&self, input: ExtRemoveInput, ctx: &mut WriteCtx<'_>) -> Result<()> {
        let service = super::service_or_caller(input.service.as_deref(), ctx.actor())?;
        ctx.remove_ext(&service, input.target_kind.get(), &input.target)
    }
}
