//! A module reads and writes its own tables with the types of the contract (`engine::storage::own`)
//! and names no type of the database driver. `losses` and `overrides` are parts of real modules
//! (`mod-closing`, the opening tax loss; `mod-fop`, the manual classification of a receipt) moved
//! to it with their SQL unchanged. The guard judges these statements as any other of a module.

use engine::prelude::*;
use engine::storage::own::{self, Row};
use engine::testing::{FnDocument, TestApp};
use pretty_assertions::assert_eq;

const LOSSES: engine::storage::Table = engine::table! {
    tier: Primary, owner: mown, entity: losses,
    columns: {
        org_id: Text [references(pri_core_catalog_items(id))],
        year: Integer,
        amount: BigInt [check("amount >= 0")],
        updated_at: Text,
    },
    primary_key: [org_id, year],
};
const OVERRIDES: engine::storage::Table = engine::table! {
    tier: Primary, owner: mown, entity: overrides,
    columns: {
        doc_id: Text [pk references(pri_core_documents(id))],
        kind: Text,
        comment: Text [null],
    },
};
const POINTS: engine::storage::Table =
    engine::table! { tier: Derived, owner: mown, entity: points };
const TABLES: &[engine::storage::Table] = &[LOSSES, OVERRIDES, POINTS];
const DATED: &[engine::storage::DatedTable] = &[engine::storage::DatedTable::new(LOSSES)];

const SCHEMA: &[Migration] = &[Migration::new(
    "mown_001",
    "CREATE TABLE pri_mown_losses (org_id TEXT NOT NULL REFERENCES pri_core_catalog_items(id),
         year INTEGER NOT NULL, amount BIGINT NOT NULL CHECK (amount >= 0), updated_at TEXT NOT NULL,
         PRIMARY KEY (org_id, year));
     CREATE TABLE pri_mown_overrides (doc_id TEXT PRIMARY KEY NOT NULL REFERENCES pri_core_documents(id),
         kind TEXT NOT NULL, comment TEXT);
     CREATE TABLE drv_mown_points (v TEXT NOT NULL);",
)];

static POINTS_DERIVED: engine::storage::Derived = engine::storage::Derived {
    tables: &[POINTS],
    version: 1,
    title: "Точки модуля",
    kind: engine::storage::DerivedKind::Checkpoint(engine::storage::Checkpoint { check: None }),
};

/// The opening tax loss of a year, as `mod-closing` keeps it (`queries/tax_losses.rs`).
mod losses {
    use super::*;

    pub fn entered(ctx: &dyn BoundedReads, org: &Id, year: i32) -> Result<Option<Amount>> {
        ctx.own_tables().first(
            "SELECT amount FROM pri_mown_losses WHERE org_id = ?1 AND year = ?2",
            own::params![org, year],
            |r| r.get(0),
        )
    }

    /// The rows of the organization, as `mod-vat` reads its registrations of a period
    /// (`own_tables_of`, parameters by name).
    pub fn between(
        ctx: &dyn BoundedReads,
        org: &Id,
        first: i32,
        last: Option<i32>,
    ) -> Result<Vec<(i32, Amount)>> {
        ctx.own_tables_of(org).rows(
            "SELECT year, amount FROM pri_mown_losses
              WHERE org_id = :org AND year >= :first AND (:last IS NULL OR year <= :last)
              ORDER BY year",
            &[(":first", &first), (":last", &last)],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    pub fn set(ctx: &mut WriteCtx<'_>, org: &Id, year: i32, amount: Amount) -> Result<usize> {
        let first_day = Period::new(year, 1)
            .map_err(|e| Error::field("year", e.to_string()))?
            .first_day();
        let updated_at = ctx.stamp().to_string();
        ctx.write_rows(LOSSES, Some(org), ChangeFrom::Date(first_day), |own| {
            if amount.is_zero() {
                own.execute(
                    "DELETE FROM pri_mown_losses WHERE org_id = ?1 AND year = ?2",
                    own::params![org, year],
                )
            } else {
                own.execute(
                    "INSERT INTO pri_mown_losses(org_id, year, amount, updated_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(org_id, year) DO UPDATE SET amount = excluded.amount,
                       updated_at = excluded.updated_at",
                    own::params![org, year, amount, updated_at],
                )
            }
        })
    }
}

/// The manual classification of a receipt, as `mod-fop` keeps it (`model/overrides.rs`).
mod overrides {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, engine::CodeEnum)]
    pub enum Kind {
        #[value(code = "INCOME", label = "Дохід")]
        Income,
        #[value(code = "NOT_INCOME", label = "Не дохід")]
        NotIncome,
    }

    #[derive(Debug, PartialEq, Eq)]
    pub struct Override {
        pub kind: Kind,
        pub comment: Option<String>,
    }

