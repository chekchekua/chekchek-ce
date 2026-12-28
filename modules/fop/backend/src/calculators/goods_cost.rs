//! The calculator `fop.goods_cost`: what an entrepreneur on the general system paid for goods and
//! what of them is sold and paid for by the buyer, or used ([`crate::queries::goods_cost`]).
//!
//! A change of a contract replays its rows; a change of the stock — the uses of the item and the
//! contracts of the documents that moved it since. Where a release before this one closed the
//! books ([`former_rule_through`]), the register holds nothing: `fop.goods_expense` counts that
//! part from the documents.

use std::collections::{BTreeSet, HashMap};

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::stock::{COSTING, valued_registers};
use module_sdk_ledger::typed::Ref;

use super::supplier_expense::former_rule_through;
use crate::model::status::{Timeline, org_kind};
use crate::queries::customer_deals::buyer_deal;
use crate::queries::goods_cost::{
    CostRow, Touched, every_item, opening_rows, paid_rows, sold_rows, used_rows,
};
use crate::queries::goods_movements::{Goods, recorders_of_item};
use crate::queries::method_change::{MethodChanges, has_moved};
use crate::queries::supplier_deals::supplier_deal;
use crate::registers::fop_status_marks::StatusMarkRecord;
use crate::registers::goods_cost::{GoodsCostKind, GoodsCostRecord};

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.goods_cost";

/// The calculator.
pub struct GoodsCostCalculator;

impl Calculator for GoodsCostCalculator {
    fn code(&self) -> &str {
        CALC
    }

    fn label(&self) -> Option<&str> {
        Some("Оплата й використання товарів ФОП")
    }

    fn watches(&self) -> &[&str] {
        &[SettlementRecord::CODE, StatusMarkRecord::CODE]
    }

    /// The goods: `stock` and the valued registers of the modules.
    fn watches_of_ports(&self, app: &module_sdk_ledger::App) -> Vec<&'static str> {
        valued_registers(app).iter().map(|v| v.register).collect()
    }

    fn after_if_registered(&self) -> &[&'static str] {
        &[COSTING]
    }

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[
                "accounting_policy",
                "fop.tax_status",
                module_sdk_ledger::rule_start::RULE_START,
            ],
            // The group of an item says its method of valuing the issues.
            cards: &["contract", "item", "organization"],
            posted_cards: &["currency", "fixed_asset"],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &[GoodsCostRecord::CODE],
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        if org_kind(&tx.read(), org)? == OrgKind::Legal {
            return Ok(());
        }
        let timeline = Timeline::load(&tx.read(), org)?;
        if !timeline.ever_general() {
            return delete_rows(tx, org, from, DimFilter::new());
        }
        let from = replayed_from(keys, from);
        let area = Area::of(tx, org, keys, from)?;
        area.delete(tx, org, from)?;
        let rows = area.rows(&tx.read(), org, &timeline, from)?;
        let former = former_rule_through(&tx.read(), org)?;
        let mut lines = Lines::default();
        for row in rows {
            let line = lines.next(&row);
            if row.moment < from || former.is_some_and(|last| row.moment.date <= last) {
                continue;
            }
            tx.insert_movement(
                &row.at.recorder().at(row.moment),
                &row.movement().line(line),
            )?;
        }
        Ok(())
    }
}

/// From where the rows are written anew. A tax status decides whether the rows are kept at all, so
/// its change writes the whole history: the goods of the opening balances and those paid for before
/// the status are older than it.
fn replayed_from(keys: &[DimKey], from: Moment) -> Moment {
    if keys.iter().any(|k| k.register == StatusMarkRecord::CODE) {
        // The first day of the calendar of the system: before any document.
        return Moment::start_of(Date::default());
    }
    from
}

/// The lines of the rows of one line of a document: more than the goods one line pays for or
/// issues.
const ROWS_PER_LINE: i64 = 10_000;

/// The numbers of the lines: by the line of the document's movement, apart for the rows of a
/// contract, of a use at once, of the opening balances and of a change of the method, so a replay
/// of one part gives the same numbers as a full one.
#[derive(Default)]
struct Lines(HashMap<(Id, i64), i64>);

impl Lines {
    fn next(&mut self, row: &CostRow) -> i64 {
        let part = match (row.contract, row.kind) {
            (_, GoodsCostKind::Moved) => 0,
            (Some(_), _) => 1,
            (None, GoodsCostKind::Used | GoodsCostKind::Cheaper) => 2,
            (None, GoodsCostKind::Paid) => 3,
        };
        let base = (row.at.line_no * 4 + part) * ROWS_PER_LINE;
        let used = self.0.entry((row.at.recorder_id, base)).or_insert(0);
        *used += 1;
        base + *used
    }
}

