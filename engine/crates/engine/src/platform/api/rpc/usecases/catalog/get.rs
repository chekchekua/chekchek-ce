//! `catalog.get {id, type?}` — one item.

use serde_json::Value;

use crate::error::Result;
use crate::usecase::Query;

crate::input! {
    #[derive(Debug)]
    pub struct CatalogGetInput {
        "type": "string",
        id: ["required", "uuid"],
    }
}

pub struct CatalogGet;

impl Query for CatalogGet {
    const NAME: &'static str = "catalog.get";
    /// `READ` of the stored item's type (the identifier takes precedence over `type`).
    const ACCESS: crate::usecase::Access = crate::usecase::Access::catalog(
        crate::platform::access::CatAction::Read,
        crate::usecase::Target::Id("id"),
    );
    const DESCRIPTION: &'static str = "Елемент довідника";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[crate::usecase::ErrorCode::NotFound];
    type Speed = crate::usecase::Fast;
    type Input = CatalogGetInput;
    type Output = Value;

    /// The `CatalogItem` envelope of the OpenRPC document.
    fn result_schema() -> Option<serde_json::Value> {
        crate::platform::api::openrpc::result_component("CatalogItem")
    }

    fn execute(&self, input: CatalogGetInput, ctx: &dyn crate::InteractiveReads) -> Result<Value> {
        // The identifier alone names the card; a type, if given, must be the type of the card.
        let Some(catalog_type) = &input.r#type else {
            let item = ctx.catalog_item(&input.id)?;
            return crate::actions::catalog_item_response(ctx, &item);
        };

        // If the build lacks the module over the books that owns this type, the card is read as
        // stored.
        if !crate::platform::api::interactive::absent_module_type(ctx, catalog_type)? {
            crate::usecase::codes::check(
                ctx.app(),
                crate::usecase::codes::CodeKind::CatalogType,
                "type",
                catalog_type,
            )?;
        }

        let item = ctx.catalog_item_of(catalog_type, &input.id)?;
        crate::actions::catalog_item_response(ctx, &item)
    }
}
