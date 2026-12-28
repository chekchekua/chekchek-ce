//! «Інші тимчасові різниці»: the deferred tax of the differences that the program does not compute,
//! as amounts of the asset (17) and of the liability (54) on 31 December. The accountant enters them
//! before the year is closed, and the step `closing.deferred_tax` adds them to its own amounts: the
//! balance sheet shows the sum of all the temporary differences (НП(С)БО 17 п. 3, 7, 8).
//!
//! The amounts of a year stay in force in the next years until others are entered: a difference that
//! is not reversed exists on the next balance date too. An amount can be negative: a part of the
//! program's amount that will never reduce the tax (a reserve for a debt without the signs of ПКУ
//! пп. 14.1.11).

use module_sdk_ledger::audit::AuditEntity;
use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;
use serde::Serialize;

use crate::closing::applies_deferred_tax;
use crate::model::schema::OTHER_TAX_DIFFERENCES;
use crate::queries::tax_losses::december_closed;

/// The amounts in force on 31 December of a year.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherDifferences {
    /// The asset of the other differences (17).
    pub asset: Amount,
    /// The liability of the other differences (54).
    pub liability: Amount,
    pub note: String,
    /// The year whose closing they were entered for; `None` if nothing is entered.
    pub entered_year: Option<i32>,
}

impl OtherDifferences {
    /// The amounts entered for `year` or, without them, for the last year before it.
    pub fn of(ctx: &ReadCtx<'_>, org: &Id, year: i32) -> Result<Self> {
        let entered = ctx.own_tables().first(
            "SELECT asset, liability, note, year FROM pri_closing_other_tax_differences
             WHERE org_id = ?1 AND year <= ?2 ORDER BY year DESC LIMIT 1",
            own::params![org, year],
            |r| {
                Ok(OtherDifferences {
                    asset: r.get(0)?,
                    liability: r.get(1)?,
                    note: r.get(2)?,
                    entered_year: Some(r.get(3)?),
                })
            },
        )?;
        Ok(match entered {
            Some(entered) => entered,
            None => Self::none(),
        })
    }

    /// Nothing is entered through the year: there are no other differences.
    fn none() -> Self {
        OtherDifferences {
            asset: Amount::ZERO,
            liability: Amount::ZERO,
            note: String::new(),
            entered_year: None,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.asset.is_zero() && self.liability.is_zero()
    }
}

/// The state for a year (`profitTax.otherDifferences.get`).
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "ClosingOtherTaxDifferencesState")]
#[serde(rename_all = "camelCase")]
pub struct OtherDifferencesState {
    pub org: Id,
    pub year: i32,
    /// The deferred tax is recognized for the year: the full statements and the general system.
    pub applies: bool,
    /// The amount of the asset (17) in force on 31 December.
    pub asset: Amount,
    /// The amount of the liability (54) in force on 31 December.
    pub liability: Amount,
    pub note: String,
    /// The year the amounts were entered for: earlier than `year` when they are carried forward.
    pub entered_year: Option<i32>,
    /// December of the year is not closed, so the amounts can be entered.
    pub editable: bool,
}

pub fn other_differences_state(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: i32,
) -> Result<OtherDifferencesState> {
    let last_day = balance_date(year)?;
    let current = OtherDifferences::of(ctx, org, year)?;
    Ok(OtherDifferencesState {
        org: *org,
        year,
        applies: applies_deferred_tax(ctx, org, last_day)?,
        asset: current.asset,
        liability: current.liability,
        note: current.note,
        entered_year: current.entered_year,
        editable: !december_closed(ctx, org, year)?,
    })
}

/// Enters the amounts for 31 December of `year`. Zeros end the amounts carried from an earlier year.
pub fn set_other_differences(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    year: i32,
    asset: Amount,
    liability: Amount,
    note: Option<&str>,
) -> Result<OtherDifferencesEntered> {
    let last_day = balance_date(year)?;
    if december_closed(&ctx.read(), org, year)? {
        return Err(Error::business(format!(
            "Грудень {year} року закрито: інші тимчасові різниці на 31.12.{year} уже в залишках рахунків 17 і 54. Щоб змінити їх, відкрийте грудень {year} року («Закриття періоду»), запишіть суми й закрийте його знову"
        )));
    }

    let has_amounts = !asset.is_zero() || !liability.is_zero();
    let note = match note {
        Some(note) if !note.is_empty() => note,
        _ if has_amounts => {
            return Err(Error::field(
                "note",
                "Напишіть, за якими різницями ці суми: програма їх не рахує",
            ));
        }
        // Zeros need no explanation.
        _ => "",
    };

    let updated_at = ctx.stamp().to_string();
    ctx.write_rows(
        OTHER_TAX_DIFFERENCES,
        Some(org),
        ChangeFrom::Date(last_day),
        |table| {
            table.execute(
                "INSERT INTO pri_closing_other_tax_differences(org_id, year, asset, liability, note, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(org_id, year) DO UPDATE SET asset = excluded.asset,
                   liability = excluded.liability, note = excluded.note,
                   updated_at = excluded.updated_at",
                own::params![org, year, asset, liability, note, updated_at],
            )
        },
    )?;
    ctx.notify(AuditEntity::Closing, org, "CHANGED");

    Ok(OtherDifferencesEntered {
        org: *org,
        year: i64::from(year),
        asset,
        liability,
    })
}

/// 31 December of `year`, the annual balance date (НП(С)БО 17 п. 15).
fn balance_date(year: i32) -> Result<Date> {
    let december = Period::new(year, 12).map_err(|e| Error::field("year", e.to_string()))?;
    Ok(december.last_day())
}

module_sdk_ledger::receipt! {
    /// What `profitTax.otherDifferences.set` wrote for 31 December of `year`. The state for the
    /// year is computed: the client reads it again with `profitTax.otherDifferences.get`.
    #[derive(PartialEq, schemars::JsonSchema)]
    #[schemars(rename = "ClosingOtherTaxDifferencesEntered")]
    pub struct OtherDifferencesEntered {
        pub org: Id,
        pub year: i64,
        pub asset: Amount,
        pub liability: Amount,
    }
}
