//! The model of the module: the code, the catalog `retail.store`, the typed policy section
//! `retail`, the choice predicates, the retail excise, the scope of the average markup percentage, the conditional
//! buyer «Неплатник», the items the module posts to and the roles of the parties of its documents.

pub mod catalogs;
pub mod choice;
pub mod excise;
pub mod items;
pub mod nonpayer;
pub mod policy;
pub mod roles;
pub mod scope;

use module_sdk_ledger::accounts::ChartPatch;
use module_sdk_ledger::analytics::AnalyticTypeDecl;
use module_sdk_ledger::app::ChartPatches;
use module_sdk_ledger::core_catalogs::{WarehouseData, WarehouseKind};
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::ChoiceParam;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::{ModuleBuilder, acc};

/// Code of the module (`ModuleInfo.code`, the RPC prefix `retail.*`, the policy section and the
/// menu section `retail`).
pub const MODULE: &str = "retail";

/// The analytic type «Точка продажу»: the shop warehouses.
pub const POINT_TYPE: &str = "retail.point";

/// Registers the catalogs, the choice predicates and the section of the policy with its options.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    catalogs::register(m);
    choice::register(m);
    policy::register(m);
    register_analytics(m);
}

/// The analytics of the module: the type «Точка продажу» and the second analytics of 641.
fn register_analytics(m: &mut ModuleBuilder<'_>) {
    // «Точка продажу»: an analytic type over the warehouses of the kind «Роздрібний», which
    // marks the turnovers of a shop (93, 702, 902 of a café with several points). There is no
    // list of points alongside the warehouses.
    m.analytic_type(
        AnalyticTypeDecl::catalog::<Warehouse>(POINT_TYPE)
            .label("Точка продажу", "Точки продажу")
            .choice(
                ChoiceParam::values(
                    WarehouseData::F.kind.name(),
                    &[WarehouseKind::Retail.code()],
                )
                .message("«{value}» — не роздрібний склад: точка продажу — склад магазину"),
            ),
    );
    // «Місце торгівлі» is the second analytics of 641: the retail excise is accrued and paid by
    // place of trade, the shop (ПКУ пп. 213.1.9, 214.1.4, ст. 213–216 (unverified: the
    // points)). Its value is the shop's warehouse (the same items as «Точка продажу» above),
    // and the КАТОТТГ of the place is the address on the warehouse card. An account with
    // entries keeps its subconto kinds (`engine.chart_attributes_frozen`), so the kind is in
    // the e9 chart before the launch; the Z-report with the excise and the declaration fill it
    // later. A side built from `acc::TAXES` leaves the position empty.
    m.contribute::<ChartPatches>(ChartPatch::add_subconto(
        acc::TAXES.code(),
        <Warehouse as Kind>::CODE,
    ));
}
