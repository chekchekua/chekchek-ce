//! A module's access to its own tables with the types of the contract: SQL text, parameters that
//! are values ([`ToValue`]) and a row read by type ([`Row::get`]). No type of the database driver
//! appears here, so the same call can cross the border of a sandboxed module: text and values go
//! in, values come back.
//!
//! * **Reads**: `rows`, `first`, `one` and `exists` of
//!   [`own_tables()`](crate::BoundedReads::own_tables) and
//!   [`own_tables_of(org)`](crate::BoundedReads::own_tables_of).
//! * **Writes**: [`WriteCtx::write_rows`], [`WriteCtx::write_rows_of`], [`WriteCtx::keep_rows_of`]
//!   and [`DerivedTx::write_derived_rows`], whose [`Writer`] also reads.
//!
//! Every statement goes through the statements that check it already ([`OwnTables`], [`OrgTables`],
//! [`OwnConn`]): the guard of the tables refuses a table of the core or of another module, a read
//! handle prepares no statement that writes, and a write applies the period lock and leaves its
//! mark.
//!
//! ```ignore
//! let entered: Option<Amount> = ctx.own_tables().first(
//!     "SELECT amount FROM pri_closing_tax_losses WHERE org_id = ?1 AND year = ?2",
//!     own::params![org, year],
//!     |r| r.get(0),
//! )?;
//! ```

mod value;

use std::ops::ControlFlow;

use kernel::Id;
use rusqlite::params_from_iter;

pub use value::{FromValue, OtherType, ToValue, Value};

pub use crate::__own_params as params;
use crate::codes::CodeEnum;
use crate::ctx::WriteCtx;
use crate::document::Document;
use crate::error::{Error, Result};
use crate::platform::document::posting::{OrgTables, OwnTables, PostingReads};
use crate::platform::ledger::derived::DerivedTx;
use crate::platform::ledger::writer::{ChangeFrom, OwnConn};
use crate::platform::queries;
use crate::platform::storage::Table;

/// The parameters `?1`, `?2`, … of a statement, in order: `own::params![org, year]`.
#[doc(hidden)]
#[macro_export]
macro_rules! __own_params {
    ($($value:expr),* $(,)?) => {
        &[$(&$value as &dyn $crate::storage::own::ToValue),*] as &[&dyn $crate::storage::own::ToValue]
    };
}

/// The parameters of a statement by position ([`params!`]).
type Positional<'p> = &'p [&'p dyn ToValue];

/// The parameters of a statement by name, but `:org`: `&[(":year", &year)]`.
type Named<'p> = &'p [(&'p str, &'p dyn ToValue)];

/// A row of a query. Its columns are read by their number in the query, from 0.
pub struct Row<'r> {
    row: &'r rusqlite::Row<'r>,
}

impl Row<'_> {
    /// The value of a column. A value that is not a `T` (`NULL` too, unless `T` is an `Option`)
    /// means a damaged row and is an error, never a default.
    pub fn get<T: FromValue>(&self, column: usize) -> Result<T> {
        Value::of_column(self.row.get_ref(column)?)
            .and_then(T::from_value)
            .map_err(|OtherType| self.damaged(column, T::WHAT))
    }

    /// The value of a list of codes stored in a column. A code not on the list is an error.
    pub fn code<T: CodeEnum>(&self, column: usize) -> Result<T> {
        let code: String = self.get(column)?;
        T::parse(&code).ok_or_else(|| self.damaged(column, "код із переліку"))
    }

    /// The error of a value that is not `what`. It names the column but not the value: the text
    /// reaches a log and a bug report, and the value may be the accountant's data.
    fn damaged(&self, column: usize, what: &str) -> Error {
        match self.row.as_ref().column_name(column) {
            Ok(name) => Error::internal(format!(
                "пошкоджений рядок таблиці модуля: у стовпці «{name}» має бути {what}"
            )),
            Err(e) => e.into(),
        }
    }
}

