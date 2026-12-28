//! «Необоротні активи»: the card of an asset, the vehicle and land cards, the capital investments,
//! a lease

// surface: Which organizations the «ОЗ і НМА» area applies to
pub use engine::assets::applies;
// surface: «Необоротний актив» (`fixed_asset`)
pub use engine::assets::FixedAsset;
// surface: The data of the base `fixed_asset` card (mod-assets adds its fields through an
// extension)
pub use engine::assets::FixedAssetData;
// surface: Accounts allowed for assets, as shown in hints and errors (Інструкція № 291
pub use engine::assets::ALLOWED_ACCOUNTS_TEXT;
// surface: Accounts allowed for depreciation expenses
pub use engine::assets::EXPENSE_ACCOUNTS;
// surface: Code of the catalog of non-current assets (also the subconto kind of 10–13, 15 and 286)
pub use engine::assets::FIXED_ASSET;

/// The core's base `fixed_asset` card (Необоротні активи)
pub mod card {
    // surface: The depreciation «Адреса витрат»: the account (a leaf of `EXPENSE_ACCOUNTS`), the
    // expense item, the division (23, 91), the product (23: not a group, not a service)
    pub use engine::assets::card::expense_address;
    // surface: «Необоротний актив» (`fixed_asset`)
    pub use engine::assets::card::FixedAsset;
    // surface: The data of the base `fixed_asset` card (mod-assets adds its fields through an
    // extension)
    pub use engine::assets::card::FixedAssetData;
}
