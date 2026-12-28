//! The module's catalogs: territorial communities with their councils' rates, objects of taxation
//! (land plots and real estate; passenger cars are in the section «Транспортний податок» of the
//! core's shared «Транспортні засоби»), the Ministry of Economy's list, pollutants, kinds of waste,
//! emission sources and water sources. They live in the engine's shared catalog tables; the module
//! has no SQL tables of its own. There is one file per catalog code; `common` holds the field
//! metadata and checks that several of them share.

pub mod common;
pub mod emission_source;
pub mod land_plot;
pub mod luxury_car_entry;
pub mod pollutant;
pub mod real_estate;
pub mod territorial_community;
pub mod waste_kind;
pub mod water_source;

pub use crate::extensions::vehicle::{TransportTaxOnVehicle, VEHICLE};
pub use emission_source::{
    EMISSION_SOURCE, EmissionSource, EmissionSourceData, EmissionSourceDataDraft,
};
pub use land_plot::{LAND_PLOT, LandPlot, LandPlotData};
pub use luxury_car_entry::{LUXURY_ENTRY, LuxuryEntry, LuxuryEntryData};
pub use pollutant::{POLLUTANT, Pollutant, PollutantData};
pub use real_estate::{REAL_ESTATE, RealEstate, RealEstateData};
pub use territorial_community::{COMMUNITY, CommunityData, TerritorialCommunity};
pub use waste_kind::{WASTE_KIND, WasteKind, WasteKindData};
pub use water_source::{WATER_SOURCE, WaterSource, WaterSourceData, WaterSourceDataDraft};

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::AddressInResponses;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::{ProfileFlag, Visibility};

use super::MODULE;

/// The card of a fixed asset that an object of taxation may be kept as (`mod-assets`; the base card
/// is in the core).
pub use module_sdk_ledger::assets::FIXED_ASSET;

/// A placement in the section of the module.
pub(crate) fn place(section_order: u32, group: &str, label: Option<&str>) -> Placement {
    let p = Placement::new(MODULE, group, section_order);
    match label {
        Some(l) => p.label(l),
        None => p,
    }
}

/// Registers the module's catalogs; what it adds to the core's cards (vehicles, taxes, fixed
/// assets) is in its extensions (`crate::extensions`).
///
/// Each catalog is set up in one chain on its handle: the invariants of its cards on their
/// structures (`module_sdk_ledger::typed::CatalogInvariants`); the addresses of the objects are
/// objects in the responses of the API (`AddressInResponses` of the core).
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.catalog(land_plot::LandPlotCatalog)
        .address_in_responses()
        .typed::<LandPlot>()
        .invariants();
    m.catalog(real_estate::RealEstateCatalog)
        .address_in_responses()
        .typed::<RealEstate>()
        .invariants();
    m.catalog(water_source::WaterSourceCatalog)
        .typed::<WaterSource>()
        .invariants();
    m.catalog(emission_source::emission_source_meta());
    m.catalog(territorial_community::CommunityCatalog)
        .typed::<TerritorialCommunity>()
        .invariants();
    m.catalog(luxury_car_entry::luxury_meta());
    m.catalog(pollutant::pollutant_meta())
        .typed::<Pollutant>()
        .invariants();
    m.catalog(waste_kind::waste_kind_meta());
    places(m);
}

/// Places the catalogs in the section of the module, because the metadata do not place the type.
/// «Довідники» lists them by the same conditions: the returns of these taxes are filed by legal
/// entities, while an entrepreneur of the 2nd and 3rd groups enters land for the minimum tax
/// liability (п. 297-1.1 ПКУ).
fn places(m: &mut ModuleBuilder<'_>) {
    let legal = || Some(Visibility::legal_entity());
    let with_land = Visibility::flag(ProfileFlag::SingleTax1).not();

    catalog::<LandPlot>(m, 10, Some(with_land));
    catalog::<RealEstate>(m, 20, None);
    catalog::<TerritorialCommunity>(m, 60, None);

    catalog::<WaterSource>(m, 40, legal());
    catalog::<EmissionSource>(m, 50, legal());
    catalog::<LuxuryEntry>(m, 70, legal());
    catalog::<Pollutant>(m, 80, legal());
    catalog::<WasteKind>(m, 90, legal());
}

/// Places the list of the catalog `T` for the organizations `whom` (`None`: for everyone).
fn catalog<T: Kind>(m: &mut ModuleBuilder<'_>, order: u32, whom: Option<Visibility>) {
    let mut placement = place(order, "catalogs", None);
    placement.visible = whom;
    m.menu(Menu::place(ItemRef::of::<T>(), placement));
}