/// The queries of a handle over `each`, which gives the rows of a statement one by one.
macro_rules! queries {
    ($handle:ty, $params:ident) => {
        impl $handle {
            /// Every row of the query, read by `read`.
            pub fn rows<T>(
                &self,
                sql: &str,
                params: $params<'_>,
                mut read: impl FnMut(&Row<'_>) -> Result<T>,
            ) -> Result<Vec<T>> {
                let mut out = Vec::new();
                self.each(sql, params, |row| {
                    out.push(read(row)?);
                    Ok(ControlFlow::Continue(()))
                })?;
                Ok(out)
            }

            /// The first row of the query, read by `read`; `None` if there is no row.
            pub fn first<T>(
                &self,
                sql: &str,
                params: $params<'_>,
                mut read: impl FnMut(&Row<'_>) -> Result<T>,
            ) -> Result<Option<T>> {
                let mut out = None;
                self.each(sql, params, |row| {
                    out = Some(read(row)?);
                    Ok(ControlFlow::Break(()))
                })?;
                Ok(out)
            }

            /// The row of a query that always has one (`SELECT COUNT(*) …`); no row is an error.
            pub fn one<T>(
                &self,
                sql: &str,
                params: $params<'_>,
                read: impl FnMut(&Row<'_>) -> Result<T>,
            ) -> Result<T> {
                self.first(sql, params, read)?.ok_or_else(|| {
                    Error::internal(format!("запит таблиць модуля не дав рядка: {sql}"))
                })
            }

            /// Whether the query has a row.
            pub fn exists(&self, sql: &str, params: $params<'_>) -> Result<bool> {
                Ok(self.first(sql, params, |_| Ok(()))?.is_some())
            }
        }
    };
}

queries!(OwnTables<'_>, Positional);
queries!(OrgTables<'_>, Named);
queries!(Writer<'_>, Positional);

impl OwnTables<'_> {
    fn each(
        &self,
        sql: &str,
        params: Positional<'_>,
        mut row: impl FnMut(&Row<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<()> {
        let values = values(params)?;
        let mut stmt = self.prepare_cached(sql)?;

        until_break(stmt.query_map(params_from_iter(&values), |r| Ok(row(&Row { row: r })))?)
    }
}

impl OrgTables<'_> {
    fn each(
        &self,
        sql: &str,
        params: Named<'_>,
        mut row: impl FnMut(&Row<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<()> {
        let values = named_values(params)?;
        let mut stmt = self.prepare_cached(sql)?;

        until_break(stmt.query_map(&bound(&values), |r| Ok(row(&Row { row: r })))?)
    }
}

/// The statements that write the module's own table while it is open ([`WriteCtx::write_rows`]).
pub struct Writer<'c> {
    conn: &'c OwnConn<'c>,
}

impl Writer<'_> {
    /// Runs a statement that writes. Returns the number of rows it changed.
    pub fn execute(&self, sql: &str, params: Positional<'_>) -> Result<usize> {
        let values = values(params)?;

        Ok(self.conn.execute(sql, params_from_iter(&values))?)
    }

    fn each(
        &self,
        sql: &str,
        params: Positional<'_>,
        mut row: impl FnMut(&Row<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<()> {
        let values = values(params)?;
        let mut stmt = self.conn.prepare(sql)?;

        until_break(stmt.query_map(params_from_iter(&values), |r| Ok(row(&Row { row: r })))?)
    }
}

impl WriteCtx<'_> {
    /// [`WriteCtx::write_own`] with the types of the contract: the rows of `table` for the
    /// organization `org`, from the date `from`.
    pub fn write_rows<R>(
        &mut self,
        table: Table,
        org: Option<&Id>,
        from: ChangeFrom,
        f: impl FnOnce(&Writer<'_>) -> Result<R>,
    ) -> Result<R> {
        through_writer(f, |write| self.write_own(table, org, from, write))
    }

    /// [`WriteCtx::write_own_of`] with the types of the contract: the rows of the document `doc`.
    pub fn write_rows_of<R>(
        &mut self,
        table: Table,
        doc: &Document,
        from: ChangeFrom,
        f: impl FnOnce(&Writer<'_>) -> Result<R>,
    ) -> Result<R> {
        through_writer(f, |write| self.write_own_of(table, doc, from, write))
    }

    /// [`WriteCtx::keep_own_of`] with the types of the contract: a state of the document `doc`
    /// that no reader across the documents sees.
    pub fn keep_rows_of<R>(
        &mut self,
        table: Table,
        doc: &Document,
        from: ChangeFrom,
        f: impl FnOnce(&Writer<'_>) -> Result<R>,
    ) -> Result<R> {
        through_writer(f, |write| self.keep_own_of(table, doc, from, write))
    }
}

impl DerivedTx<'_, '_> {
    /// [`DerivedTx::write_own_derived`] with the types of the contract: the rows of a derived
    /// table of the calculator's own module.
    pub fn write_derived_rows<R>(
        &mut self,
        table: Table,
        f: impl FnOnce(&Writer<'_>) -> Result<R>,
    ) -> Result<R> {
        through_writer(f, |write| self.write_own_derived(table, write))
    }
}

/// Writes the rows of a query over the module's own tables for the organization `org` to `sink`,
/// as an input of the fingerprint of a closing
/// ([`feed_own_rows`](crate::platform::queries::feed_own_rows)).
pub fn feed_rows(
    reads: &dyn PostingReads,
    org: &Id,
    section: &str,
    sql: &str,
    params: Named<'_>,
    sink: &mut dyn FnMut(&[u8]),
) -> Result<()> {
    let values = named_values(params)?;

    queries::feed_own_rows(reads, org, section, sql, &bound(&values), sink)
}

/// Runs `f` inside `open`, an opening of the core whose closure fails with an error of the driver.
/// The error of `f` leaves the opening the way an error of the driver does (nothing is marked), and
/// comes out unchanged.
fn through_writer<R>(
    f: impl FnOnce(&Writer<'_>) -> Result<R>,
    open: impl FnOnce(&mut dyn FnMut(&OwnConn<'_>) -> rusqlite::Result<R>) -> Result<R>,
) -> Result<R> {
    let mut f = Some(f);
    let mut failure = None;

    let out = open(&mut |conn| {
        let run = f.take().ok_or(rusqlite::Error::InvalidQuery)?;
        run(&Writer { conn }).map_err(|e| {
            failure = Some(e);
            rusqlite::Error::InvalidQuery
        })
    });

    match failure {
        Some(e) => Err(e),
        None => out,
    }
}

/// Reads the rows until one of them breaks or fails. The statement stops there.
fn until_break(
    rows: impl Iterator<Item = rusqlite::Result<Result<ControlFlow<()>>>>,
) -> Result<()> {
    for flow in rows {
        if flow??.is_break() {
            break;
        }
    }
    Ok(())
}

fn values<'p>(params: Positional<'p>) -> Result<Vec<Value<'p>>> {
    params.iter().map(|p| p.to_value()).collect()
}

fn named_values<'p>(params: Named<'p>) -> Result<Vec<(&'p str, Value<'p>)>> {
    params
        .iter()
        .map(|(name, p)| Ok((*name, p.to_value()?)))
        .collect()
}

fn bound<'v>(values: &'v [(&'v str, Value<'v>)]) -> Vec<(&'v str, &'v dyn rusqlite::ToSql)> {
    values
        .iter()
        .map(|(name, v)| -> (&'v str, &'v dyn rusqlite::ToSql) { (*name, v) })
        .collect()
}
