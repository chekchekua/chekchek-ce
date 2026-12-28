//! A module's derived table (`drv_<module>_…`) is written only by its module's calculator
//! (`DerivedTx::write_own_derived`): opening a primary table of the module (`WriteCtx::write_own`)
//! does not write it, and the statements of that opening write no core table either.

use engine::prelude::*;
use engine::testing::TestApp;
use pretty_assertions::assert_eq;

const TABLES: &[engine::storage::Table] = &[
    engine::table! { tier: Primary, owner: mdmod, entity: data },
    engine::table! { tier: Derived, owner: mdmod, entity: cache },
    engine::table! {
        tier: Primary, owner: mdmod, entity: marks,
        columns: {
            doc_id: Text [pk references(pri_core_documents(id))],
        },
    },
];

const SCHEMA: &[Migration] = &[Migration::new(
    "mdmod_001",
    "CREATE TABLE pri_mdmod_data (v TEXT NOT NULL);
     CREATE TABLE drv_mdmod_cache (v TEXT NOT NULL);
     CREATE TABLE pri_mdmod_marks (
         doc_id TEXT NOT NULL PRIMARY KEY REFERENCES pri_core_documents(id)
     ) STRICT;",
)];

static CACHE: engine::storage::Derived = engine::storage::Derived {
    tables: &[TABLES[1]],
    version: 1,
    title: "Кеш модуля",
    kind: engine::storage::DerivedKind::Checkpoint(engine::storage::Checkpoint { check: None }),
};

engine::input! {
    struct SqlInput {
        sql: ["required", "string"],
    }
}

/// `mdMod.inOwn {sql}`: the statement inside `write_own` of the module's primary table.
struct InOwn;

impl Command for InOwn {
    const EFFECT: engine::usecase::WriteEffect = engine::usecase::WriteEffect::Data;
    const NAME: &'static str = "mdMod.inOwn";
    const DESCRIPTION: &'static str = "Запис усередині write_own";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = SqlInput;
    type Output = usize;

    fn execute(&self, input: SqlInput, ctx: &mut WriteCtx<'_>) -> Result<usize> {
        ctx.write_own(TABLES[0], None, ChangeFrom::Start, |own| {
            own.execute(&input.sql, [])
        })
    }
}

/// `mdMod.ownDerived`: `write_own` of the module's derived table.
struct OwnDerived;

impl Command for OwnDerived {
    const EFFECT: engine::usecase::WriteEffect = engine::usecase::WriteEffect::Data;
    const NAME: &'static str = "mdMod.ownDerived";
    const DESCRIPTION: &'static str = "write_own похідної таблиці";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = engine::usecase::NoInput;
    type Output = usize;

    fn execute(&self, _: engine::usecase::NoInput, ctx: &mut WriteCtx<'_>) -> Result<usize> {
        ctx.write_own(TABLES[1], None, ChangeFrom::Start, |own| {
            own.execute("INSERT INTO drv_mdmod_cache (v) VALUES ('x')", [])
        })
    }
}

/// `mdMod.markOwn {sql}`: the statement inside `write_own` of the table that references the core.
struct MarkOwn;

impl Command for MarkOwn {
    const EFFECT: engine::usecase::WriteEffect = engine::usecase::WriteEffect::Data;
    const NAME: &'static str = "mdMod.markOwn";
    const DESCRIPTION: &'static str = "Запис таблиці з посиланням на документ";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = SqlInput;
    type Output = usize;

    fn execute(&self, input: SqlInput, ctx: &mut WriteCtx<'_>) -> Result<usize> {
        ctx.write_own(TABLES[2], None, ChangeFrom::Start, |own| {
            own.execute(&input.sql, [])
        })
    }
}

/// `mdMod.readOwn {sql}`: whether the query through `own_tables()` returns a row.
struct ReadOwn;

impl Command for ReadOwn {
    const EFFECT: engine::usecase::WriteEffect = engine::usecase::WriteEffect::Data;
    const NAME: &'static str = "mdMod.readOwn";
    const DESCRIPTION: &'static str = "Читання через own_tables";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = SqlInput;
    type Output = bool;

    fn execute(&self, input: SqlInput, ctx: &mut WriteCtx<'_>) -> Result<bool> {
        Ok(ctx.own_tables().prepare_cached(&input.sql)?.exists([])?)
    }
}

struct MdMod;

