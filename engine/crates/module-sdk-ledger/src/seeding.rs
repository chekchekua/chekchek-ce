//! Helpers for seeders: «create the catalog item with this code if it is missing», and looking up a
//! seeded item by its code (one shared helper instead of boilerplate in each crate)

// surface: Creates an item of `catalog_type` with `code`, `name` and `data` (validated like any
// save
pub use engine::seeding::ensure_catalog_item;
// surface: The id of a seeded item by its code; `NotFound` when it does not exist
pub use engine::seeding::require_seeded;
// surface: The id of a seeded item by its code, when it exists (the user may have marked it for
// deletion)
pub use engine::seeding::seeded;
// surface: Expense item «Уцінка запасів нижче собівартості» (946
pub use engine::seeding::INVENTORY_WRITEDOWN_ITEM;
// surface: Income item «Відшкодування раніше списаних активів» (716): the recovery of a loss from
// the culpable party
pub use engine::seeding::LOSS_RECOVERY_ITEM;
// surface: Expense item «Природний убуток у межах норм» (947): natural loss written off within the
// norms, with no VAT liabilities under п. 198.5 ПКУ
pub use engine::seeding::NATURAL_LOSS_ITEM;
