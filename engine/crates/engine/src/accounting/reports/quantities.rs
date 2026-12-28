//! «Кількість» of the ОСВ: the opening quantity, the turnovers and the closing quantity of the
//! accounts that keep quantities (Інструкція № 291, загальні положення: «кількісно-сумову …
//! інформацію про наявність і рух» on the accounts of class 2).
//!
//! Quantities add up only in one unit: a row whose items are measured in different units (the
//! account 281 with pieces and kilograms) shows none, and the totals of the report have none.

use std::cell::RefCell;
use std::collections::BTreeMap;

use kernel::{Id, MomentBound, Qty};

use super::columns::{self as col, Cells};
use super::{Column, ReportRow};
use crate::accounting::catalogs::ItemData;
use crate::accounts::Chart;
use crate::ctx::ReadCtx;
use crate::document::stored_id;
use crate::error::Result;
use crate::gl::AccountQuery;
use crate::kinds::Item;
use crate::typed::{Kind, TypedRow};

type Subs = [Option<String>; 3];

/// The quantities of a row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct QtySaldo {
    open: Qty,
    turn_dr: Qty,
    turn_cr: Qty,
    close: Qty,
}

impl QtySaldo {
    fn is_zero(&self) -> bool {
        *self == QtySaldo::default()
    }

    fn add(&mut self, o: &QtySaldo) {
        self.open += o.open;
        self.turn_dr += o.turn_dr;
        self.turn_cr += o.turn_cr;
        self.close += o.close;
    }
}

/// The quantities of the quantitative accounts by the full subconto, with the unit of the item.
#[derive(Default)]
pub(super) struct Quantities {
    rows: BTreeMap<(String, Subs), (QtySaldo, Option<Id>)>,
}

/// The quantities of the rows of one level of the report, by the unit.
pub(super) type ByUnit = BTreeMap<Option<Id>, QtySaldo>;
pub(super) type LevelQuantities = BTreeMap<(String, Subs), ByUnit>;

impl Quantities {
    /// Reads the quantities of the accounts of `q` for the dates `from..=to`.
    pub(super) fn read(
        ctx: &ReadCtx<'_>,
        org: &Id,
        q: &AccountQuery,
        (from, to): (kernel::Date, kernel::Date),
        chart: &Chart,
    ) -> Result<Self> {
        let full = |account: &str, sub: &Subs| {
            let quantitative = chart.get(account).is_some_and(|a| a.quantitative);
            quantitative.then(|| sub.clone())
        };
        let mut sums: BTreeMap<(String, Subs), QtySaldo> = BTreeMap::new();
        for r in ctx.account_balance_by(org, q, MomentBound::start_of_day(from), chart, &full)? {
            sums.entry((r.account, r.sub)).or_default().open += r.qty;
        }
        for r in ctx.account_turnovers_by(org, q, from, to, chart, &full)? {
            let s = sums.entry((r.account, r.sub)).or_default();
            s.turn_dr += r.qty_dr;
            s.turn_cr += r.qty_cr;
        }
        for r in ctx.account_balance_by(org, q, MomentBound::end_of_day(to), chart, &full)? {
            sums.entry((r.account, r.sub)).or_default().close += r.qty;
        }
        let units = Units::new(ctx);
        let mut rows = BTreeMap::new();
        for ((account, sub), s) in sums {
            if s.is_zero() {
                continue;
            }
            let item = chart
                .get(&account)
                .and_then(|a| a.subconto_index(Item::CODE))
                .and_then(|i| sub[i].clone());
            let unit = match item {
                Some(item) => units.of(&item)?,
                None => None,
            };
            rows.insert((account, sub), (s, unit));
        }
        Ok(Quantities { rows })
    }

    /// The quantities by the key of a level of the report; `None` leaves the account out.
    pub(super) fn level(&self, key: impl Fn(&str, &Subs) -> Option<Subs>) -> LevelQuantities {
        let mut out = LevelQuantities::new();
        for ((account, sub), (s, unit)) in &self.rows {
            if let Some(group) = key(account, sub) {
                out.entry((account.clone(), group))
                    .or_default()
                    .entry(*unit)
                    .or_default()
                    .add(s);
            }
        }
        out
    }
}

/// The units of the items, each card read once.
struct Units<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    known: RefCell<BTreeMap<String, Option<Id>>>,
}

impl<'a, 'c> Units<'a, 'c> {
    fn new(ctx: &'a ReadCtx<'c>) -> Self {
        Units {
            ctx,
            known: RefCell::default(),
        }
    }

    fn of(&self, item: &str) -> Result<Option<Id>> {
        if let Some(unit) = self.known.borrow().get(item) {
            return Ok(*unit);
        }
        let card = match stored_id(Some(item), "аналітика «Номенклатура»")? {
            Some(id) => self.ctx.catalog_item_opt(&id)?,
            None => None,
        };
        let unit = match card {
            Some(card) => card.data.read(ItemData::F.unit)?.map(|u| u.id()),
            None => None,
        };
        self.known.borrow_mut().insert(item.to_string(), unit);
        Ok(unit)
    }
}

/// «Од.» and the quantities, before the columns in hryvnias.
pub(super) fn columns() -> [Column; 5] {
    [
        col::UNIT.column("Од."),
        col::OPEN_QTY.column("Кількість на початок"),
        col::TURN_QTY_DR.column("Кількість, обороти Дт"),
        col::TURN_QTY_CR.column("Кількість, обороти Кт"),
        col::CLOSE_QTY.column("Кількість на кінець"),
    ]
}

/// Adds the quantities to a row (`None`: the row keeps none). With `flow`, the turnovers only.
pub(super) fn with_quantities(
    ctx: &ReadCtx<'_>,
    row: ReportRow,
    of: Option<&ByUnit>,
    flow: bool,
) -> Result<ReportRow> {
    let Some((unit, s)) = of.filter(|m| m.len() == 1).and_then(|m| m.iter().next()) else {
        return Ok(row);
    };
    let row = match unit {
        Some(unit) => row.text(&col::UNIT, ctx.repr(&unit.to_string())?),
        None => row,
    };
    let row = row
        .quantity(&col::TURN_QTY_DR, s.turn_dr)
        .quantity(&col::TURN_QTY_CR, s.turn_cr);
    Ok(match flow {
        true => row,
        false => row
            .quantity(&col::OPEN_QTY, s.open)
            .quantity(&col::CLOSE_QTY, s.close),
    })
}
