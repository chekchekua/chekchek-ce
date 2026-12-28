//! «Купівля рухомого майна у фізичної особи»

// surface: The errors of a purchase with movable property of a natural person (the document's
// invariants)
pub use engine::movable_sale::check;
// surface: The withholding entries
pub use engine::movable_sale::entries;
// surface: Fills a header's `PersonSaleFields`: the flag of a natural person and the taxes computed
// on the price (blank while the statement is incomplete)
pub use engine::movable_sale::fill;
// surface: Whether the fixed asset is a vehicle: its card is on 105 «Транспортні засоби»
// (Інструкція № 291)
pub use engine::movable_sale::is_vehicle_asset;
// surface: Whether the item is a vehicle by its code of УКТ ЗЕД (`VEHICLE_UKTZED`)
pub use engine::movable_sale::is_vehicle_item;
// surface: A purchase's warnings about its seller (`purchase` is what the document buys)
pub use engine::movable_sale::seller_warnings;
// surface: The taxes that a purchase at `price` withholds
pub use engine::movable_sale::withholding;
// surface: The fields of a purchase of movable property from a natural person, flattened into the
// header of every document with `Cap::PersonPropertyPurchase` (the view that the 4ДФ and the rule
// read)
pub use engine::movable_sale::PersonSaleFields;
// surface: A posted purchase of movable property from a natural person with the taxes withheld
pub use engine::movable_sale::Purchase;
// surface: What the seller states about the sale (the fields the accountant fills)
pub use engine::movable_sale::SaleStatement;
// surface: The taxes the tax agent withholds (all in hryvnias)
pub use engine::movable_sale::Withholding;
// surface: The names of the fields in the group «the property of a natural person» of a form
pub use engine::movable_sale::STATEMENT_FACET;
// surface: The names of the fields in the group of the treaty relief for a nonresident seller
pub use engine::movable_sale::TREATY_FACET;
// surface: The names of the fields in the group of the taxes that the seller paid himself
pub use engine::movable_sale::PAID_HIMSELF_FACET;