/// What the changed keys move.
#[derive(Default)]
struct Area {
    touched: Touched,
    items: BTreeSet<Id>,
}

impl Area {
    fn of(tx: &DerivedTx<'_, '_>, org: &Id, keys: &[DimKey], from: Moment) -> Result<Self> {
        let read = tx.read();
        let after = Some(MomentBound::Before(from));
        let mut area = Area::default();
        let all = keys.iter().any(|k| k.register == StatusMarkRecord::CODE);
        for key in keys {
            if key.register == SettlementRecord::CODE {
                area.touched.suppliers.extend(supplier_deal(key)?);
                area.touched.buyers.extend(buyer_deal(key)?);
            }
            for register in valued_registers(tx.app()) {
                if key.register == register.register {
                    area.items.extend(module_sdk_ledger::stored_id(
                        key.dim(register.location.len()),
                        "вимір «Номенклатура»",
                    )?);
                }
            }
        }
        if all {
            area.items = every_item(&read, org)?;
        }
        let changes = MethodChanges::of(&read, org)?;
        for item in area.items.clone() {
            // The payment for an earlier receipt goes to the item whose method changed.
            let of = Ref::new(item);
            let since = if changes.ever_averaged(item)? || has_moved(&read, org, of)? {
                None
            } else {
                after
            };
            let recorders = recorders_of_item(&read, org, of, since, None)?;
            area.touched.add(&read, &recorders)?;
        }
        area.touched.unique();
        Ok(area)
    }

    /// Deletes the rows that [`Area::rows`] writes anew and no other: a row of a contract that the
    /// keys do not name stays.
    fn delete(&self, tx: &mut DerivedTx<'_, '_>, org: &Id, from: Moment) -> Result<()> {
        let f = GoodsCostRecord::F;
        for key in &self.touched.suppliers {
            for kind in [
                GoodsCostKind::Paid,
                GoodsCostKind::Cheaper,
                GoodsCostKind::Moved,
            ] {
                let of = DimFilter::new()
                    .dim(f.kind, &kind)
                    .dim_opt(f.contract, Some(&key.contract));
                delete_rows(tx, org, from, of)?;
            }
        }
        for key in &self.touched.buyers {
            let of = DimFilter::new()
                .dim(f.kind, &GoodsCostKind::Used)
                .dim_opt(f.contract, Some(&key.contract));
            delete_rows(tx, org, from, of)?;
        }
        for item in &self.items {
            let of = DimFilter::new()
                .dim(f.kind, &GoodsCostKind::Used)
                .eq(f.item.name(), item)
                .is_null(f.contract.name());
            delete_rows(tx, org, from, of)?;
        }
        for kind in [GoodsCostKind::Paid, GoodsCostKind::Moved] {
            let opening = DimFilter::new()
                .dim(f.kind, &kind)
                .is_null(f.contract.name());
            delete_rows(tx, org, from, opening)?;
        }
        Ok(())
    }

    fn rows(
        &self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        timeline: &Timeline,
        from: Moment,
    ) -> Result<Vec<CostRow>> {
        let mut goods = Goods::of(ctx, org);
        let mut out = Vec::new();
        for key in &self.touched.suppliers {
            out.extend(paid_rows(ctx, org, *key, &mut goods)?);
        }
        for key in &self.touched.buyers {
            out.extend(sold_rows(ctx, org, timeline, *key, &mut goods)?);
        }
        for item in &self.items {
            let recorders = recorders_of_item(
                ctx,
                org,
                Ref::new(*item),
                Some(MomentBound::Before(from)),
                None,
            )?;
            out.extend(used_rows(ctx, timeline, *item, &recorders, &mut goods)?);
        }
        out.extend(opening_rows(ctx, org)?);
        Ok(out)
    }
}

fn delete_rows(tx: &mut DerivedTx<'_, '_>, org: &Id, from: Moment, of: DimFilter) -> Result<()> {
    let q = MovementQuery::new(GoodsCostRecord::CODE, *org)
        .filter(of)
        .after(MomentBound::Before(from))
        .source(CALC);
    for m in tx.movements(&q)? {
        tx.delete_movements(&m.recorder_id, Some(m.line_no))?;
    }
    Ok(())
}
