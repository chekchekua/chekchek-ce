//! The module's tables: the migration journal, and the links from the rows of the files to the
//! objects they created or matched. `migration_e9_001`, generated from the declarations, is the
//! base schema of epoch 9.

use module_sdk_ledger::prelude::*;

pub const MIGRATIONS: &[Migration] = &[module_sdk_ledger::own::base_schema(
    "migration_e9_001",
    TABLES,
    "",
)];

/// The module's tables: every table that its migrations create.
pub const TABLES: &[module_sdk_ledger::own::Table] = &[BATCHES, LINKS];
/// A table of the module `migration`.
pub const BATCHES: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: migration, entity: batches,
    columns: {
        id: Text [pk],
        org: Text,
        at: Text,
        user_id: Text [null],
        user_name: Text [default("")],
        date: Text [null],
        files_json: Text,
        options_json: Text,
        summary_json: Text,
        documents_json: Text,
        hash: Text,
    },
    indexes: [
        ix("org", &["org", "date"]),
    ],
    mutability: [AppendOnly],
    refusal: "Журнал перенесень не можна змінювати або видаляти",
};
/// A table of the module `migration`.
pub const LINKS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: Primary, owner: migration, entity: links,
    columns: {
        org: Text,
        type: Text,
        key: Text,
        object_id: Text,
        batch_id: Text,
    },
    primary_key: [org, type, key],
};
