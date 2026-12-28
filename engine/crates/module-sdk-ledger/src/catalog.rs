//! Catalogs (довідники): generic storage in `pri_core_catalog_items`, validation by metadata and
//! type-specific hooks

// surface: A text's sort key in Ukrainian alphabetical order (ДСТУ 4772:2007 «Абетка»): digits,
// then Latin, then Cyrillic «а б в г ґ д е є ж з и і ї й к … ь ю я», case-insensitive
pub use engine::catalog::uk_sort_key;
// surface: Filter of `ReadCtx::catalog_list`
pub use engine::catalog::CatalogFilter;
// surface: A stored catalog item
pub use engine::catalog::CatalogItem;
// surface: Caching name resolver (see `ReadCtx::names`)
pub use engine::catalog::Names;
// surface: The reads of one phase of a query that picks its form at run time (`FastOrComputes`,
// `DependsOnParams`)
pub use engine::catalog::Phase;

// surface: the most rows one page of a list holds: a module that needs a whole catalog refuses a
// longer one
pub const PAGE_MAX: i64 = engine::platform::api::interactive::PAGE_MAX;
