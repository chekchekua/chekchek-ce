//! «Картка обліку МШП в експлуатації» (`inventory.low_value_card`): what a responsible person
//! received and gave back in the period, by item and place, with the balance after each document
//! (НП(С)БО 9 п. 23: the record is kept through the whole time of use).

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::{Division, Item};
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{PeriodParams, period_subtitle, std_params};
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, TypedRow,
};

use crate::documents::low_value::low_value_item;
use crate::registers::LowValueRecord;

/// Code of the report.
pub const LOW_VALUE_CARD: &str = "inventory.low_value_card";

const TITLE: &str = "Картка обліку МШП в експлуатації";

/// The parameters of the card.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct LowValueCardParams {
    #[field(flatten)]
    pub period: PeriodParams,
    /// Whoever the items are recorded for, a dismissed employee too: the report shows what they
    /// still have.
    #[field(label = "Відповідальна особа")]
    pub responsible: Ref<Employee>,
    #[field(label = "Місце експлуатації")]
    pub division: Option<Ref<Division>>,
    #[field(label = "Номенклатура", meta = low_value_item)]
    pub item: Option<Ref<Item>>,
}

/// The parameters of the card of a person over a period (the drill-down of the statement).
pub(super) fn card_params(
    org: &Id,
    (from, to): (Date, Date),
    responsible: Ref<Employee>,
    division: Option<Ref<Division>>,
    item: Option<Ref<Item>>,
) -> Value {
    let f = LowValueCardParams::F;
    let mut extra = Row::new();
    extra.write(f.responsible, responsible);
    extra.write_opt(f.division, division);
    extra.write_opt(f.item, item);
    std_params(org, from, to, Value::Object(extra))
}

/// The columns of the card.
// Rows are built cell by cell: the structure only defines the columns.
#[derive(TypedReportRow)]
struct CardColumns {
    #[column(label = "Дата")]
    date: Date,
    #[column(label = "Предмет, документ")]
    document: String,
    #[column(label = "Одержано")]
    in_qty: Qty,
    #[column(label = "Передано, списано")]
    out_qty: Qty,
    #[column(label = "Залишок", state)]
    bal_qty: Qty,
}

/// The received, given and remaining quantities of a line, an item or the whole card.
#[derive(Default, Clone, Copy)]
struct Turnover {
    received: Qty,
    given: Qty,
    balance: Qty,
}

impl Turnover {
    fn add(&mut self, sign: i64, qty: Qty) {
        if sign > 0 {
            self.received += qty;
            self.balance += qty;
        } else {
            self.given += qty;
            self.balance -= qty;
        }
    }

    fn write(self, row: ReportRow) -> ReportRow {
        let c = CardColumns::F;
        row.qty(c.in_qty.name(), self.received)
            .qty(c.out_qty.name(), self.given)
            .state_qty(c.bal_qty.name(), self.balance)
    }
}

/// An item in a place, in the order of the card: by the title.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    title: String,
    item: Id,
    division: Option<Id>,
}

/// An item of the card: the balance at the start and the documents of the period.
#[derive(Default)]
struct ItemCard {
    opening: Qty,
    /// By moment and document: `(+ or −, quantity)` of each movement.
    documents: BTreeMap<(Moment, Id), Vec<(i64, Qty)>>,
}

/// «Картка обліку МШП в експлуатації».
pub struct LowValueCard;

impl Report for LowValueCard {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(LOW_VALUE_CARD, TITLE)
            .params(LowValueCardParams::field_metas())
            // Chronological within an item, with the balance after each document.
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = LowValueCardParams::from_params(params)?;
        let (from, to) = p.period.range()?;
        let subtitle = format!(
            "{}, {}",
            period_subtitle(from, to),
            ctx.repr(&p.responsible.id().to_string())?
        );
        let mut result = ReportResult::new(TITLE, subtitle, CardColumns::columns());

        let c = CardColumns::F;
        let mut total = Turnover::default();
        for (place, card) in item_cards(ctx, &p, (from, to))? {
            let mut t = Turnover {
                balance: card.opening,
                ..Turnover::default()
            };
            let mut rows = Vec::new();
            for ((moment, recorder), moves) in card.documents {
                let mut line = Turnover {
                    balance: t.balance,
                    ..Turnover::default()
                };
                for (sign, qty) in moves {
                    line.add(sign, qty);
                    t.add(sign, qty);
                }
                rows.push(document_row(ctx, moment, recorder, line)?);
            }
            result.rows.push(
                ReportRow::new(0)
                    .style(RowStyle::Group)
                    .cell(c.document.name(), place.title)
                    .state_qty(c.bal_qty.name(), card.opening),
            );
            result.rows.extend(rows);
            total.received += t.received;
            total.given += t.given;
            total.balance += t.balance;
        }
        result.totals.write(c.in_qty, total.received);
        result.totals.write(c.out_qty, total.given);
        result.totals.write(c.bal_qty, total.balance);
        Ok(result)
    }
}

/// The items of the person in the period: those with a balance at its start or a movement in it.
fn item_cards(
    ctx: &ReadCtx<'_>,
    p: &LowValueCardParams,
    (from, to): (Date, Date),
) -> Result<BTreeMap<Place, ItemCard>> {
    let f = LowValueRecord::F;
    let org = p.period.org();
    let filter = DimFilter::new()
        .dim(f.responsible, &p.responsible)
        .dim_opt(f.division, p.division.as_ref())
        .dim_opt(f.item, p.item.as_ref());
    let names = ctx.names();
    let place = |item: Id, division: Option<Id>| -> Place {
        let name = names.get(&item.to_string());
        let title = match division {
            Some(d) => format!("{name} — {}", names.get(&d.to_string())),
            None => name,
        };
        Place {
            title,
            item,
            division,
        }
    };

    let start = MomentBound::start_of_day(from);
    let mut out: BTreeMap<Place, ItemCard> = BTreeMap::new();
    for r in ctx.balance_of::<LowValueRecord>(&org, start, &filter)? {
        if let Some(item) = r.item
            && !r.qty.is_zero()
        {
            out.entry(place(item.id(), r.division.map(|d| d.id())))
                .or_default()
                .opening += r.qty;
        }
    }
    let movements = ctx.movements(
        &MovementQuery::new(LowValueRecord::CODE, org)
            .filter(filter)
            .after(start)
            .through(MomentBound::end_of_day(to)),
    )?;
    for m in movements {
        let Some(item) = m.row.ref_id(f.item)? else {
            continue;
        };
        out.entry(place(item, m.row.ref_id(f.division)?))
            .or_default()
            .documents
            .entry((m.moment, m.recorder_id))
            .or_default()
            .push((i64::from(m.sign), m.row.qty(f.qty.name())?));
    }
    Ok(out)
}

/// The row of a document, which opens the document.
fn document_row(
    ctx: &ReadCtx<'_>,
    moment: Moment,
    recorder: Id,
    line: Turnover,
) -> Result<ReportRow> {
    let c = CardColumns::F;
    let title = ctx
        .document_title(&recorder)?
        .unwrap_or_else(|| recorder.to_string());
    let row = ReportRow::new(1)
        .cell(c.date.name(), moment.date)
        .cell(c.document.name(), title);
    Ok(line.write(row).drill_row(
        c.document.name(),
        &[c.in_qty.name(), c.out_qty.name()],
        &Drill::document(recorder),
    ))
}
