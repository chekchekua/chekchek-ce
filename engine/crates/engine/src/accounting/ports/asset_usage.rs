//! The port for the usage of a fixed asset: whether the asset on a card is in use and when it left
//! the books, for a module whose objects are linked to a fixed asset card.
//!
//! A local tax object (a land plot, a building, a car) may name the fixed asset it is kept as. The
//! previous owner pays until the beginning of the month in which the right ended (пп. 266.8.1,
//! 267.6.5, п. 286.5 ПКУ), so the closing step of `mod-localtax` warns when the asset has been
//! disposed of while the object's card has no end of the right. The usage registers
//! (`assets.in_use`, `assets.held_for_sale`) belong to `mod-assets`, which provides the port
//! (`app.provide::<dyn AssetUsage>(…)`); the consumer calls `ctx.port::<dyn AssetUsage>()` without
//! depending on that crate. Without a provider (an application without fixed assets) the lookup
//! returns `None` and nothing is checked.

use kernel::{Amount, Date, Id, MomentBound, Months};

use crate::error::Result;
use crate::posting::PostingReads;

/// The state of a fixed asset as of a moment bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AssetState {
    /// Put into use and neither disposed nor reclassified as held for sale.
    pub in_use: bool,
    /// The date the asset left the books (a disposal, or the sale of an asset held for sale),
    /// when it was not put into use again after it.
    pub disposed_on: Option<Date>,
}

/// The group of an asset in the minimum terms of the depreciation of an entrepreneur on the general
/// system (пп. 177.4.9 ПКУ — its own table, not the one of пп. 138.3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrepreneurGroup {
    /// Група 1: «капітальні витрати на поліпшення земель, не пов'язані з будівництвом».
    LandImprovement,
    /// Група 2: «будівлі, споруди, передавальні пристрої».
    Building,
    /// Група 3: «машини, обладнання, тварини, багаторічні насадження та інше».
    Equipment,
    /// Група 4: «нематеріальні активи».
    Intangible,
}

/// What the depreciation of an asset of an entrepreneur starts from (пп. 177.4.7–177.4.9 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntrepreneurAsset {
    pub commissioned_on: Date,
    /// The initial cost: the cost at the end of the day it was put into use.
    pub cost: Amount,
    /// The useful life the entrepreneur set in the card.
    pub life: Months,
    /// The useful life of the tax accounting in the card (the one of the books when not set apart).
    pub tax_life: Months,
    pub group: EntrepreneurGroup,
}

/// What the purchase of an asset is in the expenses of an entrepreneur on the general system
/// (пп. 177.4.5, пп. 14.1.138 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurchaseCost {
    /// A fixed asset or an intangible one: the payment for it is never an expense.
    FixedAsset,
    /// A low-value object: an expense in full.
    LowValue,
}

/// The usage of an organization's fixed assets.
#[engine_macros::scoped]
pub trait AssetUsage: Send + Sync {
    /// The state of `asset` of `org` after the movements through `at`.
    fn state(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<AssetState>;

    /// The initial cost and the term of `asset` when it is in use at `at` and an entrepreneur may
    /// depreciate it; `None` for land, a low-value object (пп. 14.1.138 ПКУ), an asset that is not
    /// used in the business and an asset that is not in use.
    fn entrepreneur_asset(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<Option<EntrepreneurAsset>>;

    /// What the purchase of `asset` is by its state at `at` (just after the document of the
    /// purchase).
    fn purchase_cost(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<PurchaseCost>;

    /// The register of the assets in use, its first dimension the asset: a calculator that reads
    /// [`AssetUsage::first_use`] watches it.
    fn in_use_register(&self) -> &'static str;

    /// The movement that put `asset` into use for the first time; `None`: it never was.
    fn first_use(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
    ) -> Result<Option<crate::registers::StoredMovement>>;

    /// The documents that brought `asset` from a supplier (or the works on it), each once.
    fn purchases(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
    ) -> Result<Vec<Id>>;

    /// The improvements that raised the initial cost of `asset` through `at`: the date the work was
    /// finished and the cost (пп. 177.4.6 ПКУ), in time order.
    fn improvements(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        asset: crate::typed::Ref<crate::accounting::assets::FixedAsset>,
        at: MomentBound,
    ) -> Result<Vec<(Date, Amount)>>;
}
