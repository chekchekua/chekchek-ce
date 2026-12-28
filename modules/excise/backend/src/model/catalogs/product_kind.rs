//! Catalog `excise.product_kind` «Вид продукції для звіту № 1-ОП»: «Коди, одиниці виміру та види
//! продукції / товару / сировини» of наказ Мінфіну від 22.12.2025 № 641, розділ I. A row of the
//! report is a kind, not an item and not a code of УКТ ЗЕД. The seeder creates the kinds
//! ([`crate::setup`]); a change of the list is a new card with its own date.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, Kind, Ref};

use crate::domain::volume::VolumeUnit;

module_sdk_ledger::catalog_kind!(
    /// «Вид продукції для звіту № 1-ОП».
    pub ProductKind = "excise.product_kind"
);
module_sdk_ledger::typed_catalog!(ProductKind => ProductKindData);

/// The card of a kind.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct ProductKindData {
    #[field(label = "Одиниця виміру звіту", summary)]
    pub unit: VolumeUnit,
    #[field(
        label = "Коди УКТ ЗЕД",
        hint = "Початок коду товару; кілька кодів — через кому"
    )]
    pub uktzed_codes: String,
    #[field(
        label = "Загальний вид",
        hint = "Рядок, до якого цей вид входить «у тому числі»: його обсяг показують і окремо, і в загальному"
    )]
    pub general_kind: Option<Ref<ProductKind>>,
    #[field(label = "Діє з")]
    pub valid_from: Date,
    #[field(label = "Діє до")]
    pub valid_to: Option<Date>,
}

impl ProductKindData {
    /// Whether the kind is in the list on `date`.
    pub fn is_in_force(&self, date: Date) -> bool {
        self.valid_from <= date && self.valid_to.is_none_or(|to| to >= date)
    }
}

impl CatalogType for ProductKind {
    fn meta(&self) -> CatalogTypeMeta {
        CatalogTypeMeta::of(
            Self::CODE,
            "Вид продукції для звіту № 1-ОП",
            "Види продукції для звіту № 1-ОП",
        )
        .search_by(&["code", "name", ProductKindData::F.uktzed_codes.name()])
        .data_of::<ProductKindData>()
    }
}