impl Module for MdMod {
    fn manifest(&self) -> Manifest {
        Manifest::new("mdmod", "Похідна таблиця модуля")
            .applies_to_all("тестова реєстрація")
            .version("0.1.0")
            .of_tests()
            .owns_rpc_prefix("mdMod")
    }
    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.tables(TABLES);
        m.migrations(SCHEMA);
        m.derived(&CACHE);
        m.usecase(InOwn);
        m.usecase(OwnDerived);
        m.usecase(MarkOwn);
        m.usecase(ReadOwn);
    }
}

fn count(t: &TestApp, table: &str) -> i64 {
    t.conn
        .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn the_opening_of_a_primary_table_writes_no_derived_one_nor_the_core() {
    let mut t = TestApp::builder().module(MdMod).build();
    assert_eq!(
        t.ok(
            "mdMod.inOwn",
            json!({"sql": "INSERT INTO pri_mdmod_data (v) VALUES ('свій')"})
        ),
        json!(1)
    );
    for (sql, refusal) in [
        (
            "INSERT INTO drv_mdmod_cache (v) VALUES ('повз калькулятор')",
            "запис у таблицю модуля «drv_mdmod_cache» (INSERT) лише через запис таблиць модуля ядром",
        ),
        (
            "DELETE FROM drv_mdmod_cache",
            "запис у таблицю модуля «drv_mdmod_cache» (DELETE) лише через запис таблиць модуля ядром",
        ),
        (
            "DELETE FROM led_core_gl_entries",
            "запис у таблицю ядра «led_core_gl_entries» (DELETE) поза API запису платформи",
        ),
        (
            "DELETE FROM drv_core_change_marks",
            "запис у таблицю ядра «drv_core_change_marks» (DELETE) поза API запису платформи",
        ),
        (
            "DELETE FROM drv_core_meta",
            "запис у таблицю ядра «drv_core_meta» (DELETE) поза API запису платформи",
        ),
        (
            "INSERT INTO pri_mdmod_data (v) SELECT org_id FROM drv_core_change_marks",
            "запит таблиць модуля читає таблицю ядра «drv_core_change_marks»",
        ),
    ] {
        let e = t.err("mdMod.inOwn", json!({ "sql": sql }));
        assert!(e.message.contains(refusal), "{sql}: {}", e.message);
    }
    let e = t.err("mdMod.ownDerived", json!({}));
    assert!(
        e.message
            .contains("«drv_mdmod_cache» — не таблиця модуля шару pri, led чи sys"),
        "{}",
        e.message
    );
    assert_eq!(count(&t, "pri_mdmod_data"), 1);
    assert_eq!(count(&t, "drv_mdmod_cache"), 0);
}

/// The foreign key of a module's table needs the lookup of its parent row only when a row is
/// written; the module itself reads no column of the core, the referenced key included.
#[test]
fn a_referenced_key_of_the_core_is_not_read_by_the_module() {
    let mut t = TestApp::builder().module(MdMod).build();
    let refusal = "запит таблиць модуля читає таблицю ядра «pri_core_documents»";
    for sql in [
        "SELECT id FROM pri_core_documents",
        "SELECT ID FROM PRI_CORE_DOCUMENTS",
        "SELECT m.doc_id FROM pri_mdmod_marks m JOIN pri_core_documents d ON d.id = m.doc_id",
    ] {
        let e = t.err("mdMod.readOwn", json!({ "sql": sql }));
        assert!(e.message.contains(refusal), "{sql}: {}", e.message);
    }
    for sql in [
        "INSERT INTO pri_mdmod_marks (doc_id) SELECT id FROM pri_core_documents",
        "INSERT INTO pri_mdmod_marks (doc_id) SELECT Id FROM \"Pri_Core_Documents\"",
        "DELETE FROM pri_mdmod_marks WHERE doc_id IN (SELECT id FROM pri_core_documents)",
    ] {
        let e = t.err("mdMod.markOwn", json!({ "sql": sql }));
        assert!(e.message.contains(refusal), "{sql}: {}", e.message);
    }

    // The core checks the reference: the write is let through to it, and a missing document is
    // the answer of the key, not of the guard.
    let e = t.err(
        "mdMod.markOwn",
        json!({"sql": "INSERT INTO pri_mdmod_marks (doc_id) VALUES ('немає')"}),
    );
    assert!(!e.message.contains(refusal), "{}", e.message);
    assert_eq!(count(&t, "pri_mdmod_marks"), 0);
    assert_eq!(
        t.ok(
            "mdMod.markOwn",
            json!({"sql": "DELETE FROM pri_mdmod_marks WHERE doc_id = 'немає'"})
        ),
        json!(0)
    );
    assert_eq!(
        t.ok(
            "mdMod.readOwn",
            json!({"sql": "SELECT doc_id FROM pri_mdmod_marks"})
        ),
        json!(false)
    );
}
