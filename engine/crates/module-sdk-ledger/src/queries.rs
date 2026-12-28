//! A narrow query layer over the core tables for modules

// surface: Writes the rows of a query over the module's own tables, for organization `org`, to
// `sink` in the format of `feed_rows`
pub use engine::platform::queries::feed_own_rows;
