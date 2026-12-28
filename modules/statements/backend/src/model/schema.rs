//! The financial statements' own tables (the lines entered by hand): the baseline schema of epoch 9
//! (`statements_e9_001`, generated from the declarations). See [`crate::queries::store`] for what
//! they hold and how they are read and written.

use module_sdk_ledger::Migration;

use crate::domain::category::Category;
use crate::queries::store::{CategorySource, ComparativeSource, RunStatus};

pub const MIGRATIONS: &[Migration] = &[module_sdk_ledger::own::base_schema(
    "statements_e9_001",
    TABLES,
    "",
)];

/// The module's tables: every table that its migrations create.
pub const TABLES: &[module_sdk_ledger::own::Table] = &[
    ADJUSTMENTS,
    CATEGORIES,
    COMPARATIVES,
    MANUAL_LINES,
    RUNS,
    SHARE_EVENTS,
    SHARE_SETTINGS,
];
/// A table of the module `statements`.
pub const ADJUSTMENTS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: adjustments,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        form: Text,
        year: Integer,
        month: Integer,
        column_key: Text,
        line: Text,
        delta: Integer [check("delta IN (-1, 1)")],
        reason: Text,
        updated_at: Text,
    },
    primary_key: [org_id, form, year, month, column_key, line],
};
/// A table of the module `statements`.
pub const CATEGORIES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: categories,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        category: Text [codes(Category)],
        computed: Text [null],
        assets: BigInt [null],
        revenue: BigInt [null],
        employees: Integer [null],
        rate: Text [null],
        source: Text [open_codes(CategorySource)],
        reason: Text [default("")],
        updated_at: Text,
    },
    primary_key: [org_id, year],
};
/// A table of the module `statements`.
pub const COMPARATIVES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: comparatives,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        form: Text,
        edition: Text,
        year: Integer,
        month: Integer,
        // The key of a column of the form (`ComparativeColumn`, as in the JSON of the form), not a
        // value of a list.
        column_key: Text,
        line: Text,
        exact: BigInt [null],
        presented: Text [null],
        source: Text [open_codes(ComparativeSource)],
        comment: Text [default("")],
        updated_at: Text,
    },
    primary_key: [org_id, form, year, month, column_key, line],
};
/// A table of the module `statements`.
pub const MANUAL_LINES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: manual_lines,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        form: Text,
        year: Integer,
        month: Integer,
        line: Text,
        amount: BigInt,
        reason: Text,
        updated_at: Text,
    },
    primary_key: [org_id, form, year, month, line],
};
/// A table of the module `statements`.
pub const RUNS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: runs,
    columns: {
        id: Text [pk],
        org_id: Text [references(pri_core_catalog_items(id))],
        period_type: Integer,
        period_month: Integer,
        period_year: Integer,
        framework: Text,
        status: Text [open_codes(RunStatus)],
        fingerprint: Text,
        data: Text,
        reason: Text [default("")],
        created_at: Text,
    },
    indexes: [
        ix("org", &["org_id", "period_year"]),
    ],
};
/// A table of the module `statements`.
pub const SHARE_EVENTS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: share_events,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        line_no: Integer,
        date: Text,
        kind: Text,
        qty: BigInt [check("qty > 0")],
        note: Text [default("")],
    },
    primary_key: [org_id, line_no],
};
/// A table of the module `statements`.
pub const SHARE_SETTINGS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: statements, entity: share_settings,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        potential: BigInt [default(0)],
        preferred: BigInt [default(0)],
    },
    primary_key: [org_id, year],
};
