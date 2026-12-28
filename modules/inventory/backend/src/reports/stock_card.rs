//! «Картка складського обліку» (`inventory.stock_card`): the movements of the period with a running
//! balance, drill-down to the document.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{Item, Warehouse};
use module_sdk_ledger::fields::value;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::{period_subtitle, std_params};
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, TypedRow,
};

use super::{stock_filter, stock_item_param};

/// Code of the report.
pub const STOCK_CARD: &str = "inventory.stock_card";

/// Label of the [`module_sdk_ledger::stock::STORNO`] mark of a movement, used in the error for a
/// damaged one.
const STORNO_LABEL: &str = "Червоне сторно собівартості";

/// «Картка складського обліку».
pub struct StockCard;

/// Card parameters: the period, the warehouse and the item (blank means all).
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct StockCardParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Склад")]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(label = "Номенклатура", meta = stock_item_param)]
    pub item: Option<Ref<Item>>,
}

/// Builds the card parameters for a warehouse and an item over a period (for a drill-down or a link
/// from a closing diagnostic): the organization and the period, plus the warehouse and the item if
/// given.
pub fn card_params(
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    warehouse: Option<Ref<Warehouse>>,
    item: Option<Ref<Item>>,
) -> Value {
    let f = StockCardParams::F;
    let mut extra = Row::new();
    extra.write_opt(f.warehouse, warehouse);
    extra.write_opt(f.item, item);
    std_params(org, from, to, Value::Object(extra))
}

/// Builds the drill-down to the card of `item` in `warehouse` (values of the dimensions of `stock`)
/// over a period: the card that reports of other modules open (`stock::StockCardExt`).
pub(crate) fn card_drill(
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    warehouse: &str,
    item: &str,
) -> Drill {
    let f = StockCardParams::F;
    let mut extra = Row::new();
    extra.insert(
        f.warehouse.name().to_string(),
        Value::String(warehouse.to_string()),
    );
    extra.insert(f.item.name().to_string(), Value::String(item.to_string()));
    Drill::report(STOCK_CARD, std_params(org, from, to, Value::Object(extra)))
}

/// The columns of the card (М-12): the date, the document, the warehouse and the item (when the
/// parameters do not fix them), the receipt, the issue and the remainder after each movement.
// The structure only defines the columns. Rows are built cell by cell: in a movement row the
// warehouse and item cells come after the balance, the order of the stored reports.
#[derive(TypedReportRow)]
struct CardColumns {
    #[column(label = "Дата")]
    date: NaiveDate,
    #[column(label = "Документ")]
    document: String,
    #[column(label = "Склад")]
    warehouse: String,
    #[column(label = "Номенклатура")]
    item: String,
    #[column(label = "Надходження, к-сть")]
    in_qty: Qty,
    #[column(label = "Надходження, сума")]
    in_amount: Amount,
    #[column(label = "Витрата, к-сть")]
    out_qty: Qty,
    #[column(label = "Витрата, сума")]
    out_amount: Amount,
    /// The remainder after each movement (М-12 «Залишок»): a state, shown at zero too.
    #[column(label = "Залишок, к-сть", state)]
    bal_qty: Qty,
    #[column(label = "Залишок, сума", state)]
    bal_amount: Amount,
}

/// The receipts and the issues of a line of the card, or of the whole period.
#[derive(Default)]
struct CardLine {
    in_qty: Qty,
    in_amount: Amount,
    out_qty: Qty,
    out_amount: Amount,
}

impl CardLine {
    /// Adds a movement of the register `stock`. A red storno of the cost (a correction of an issue
    /// by a cheaper receipt) is a negative issue (or a negative receipt), as in the turnovers of the
    /// stock account, not a movement the other way.
    fn add_movement(&mut self, m: &StoredMovement) -> Result<()> {
        let s = StockRecord::F;
        let (qty, amount) = (m.row.qty(s.qty.name())?, m.row.amount(s.amount.name())?);
        let storno = value::boolean(
            module_sdk_ledger::stock::STORNO,
            STORNO_LABEL,
            m.attrs
                .as_ref()
                .and_then(|x| x.get(module_sdk_ledger::stock::STORNO)),
        )? == Some(true);
        match (m.sign > 0, storno) {
            (true, false) => {
                self.in_qty += qty;
                self.in_amount += amount;
            }
            (false, false) => {
                self.out_qty += qty;
                self.out_amount += amount;
            }
            (true, true) => self.out_amount -= amount,
            (false, true) => self.in_amount -= amount,
        }
        Ok(())
    }

    fn add(&mut self, line: &CardLine) {
        self.in_qty += line.in_qty;
        self.in_amount += line.in_amount;
        self.out_qty += line.out_qty;
        self.out_amount += line.out_amount;
    }

    /// The cells of the receipts and the issues in a row.
    fn write(&self, row: ReportRow) -> ReportRow {
        let c = CardColumns::F;
        row.qty(c.in_qty.name(), self.in_qty)
            .amount(c.in_amount.name(), self.in_amount)
            .qty(c.out_qty.name(), self.out_qty)
            .amount(c.out_amount.name(), self.out_amount)
    }
}

/// The remainder after the movements of the card so far.
struct RunningBalance {
    qty: Qty,
    amount: Amount,
}

impl RunningBalance {
    fn add(&mut self, line: &CardLine) {
        self.qty += line.in_qty - line.out_qty;
        self.amount += line.in_amount - line.out_amount;
    }

