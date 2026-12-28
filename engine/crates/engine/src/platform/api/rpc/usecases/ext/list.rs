//! `ext.list {service?, targetKind?, target?}` — the fields and buttons the external services
//! declared. The form of a document and the card of a catalog show them by this answer.

use schemars::JsonSchema;
use serde::Serialize;

use crate::error::Result;
use crate::platform::ext::defs::{Definition, TargetKind};
use crate::usecase::Query;

crate::input! {
    #[derive(Debug)]
    pub struct ExtListInput {
        service: ["trim", "string"],
        targetKind: {"one_of": TargetKind},
        target: ["trim", "string"],
    }
}

/// The declarations by service and target.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtDefinitions")]
pub struct ExtListOutput {
    pub items: Vec<Definition>,
}

pub struct ExtList;

impl Query for ExtList {
    const NAME: &'static str = "ext.list";
    /// The forms of everyone show the fields; a declaration holds no data of the books.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::Public;
    const DESCRIPTION: &'static str = "Поля й дії зовнішніх сервісів";
    const DETAILS: &'static str = "`active: false` — сервіс вимкнено: його поля форма показує лише для читання, а кнопок не пропонує.";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const SINCE: &'static str = crate::usecase::API_NEXT;
    type Speed = crate::usecase::Fast;
    type Input = ExtListInput;
    type Output = ExtListOutput;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: ExtListInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<ExtListOutput> {
        let kind = input.target_kind.map(|k| k.get());
        let mut items = ctx.ext_definitions(input.service.as_deref())?;
        items.retain(|d| {
            kind.is_none_or(|k| k == d.target_kind)
                && input.target.as_deref().is_none_or(|t| t == d.target)
        });
        Ok(ExtListOutput { items })
    }
}