    /// A function that reads a row names the row of the contract.
    fn of_row(r: &Row<'_>) -> Result<Override> {
        Ok(Override {
            kind: r.code(0)?,
            comment: r.get(1)?,
        })
    }

    pub fn get(ctx: &dyn BoundedReads, doc: &Id) -> Result<Option<Override>> {
        ctx.own_tables().first(
            "SELECT kind, comment FROM pri_mown_overrides WHERE doc_id = ?1",
            own::params![doc],
            of_row,
        )
    }

    pub fn set(ctx: &mut WriteCtx<'_>, doc: &Id, kind: Kind, comment: Option<&str>) -> Result<()> {
        let doc = ctx.document(doc)?;
        ctx.write_rows_of(OVERRIDES, &doc, ChangeFrom::Date(doc.date), |own| {
            own.execute(
                "INSERT INTO pri_mown_overrides (doc_id, kind, comment) VALUES (?1, ?2, ?3)
                 ON CONFLICT(doc_id) DO UPDATE SET kind = excluded.kind, comment = excluded.comment",
                own::params![doc.id, kind.code(), comment],
            )
        })?;
        Ok(())
    }
}

engine::input! {
    struct SqlInput {
        sql: ["required", "string"],
    }
}

/// `mown.read {sql}`: the statement through the reading handle, the number of its rows.
struct ReadSql;

impl Query for ReadSql {
    const NAME: &'static str = "mown.read";
    const DESCRIPTION: &'static str = "Запит читання";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Speed = SlowOnLargeData;
    type Input = SqlInput;
    type Output = usize;

    fn execute(&self, input: SqlInput, ctx: &ReadCtx<'_>) -> Result<usize> {
        let rows = ctx
            .own_tables()
            .rows(&input.sql, own::params![], |_| Ok(()))?;
        Ok(rows.len())
    }
}

/// `mown.write {sql}`: the statement inside the opening of [`OVERRIDES`].
struct WriteSql;

impl Command for WriteSql {
    const EFFECT: WriteEffect = WriteEffect::Data;
    const NAME: &'static str = "mown.write";
    const DESCRIPTION: &'static str = "Запит запису";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = SqlInput;
    type Output = usize;

    fn execute(&self, input: SqlInput, ctx: &mut WriteCtx<'_>) -> Result<usize> {
        ctx.write_rows(OVERRIDES, None, ChangeFrom::Start, |own| {
            own.execute(&input.sql, own::params![])
        })
    }
}

/// `mown.readInWrite {sql}`: a query of the writer inside the opening of [`OVERRIDES`].
struct ReadInWriteSql;

impl Command for ReadInWriteSql {
    const EFFECT: WriteEffect = WriteEffect::Data;
    const NAME: &'static str = "mown.readInWrite";
    const DESCRIPTION: &'static str = "Запит читання під час запису";
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    type Input = SqlInput;
    type Output = bool;

    fn execute(&self, input: SqlInput, ctx: &mut WriteCtx<'_>) -> Result<bool> {
        ctx.write_rows(OVERRIDES, None, ChangeFrom::Start, |own| {
            own.exists(&input.sql, own::params![])
        })
    }
}

/// Writes the derived table of the module on every movement of the stock.
struct PointsCalculator;

impl Calculator for PointsCalculator {
    fn code(&self) -> &str {
        "mown.points"
    }
    fn watches(&self) -> &[&str] {
        &["stock"]
    }
    fn recalc(&self, tx: &mut DerivedTx<'_, '_>, org: &Id, _: &[DimKey], _: Moment) -> Result<()> {
        tx.write_derived_rows(POINTS, |own| {
            own.execute(
                "INSERT INTO drv_mown_points (v) VALUES (?1)",
                own::params![org],
            )
        })?;
        Ok(())
    }
}

struct Mown;

impl Module for Mown {
    fn manifest(&self) -> Manifest {
        Manifest::new("mown", "Власні таблиці")
            .applies_to_all("тестова реєстрація")
            .version("0.1.0")
            .of_tests()
            .owns_rpc_prefix("mown")
    }
    fn register(&self, m: &mut ModuleBuilder<'_>) {
        m.tables(TABLES);
        m.dated_tables(DATED);
        m.migrations(SCHEMA);
        m.derived(&POINTS_DERIVED);
        m.calculator(PointsCalculator);
        m.usecase(ReadSql);
        m.usecase(WriteSql);
        m.usecase(ReadInWriteSql);
        m.document(FnDocument::new(
            DocumentTypeMeta::of("mown_receipt", "Надходження", "Надходження")
                .field(FieldMeta::reference("warehouse", "Склад", "warehouse").required())
                .field(FieldMeta::reference("item", "Номенклатура", "item").required()),
            |_, doc| {
                let h = &doc.header;
                let mut set = MovementSet::new();
                set.movement(
                    RegMovement::receipt("stock")
                        .dim("warehouse", h.req_id("warehouse", "")?)
                        .dim("item", h.req_id("item", "")?)
                        .dim("batch", doc.id)
                        .qty("qty", Qty::from_scaled(1000)),
                );
                Ok(set)
            },
        ));
    }
}

