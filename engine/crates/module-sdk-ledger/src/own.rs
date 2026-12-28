//! The module's own tables: their declarations (`table!`), the schema of a new database and what
//! of them is derived from the books. A module reaches no table but its own.

use engine::platform::schema;

// surface: A version of a figure derived from the books that a rebuild may start from
pub use engine::storage::Checkpoint;
// surface: A table whose rows belong to a date: a write to a closed month is refused
pub use engine::storage::DatedTable;
// surface: Tables computed from the books, rebuilt by the program
pub use engine::storage::Derived;
// surface: How a derived table is kept in step with the books
pub use engine::storage::DerivedKind;
// surface: The declaration of an own table, the value of `table!`
pub use engine::storage::Table;
// surface: Feeds the rows of an own table into the stamp of a computation that reads it
pub use engine::storage::own::feed_rows;
// surface: The values of the parameters of a statement, by position
pub use engine::storage::own::params;
// surface: A type a column gives (`Row::get`)
pub use engine::storage::own::FromValue;
// surface: A column holds a value of another type (the answer of `FromValue::from_value`)
pub use engine::storage::own::OtherType;
// surface: A row of the answer, read by type
pub use engine::storage::own::Row;
// surface: A type a parameter takes
pub use engine::storage::own::ToValue;
// surface: A value as the database keeps it
pub use engine::storage::own::Value;
// surface: The writes into an own table, inside `write_rows`
pub use engine::storage::own::Writer;

// surface: The migration that creates the module's tables in a new database, from the schema that
// the release froze; `sql` is what the declarations do not say (usually empty)
pub const fn base_schema(
    id: &'static str,
    tables: &'static [Table],
    sql: &'static str,
) -> engine::Migration {
    engine::Migration::base(id, schema::SNAPSHOT, tables, sql)
}

// surface: The migration that adds the module's new tables after the release froze the schema; its
// text is generated from the declarations
pub const fn new_tables(id: &'static str, tables: &'static [Table]) -> engine::Migration {
    engine::Migration::generated(id, schema::GENERATED, schema::GENERATED_PATH, tables)
}