    /// The cells of the remainder in a row.
    fn write(&self, row: ReportRow) -> ReportRow {
        let c = CardColumns::F;
        row.state_qty(c.bal_qty.name(), self.qty)
            .state(c.bal_amount.name(), self.amount)
    }
}

/// A line of the card: a document at a moment on a warehouse and an item (the values of the
/// dimensions of `stock`), in timeline order.
type LineKey = (Moment, Id, String, String);

fn card_lines(movements: Vec<StoredMovement>) -> Result<BTreeMap<LineKey, CardLine>> {
    let s = StockRecord::F;
    let mut lines: BTreeMap<LineKey, CardLine> = BTreeMap::new();
    for m in movements {
        // saturate: the stock register always writes the warehouse
        let warehouse = m.row.dim(s.warehouse.name()).unwrap_or_default();
        // saturate: the stock register always writes the item
        let item = m.row.dim(s.item.name()).unwrap_or_default();
        let key = (
            m.moment,
            m.recorder_id,
            warehouse.to_string(),
            item.to_string(),
        );
        lines.entry(key).or_default().add_movement(&m)?;
    }
    Ok(lines)
}

impl Report for StockCard {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(STOCK_CARD, "Картка складського обліку")
            .params(StockCardParams::field_metas())
            // Chronological with the balance after each movement: rows are not sorted.
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StockCardParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let (warehouse, item) = (p.warehouse, p.item);
        let filter = stock_filter(warehouse, item);
        let names = ctx.names();
        let start = MomentBound::start_of_day(from);
        let opening = ctx.balance_total(StockRecord::CODE, &org, start, &filter)?;
        let movements = ctx.movements(
            &MovementQuery::new(StockRecord::CODE, org)
                .filter(filter)
                .after(start)
                .through(MomentBound::end_of_day(to)),
        )?;
        let lines = card_lines(movements)?;

        let mut subtitle = period_subtitle(from, to);
        for id in [warehouse.map(|w| w.id()), item.map(|i| i.id())]
            .into_iter()
            .flatten()
        {
            subtitle.push_str(", ");
            subtitle.push_str(&names.get(&id.to_string()));
        }
        let c = CardColumns::F;
        // The warehouse and the item are columns only when the parameters do not fix them.
        let columns: Vec<Column> = CardColumns::columns()
            .into_iter()
            .filter(|col| {
                (col.key != c.warehouse.name() || warehouse.is_none())
                    && (col.key != c.item.name() || item.is_none())
            })
            .collect();
        let mut result = ReportResult::new("Картка складського обліку", subtitle, columns);

        let mut remainder = RunningBalance {
            qty: opening.qty(StockRecord::F.qty.name())?,
            amount: opening.amount(StockRecord::F.amount.name())?,
        };
        result.rows.push(
            remainder.write(
                ReportRow::new(0)
                    .style(RowStyle::Group)
                    .cell(c.document.name(), "Залишок на початок періоду"),
            ),
        );
        let mut total = CardLine::default();
        for ((moment, recorder, wh, it), line) in lines {
            remainder.add(&line);
            total.add(&line);
            let mut row = document_row(ctx, moment, recorder, &line, &remainder)?;
            if warehouse.is_none() {
                row = row.cell(c.warehouse.name(), names.get(&wh));
            }
            if item.is_none() {
                row = row.cell(c.item.name(), names.get(&it));
            }
            result.rows.push(row);
        }
        let closing = ReportRow::new(0)
            .style(RowStyle::Total)
            .cell(c.document.name(), "Залишок на кінець періоду");
        result.rows.push(remainder.write(total.write(closing)));

        let t = &mut result.totals;
        t.write(c.in_qty, total.in_qty);
        t.write(c.in_amount, total.in_amount);
        t.write(c.out_qty, total.out_qty);
        t.write(c.out_amount, total.out_amount);
        t.write(c.bal_qty, remainder.qty);
        t.write(c.bal_amount, remainder.amount);
        Ok(result)
    }
}

/// The row of a document: its receipts and issues (each opens the document) and the remainder after
/// it.
fn document_row(
    ctx: &ReadCtx<'_>,
    moment: Moment,
    recorder: Id,
    line: &CardLine,
    remainder: &RunningBalance,
) -> Result<ReportRow> {
    let c = CardColumns::F;
    let title = ctx
        .document_title(&recorder)?
        .unwrap_or_else(|| recorder.to_string());
    let row = ReportRow::new(0)
        .cell(c.date.name(), moment.date)
        .cell(c.document.name(), title);
    Ok(remainder.write(line.write(row)).drill_row(
        c.document.name(),
        &[
            c.in_qty.name(),
            c.in_amount.name(),
            c.out_qty.name(),
            c.out_amount.name(),
        ],
        &Drill::document(recorder),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drill_of_other_modules_is_the_card_of_the_warehouse_and_the_item() {
        let (org, wh, item) = (Id::new(), Id::new(), Id::new());
        let (from, to) = (
            NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        );
        // A drill from another module passes the card the same parameters as the drill-downs of
        // this module (`inventory.stock_balance`): the period, the warehouse and the item.
        assert_eq!(
            card_drill(&org, from, to, &wh.to_string(), &item.to_string()),
            Drill::report(
                STOCK_CARD,
                card_params(&org, from, to, Some(Ref::new(wh)), Some(Ref::new(item)))
            )
        );
    }
}
