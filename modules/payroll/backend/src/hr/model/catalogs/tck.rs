//! Catalog `hr.tck` «ТЦК та СП»: the territorial centres of recruitment and social support and the
//! other bodies of the military registration (Порядок № 1487) the employer notifies.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, FieldEnum};

pub const TCK: &str = "hr.tck";
module_sdk_ledger::catalog_kind!(
    /// «ТЦК та СП».
    pub Tck = TCK
);
module_sdk_ledger::typed_catalog!(Tck => TckData);

/// The kind of a body of the military registration (`tck.kind`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TckKind {
    #[value(
        code = "TCK",
        label = "Територіальний центр комплектування та соціальної підтримки"
    )]
    Tck,
    #[value(
        code = "SBU",
        label = "Центральне управління або регіональний орган СБУ"
    )]
    Sbu,
    #[value(code = "INTELLIGENCE", label = "Підрозділ розвідувального органу")]
    Intelligence,
}

/// The kinds of the bodies: the values of [`TckKind`].
pub const TCK_KINDS: &[(&str, &str)] = TckKind::OPTIONS;

/// The card of a body (`tck.data`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct TckData {
    #[field(label = "Вид органу", default_value(json!(TckKind::Tck.code())), summary)]
    pub kind: Option<TckKind>,
    #[field(label = "Адреса", ctor = text)]
    pub address: Option<String>,
    #[field(label = "Область, громада")]
    pub region: Option<String>,
}

/// Registers the catalog.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.catalog(
        CatalogTypeMeta::of(TCK, "ТЦК та СП", "ТЦК та СП")
            .search_by(&["code", "name", TckData::F.region.name()])
            .data_of::<TckData>(),
    )
    .place("hr", 60);
}