struct Neighbour;

impl Module for Neighbour {
    fn manifest(&self) -> Manifest {
        Manifest::new("mneighbour", "Сусід")
            .applies_to_all("тестова реєстрація")
            .version("0.1.0")
            .of_tests()
    }
    fn register(&self, m: &mut ModuleBuilder<'_>) {
        const TABLES: &[engine::storage::Table] =
            &[engine::table! { tier: Primary, owner: mneighbour, entity: data }];
        const SCHEMA: &[Migration] = &[Migration::new(
            "mneighbour_001",
            "CREATE TABLE pri_mneighbour_data (v TEXT NOT NULL)",
        )];
        m.tables(TABLES);
        m.migrations(SCHEMA);
    }
}

fn app() -> TestApp {
    TestApp::builder().module(Mown).module(Neighbour).build()
}

fn posted_receipt(t: &mut TestApp, org: Id) -> Id {
    let (warehouse, item) = (t.warehouse("Склад"), t.goods("Цукор"));
    t.post_doc(
        "mown_receipt",
        org,
        "2026-03-05",
        json!({"warehouse": warehouse, "item": item}),
        json!({}),
    )
}

#[test]
fn a_value_is_written_replaced_read_and_deleted() {
    let mut t = app();
    let (org, other) = (t.org("ТОВ «Перше»"), t.org("ТОВ «Друге»"));
    let sum = Amount::from_scaled;

    t.write(|ctx| {
        losses::set(ctx, &org, 2024, sum(10_000))?;
        losses::set(ctx, &org, 2024, sum(15_000))?;
        losses::set(ctx, &org, 2025, sum(20_000))?;
        losses::set(ctx, &other, 2025, sum(99_900))
    });

    assert_eq!(
        t.read(|ctx| losses::entered(ctx, &org, 2024)),
        Some(sum(15_000))
    );
    assert_eq!(t.read(|ctx| losses::entered(ctx, &org, 2023)), None);
    assert_eq!(
        t.read(|ctx| losses::between(ctx, &org, 2024, None)),
        [(2024, sum(15_000)), (2025, sum(20_000))]
    );
    assert_eq!(
        t.read(|ctx| losses::between(ctx, &org, 2020, Some(2024))),
        [(2024, sum(15_000))]
    );
    assert_eq!(t.write(|ctx| losses::set(ctx, &org, 2024, Amount::ZERO)), 1);
    assert_eq!(t.read(|ctx| losses::entered(ctx, &org, 2024)), None);
}

#[test]
fn the_rows_of_a_document_are_written_from_its_date() {
    let mut t = app();
    let org = t.org("ТОВ «Тест»");
    let doc = posted_receipt(&mut t, org);

    assert_eq!(t.read(|ctx| overrides::get(ctx, &doc)), None);
    t.write(|ctx| overrides::set(ctx, &doc, overrides::Kind::Income, Some("аванс")));
    assert_eq!(
        t.read(|ctx| overrides::get(ctx, &doc)),
        Some(overrides::Override {
            kind: overrides::Kind::Income,
            comment: Some("аванс".to_string())
        })
    );
    t.write(|ctx| overrides::set(ctx, &doc, overrides::Kind::NotIncome, None));
    assert_eq!(
        t.read(|ctx| overrides::get(ctx, &doc)),
        Some(overrides::Override {
            kind: overrides::Kind::NotIncome,
            comment: None
        })
    );
}

#[test]
fn a_calculator_writes_the_derived_table_of_its_module() {
    let mut t = app();
    let org = t.org("ТОВ «Тест»");
    posted_receipt(&mut t, org);

    let points: Vec<Id> = t.read(|ctx| {
        ctx.own_tables()
            .rows("SELECT v FROM drv_mown_points", own::params![], |r| {
                r.get(0)
            })
    });
    assert!(!points.is_empty() && points.iter().all(|p| *p == org));
}

#[test]
fn a_dated_table_is_not_written_in_a_closed_period() {
    let mut t = app();
    let org = t.org("ТОВ «Тест»");
    t.ok("period.lock.set", json!({"org": org, "date": "2025-01-31"}));

    let e = t
        .try_write(|ctx| losses::set(ctx, &org, 2025, Amount::from_scaled(1)))
        .unwrap_err();
    assert!(matches!(e, Error::PeriodLocked { .. }), "{e:?}");
    t.write(|ctx| losses::set(ctx, &org, 2026, Amount::from_scaled(1)));
}

