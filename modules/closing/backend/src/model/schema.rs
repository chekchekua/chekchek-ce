//! The closing module's own tables, the base schema of epoch 9 (`closing_e9_001`, generated from
//! the declarations). The table of the closed months (`pri_core_closing_periods`) belongs to the
//! closing of the core (the base schema of the core, `module_sdk_ledger::schema`).

use module_sdk_ledger::Migration;

pub const MIGRATIONS: &[Migration] = &[
    module_sdk_ledger::own::base_schema("closing_e9_001", TABLES, ""),
    // «Інші тимчасові різниці» (`queries::other_tax_differences`).
    module_sdk_ledger::own::new_tables("closing_e9_002", &[OTHER_TAX_DIFFERENCES]),
];

/// The module's tables: every table that its migrations create.
pub const TABLES: &[module_sdk_ledger::own::Table] =
    &[PRIOR_INCOMES, TAX_LOSSES, OTHER_TAX_DIFFERENCES];
/// A table of the module `closing`: the income of a year (line 2280, kopecks) that the accountant
/// enters when the ledger of that year is not in the program. It decides the profit tax regime of
/// the next year (ПКУ пп. 134.1.1, п. 137.5).
pub const PRIOR_INCOMES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: closing, entity: prior_incomes,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        amount: BigInt [check("amount >= 0")],
        updated_at: Text,
    },
    primary_key: [org_id, year],
};
/// A table of the module `closing`.
/// years on 1 January (`amount` in kopecks, positive).
pub const TAX_LOSSES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: closing, entity: tax_losses,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        amount: BigInt [check("amount >= 0")],
        updated_at: Text,
    },
    primary_key: [org_id, year],
};
/// A table of the module `closing`: «Інші тимчасові різниці», the amounts of the deferred tax asset
/// (17) and liability (54) on 31 December for the differences that the program does not compute
/// (kopecks, of any sign), in force until the row of a later year.
pub const OTHER_TAX_DIFFERENCES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: closing, entity: other_tax_differences,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        asset: BigInt,
        liability: BigInt,
        note: Text,
        updated_at: Text,
    },
    primary_key: [org_id, year],
};

/// The tables whose rows are inputs of the closing of a year: the loss of previous years and the
/// income of the previous year. They are written only through `WriteCtx::write_own`, which applies
/// the period lock of the core to 1 January of the year they are inputs of.
pub const DATED: &[module_sdk_ledger::own::DatedTable] = &[
    DATED_PRIOR_INCOMES,
    DATED_TAX_LOSSES,
    DATED_OTHER_TAX_DIFFERENCES,
];
/// [`PRIOR_INCOMES`]: the income of a year, an input of the next one.
pub const DATED_PRIOR_INCOMES: module_sdk_ledger::own::DatedTable =
    module_sdk_ledger::own::DatedTable::new(PRIOR_INCOMES);
/// [`TAX_LOSSES`]: the opening loss of a year.
pub const DATED_TAX_LOSSES: module_sdk_ledger::own::DatedTable =
    module_sdk_ledger::own::DatedTable::new(TAX_LOSSES);
/// [`OTHER_TAX_DIFFERENCES`]: an input of the closing of December of the year.
pub const DATED_OTHER_TAX_DIFFERENCES: module_sdk_ledger::own::DatedTable =
    module_sdk_ledger::own::DatedTable::new(OTHER_TAX_DIFFERENCES);
