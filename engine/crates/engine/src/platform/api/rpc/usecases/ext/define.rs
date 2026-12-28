//! `ext.define {service?, targetKind, target, definition}` — a service declares its fields and
//! buttons for a document type or a catalog. The declaration replaces the previous one of the same
//! target; the same declaration again writes nothing, so a service may send it on every start.

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::platform::ext::defs::{Declaration, TargetKind};
use crate::usecase::{Code, Command};

crate::input! {
    #[derive(Debug)]
    pub struct ExtDefineInput {
        service: ["trim", "string"],
        targetKind: ["required", {"one_of": TargetKind}],
        target: ["trim", "required", "string"],
        definition: ["required", "object"],
    }
    objects { definition: Declaration }
}

crate::receipt! {
    /// What `ext.define` wrote: whose declaration it is and its version.
    pub struct Defined {
        pub service: Code,
        pub version: i64,
    }
}

// The answer. No doc comments: they go into `rpc.discover`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtDefined")]
pub struct DefinedOutput {
    pub service: String,
    pub version: i64,
}

pub struct ExtDefine;

impl Command for ExtDefine {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "ext.define";
    const DESCRIPTION: &'static str = "Оголосити поля й дії сервісу";
    const DETAILS: &'static str = "Для документа чи довідника. Оголошення замінює попереднє цілком; те саме оголошення нічого не змінює. Значення поля зберігається під ключем `ext.<сервіс>.<поле>` у шапці, рядку чи картці; проведення й друк його не читають. Сервіс оголошує лише власні поля; `service` може не вказувати.";
    /// A service declares its own fields whatever its role is.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::self_or(
        &crate::platform::access::ADMIN_USERS,
        crate::usecase::Subject::Service("service"),
    );
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const SINCE: &'static str = crate::usecase::API_NEXT;
    const API_ONLY: Option<&'static str> =
        Some("Поля й дії оголошує сам сервіс своїм токеном, екрана для цього немає");
    type Input = ExtDefineInput;
    type Output = Defined;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<DefinedOutput>()
    }

    fn execute(&self, input: ExtDefineInput, ctx: &mut WriteCtx<'_>) -> Result<Defined> {
        let declaration: Declaration =
            crate::usecase::read_object(&Value::Object(input.definition), "definition")?;
        let service = super::service_or_caller(input.service.as_deref(), ctx.actor())?;
        let version = ctx.define_ext(
            &service,
            input.target_kind.get(),
            &input.target,
            &declaration,
        )?;
        Ok(Defined {
            service: Code::new(service.as_str())?,
            version,
        })
    }
}