/// The error of the module's own code leaves the opening unchanged.
#[test]
fn an_error_inside_the_write_comes_out_as_it_is() {
    let mut t = app();
    let e = t
        .try_write(|ctx| {
            ctx.write_rows(OVERRIDES, None, ChangeFrom::Start, |_| -> Result<()> {
                Err(Error::business("не можна"))
            })
        })
        .unwrap_err();
    assert!(
        matches!(&e, Error::Business(text) if text == "не можна"),
        "{e:?}"
    );
}

/// `sql` run by `method` is refused with a text that has `refusal`.
#[track_caller]
fn refused(t: &mut TestApp, method: &str, sql: &str, refusal: &str) {
    let e = t.err(method, json!({ "sql": sql }));
    assert!(
        e.message.contains(refusal),
        "{method}: {sql}: {}",
        e.message
    );
}

#[test]
fn a_table_of_another_module_is_refused() {
    let mut t = app();
    let reading = "читання таблиці «pri_mneighbour_data» модуля «mneighbour» з коду модуля «mown»";
    let writing = "запис у таблицю «pri_mneighbour_data» модуля «mneighbour»";

    for sql in [
        "SELECT v FROM pri_mneighbour_data",
        "SELECT 1 FROM pri_mown_losses JOIN pri_mneighbour_data ON 1 = 1",
        "SELECT (SELECT COUNT(*) FROM pri_mneighbour_data)",
    ] {
        refused(&mut t, "mown.read", sql, reading);
        refused(&mut t, "mown.readInWrite", sql, reading);
    }
    for sql in [
        "INSERT INTO pri_mneighbour_data (v) VALUES ('чуже')",
        "UPDATE pri_mneighbour_data SET v = 'чуже'",
        "DELETE FROM pri_mneighbour_data",
    ] {
        refused(&mut t, "mown.write", sql, writing);
    }
}

#[test]
fn a_table_of_the_core_is_refused() {
    let mut t = app();
    let reading = "запит таблиць модуля читає таблицю ядра «pri_core_documents»";

    // `id` alone would be read: a foreign key of `pri_mown_overrides` names it, and the lookup of
    // the parent row by SQLite is not told from a statement (`write_guard`, `referenced`).
    for sql in [
        "SELECT number FROM pri_core_documents",
        "SELECT d.number FROM pri_mown_overrides o JOIN pri_core_documents d ON d.id = o.doc_id",
    ] {
        refused(&mut t, "mown.read", sql, reading);
        refused(&mut t, "mown.readInWrite", sql, reading);
    }
    refused(
        &mut t,
        "mown.write",
        "INSERT INTO pri_mown_overrides (doc_id, kind) SELECT number, 'INCOME' FROM pri_core_documents",
        reading,
    );
    refused(
        &mut t,
        "mown.write",
        "DELETE FROM led_core_gl_entries",
        "запис у таблицю ядра «led_core_gl_entries» (DELETE) поза API запису платформи",
    );
}

#[test]
fn a_table_is_written_only_while_it_is_open() {
    let mut t = app();
    // The reading handle writes nothing, not even the table of its module.
    refused(
        &mut t,
        "mown.read",
        "DELETE FROM pri_mown_overrides RETURNING doc_id",
        "own_tables() лише читає таблиці модуля",
    );
    refused(
        &mut t,
        "mown.read",
        "PRAGMA user_version = 99",
        "own_tables() лише читає таблиці модуля",
    );
    // The opening of one table opens no other: neither a dated one nor a derived one.
    for table in ["pri_mown_losses", "drv_mown_points"] {
        refused(
            &mut t,
            "mown.write",
            &format!("DELETE FROM {table}"),
            &format!(
                "запис у таблицю модуля «{table}» (DELETE) лише через запис таблиць модуля ядром"
            ),
        );
    }
}

#[test]
fn a_damaged_row_is_an_error_that_does_not_show_the_value() {
    let t = app();
    let read = |sql: &str, one: &dyn Fn(&Row<'_>) -> Result<()>| {
        t.read(|ctx| Ok(ctx.own_tables().one(sql, own::params![], one).err()))
            .map(|e| e.to_string())
            .unwrap_or_default()
    };

    let null = read("SELECT NULL AS amount", &|r| r.get::<Amount>(0).map(drop));
    assert!(null.contains("у стовпці «amount» має бути сума"), "{null}");
    let code = read("SELECT 'секрет' AS kind", &|r| {
        r.code::<overrides::Kind>(0).map(drop)
    });
    assert!(
        code.contains("у стовпці «kind» має бути код із переліку") && !code.contains("секрет"),
        "{code}"
    );
    let none = read("SELECT 1 WHERE 1 = 0", &|_| Ok(()));
    assert!(none.contains("не дав рядка"), "{none}");
}
