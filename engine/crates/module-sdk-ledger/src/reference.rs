//! Reference data kept outside the code

// surface: A catalog card built from the rows of a set (`SetTarget::Catalog`)
pub use engine::platform::reference::CatalogRow;
// surface: The packs of an installation
pub use engine::platform::reference::PackStore;
// surface: The key of a table set, typed by the type `T` of its rows
pub use engine::platform::reference::RefSet;
// surface: A module's declaration of a reference data set
pub use engine::platform::reference::ReferenceSetDef;
// surface: The type of the data of a set's rows: rows are checked against it, and its JSON Schema
// documents the set
pub use engine::platform::reference::RowType;
// surface: A row of a set; every set uses the same envelope
pub use engine::platform::reference::SetRow;
// surface: Where a set is stored in a database
pub use engine::platform::reference::SetTarget;
