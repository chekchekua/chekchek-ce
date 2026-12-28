//! The tables of the report № 1-ОП made from the books: section I with its totals, section II,
//! section III, the items and what keeps the report from being ready.
//!
//! A cell is the exact volume of all the goods of the kind, rounded once (Порядок, розд. I п. 5). A
//! general row («37 Вина …») is the sum of the rounded rows it includes, so it always equals them.
//! Графа 4 is графа 13 of the report of the previous month; the balance of the warehouse is shown
//! next to it, never put instead of it.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::core_catalogs::{CounterpartyData, OrganizationData};
use module_sdk_ledger::kernel::{Exact, Period, format_date_ua, format_qty_ua};
use module_sdk_ledger::kinds::{Counterparty, Item, Organization, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TypedRow};

use super::filed;
use super::movements::{Goods, Movements};
use super::sorting::{Party, Share, Sorted, sort};
use crate::documents::turnover_report::model::{
    CorrectionRow, ItemRow, LicenceLine, ObstacleRow, PartyRow, PlaceRow, ReportHeader,
    ReportTables, ReportTotals, TurnoverRow,
};
use crate::domain::columns::{Cells, Column};
use crate::domain::rounding;
use crate::domain::volume::VolumeUnit;
use crate::extensions::item::{Kinds, Measure};
use crate::extensions::organization::licences_in;
use crate::model::catalogs::ProductKind;

type ByKind<T> = BTreeMap<Ref<ProductKind>, T>;
type Balances = BTreeMap<(Ref<Warehouse>, Ref<Item>), Qty>;

/// Fills the tables of `doc` from the books, keeping the choices, the corrections and the notes.
/// A draft without its month stays as it is.
pub fn fill(ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
    let Some(month) = doc.header.read(ReportHeader::F.month)? else {
        return Ok(());
    };
    let entered = tables_of(doc)?;
    let calculated = calculate(ctx, &doc.org, month, &entered)?;
    write(doc, &calculated)
}

/// The tables as the document holds them.
pub fn tables_of(doc: &Document) -> Result<ReportTables> {
    let t = ReportTables::F;
    Ok(ReportTables {
        obstacles: doc.table(t.obstacles)?,
        turnover: doc.table(t.turnover)?,
        parties: doc.table(t.parties)?,
        places: doc.table(t.places)?,
        licences: doc.table(t.licences)?,
        choices: doc.table(t.choices)?,
        corrections: doc.table(t.corrections)?,
        items: doc.table(t.items)?,
    })
}

/// Writes the tables with the totals into the document.
fn write(doc: &mut Document, of: &ReportTables) -> Result<()> {
    let t = ReportTables::F;
    doc.set_table(t.obstacles, &of.obstacles);
    doc.set_table(t.turnover, &of.turnover);
    doc.set_table(t.parties, &of.parties);
    doc.set_table(t.places, &of.places);
    doc.set_table(t.licences, &of.licences);
    doc.set_table(t.choices, &of.choices);
    doc.set_table(t.corrections, &of.corrections);
    doc.set_table(t.items, &of.items);
    totals(doc, of)
}

/// The totals of the report by its tables.
pub fn totals(doc: &mut Document, tables: &ReportTables) -> Result<()> {
    let count = |field: &str, n: usize| {
        i64::try_from(n).map_err(|e| Error::internal(format!("totals.{field}: {e}")))
    };
    let f = ReportTotals::F;
    ReportTotals {
        kinds_count: count(f.kinds_count.name(), tables.turnover.len())?,
        obstacles_count: count(f.obstacles_count.name(), tables.obstacles.len())?,
    }
    .write(&mut doc.totals);
    Ok(())
}

/// The report of `org` for `month` by the books; `entered` are the choices, the corrections and the
/// notes to keep.
pub fn calculate(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
    entered: &ReportTables,
) -> Result<ReportTables> {
    let mut goods = Goods::of(ctx, *org, month)?;
    let opening = goods.balances(MomentBound::start_of_day(month.first_day()))?;
    let closing = goods.balances(MomentBound::end_of_day(month.last_day()))?;
    let movements = goods.movements()?;
    let mut sorted = sort(&mut goods, &movements, &entered.choices)?;

    let items = items(&mut goods, &opening, &closing, &movements)?;
    unmeasured(&mut goods, &items, &mut sorted)?;
    negative(&mut goods, &closing, &mut sorted)?;
    let licences = licences(ctx, org, month, &mut sorted)?;
    let places = places(&mut goods, &closing, &mut sorted)?;

    let filed =
        filed::closing_of(ctx, org, month.prev())?.map(|volumes| own_parts(&goods.kinds, volumes));
    let start = Start {
        in_stock: by_kind(&mut goods, &opening)?,
        filed,
        end: by_kind(&mut goods, &closing)?,
    };
    let (turnover, corrections) = section_one(&goods.kinds, &mut sorted, &start, entered);
    let parties = section_two(ctx, &goods.kinds, &sorted, &turnover, org)?;

    Ok(ReportTables {
        obstacles: sorted
            .obstacles
            .into_iter()
            .map(|obstacle| ObstacleRow { obstacle })
            .collect(),
        turnover,
        parties,
        places,
        licences,
        choices: sorted.choices,
        corrections,
        items,
    })
}

/// The balances the report starts and ends with, by kind, not rounded.
struct Start {
    in_stock: ByKind<Exact>,
    /// Графа 13 of the report of the previous month, if there is one.
    filed: Option<ByKind<Exact>>,
    end: ByKind<Exact>,
}

/// The volumes of a filed report without what its general rows take from the rows they include: a
/// wine that is neither still nor sparkling is in the general row alone.
fn own_parts(kinds: &Kinds, volumes: ByKind<Exact>) -> ByKind<Exact> {
    let mut own = volumes.clone();
    for (kind, volume) in volumes {
        if let Some(of) = kinds
            .general(kind)
            .and_then(|general| own.get_mut(&general))
        {
            *of -= volume;
        }
    }
    own.retain(|_, volume| !volume.is_zero());
    own
}

/// The volume of the balances by kind.
fn by_kind(goods: &mut Goods<'_>, balances: &Balances) -> Result<ByKind<Exact>> {
    let mut out: ByKind<Exact> = BTreeMap::new();
    for ((_, item), qty) in balances {
        if let Measure::Of {
            kind,
            unit,
            content,
        } = goods.item(*item)?.1
        {
            let volume = out.entry(kind).or_insert(Exact::ZERO);
            *volume += unit.volume(*qty, content);
        }
    }
    Ok(out)
}

/// The volume of a kind, zero without one.
fn volume_of(volumes: &ByKind<Exact>, kind: Ref<ProductKind>) -> Exact {
    match volumes.get(&kind) {
        Some(volume) => *volume,
        None => Exact::ZERO,
    }
}

/// The items on the wholesale warehouses, in the units of their accounting.
fn items(
    goods: &mut Goods<'_>,
    opening: &Balances,
    closing: &Balances,
    movements: &Movements,
) -> Result<Vec<ItemRow>> {
    #[derive(Default)]
    struct Turnover {
        opening: Qty,
        received: Qty,
        issued: Qty,
        closing: Qty,
    }
    let mut by_item: BTreeMap<Ref<Item>, Turnover> = BTreeMap::new();
    for ((_, item), qty) in opening {
        by_item.entry(*item).or_default().opening += *qty;
    }
    for ((_, item), qty) in closing {
        by_item.entry(*item).or_default().closing += *qty;
    }
    for (item, moved) in movements.values().flatten() {
        let of = by_item.entry(*item).or_default();
        if moved.in_warehouses.is_negative() {
            of.issued -= moved.in_warehouses;
        } else {
            of.received += moved.in_warehouses;
        }
    }

    let mut rows = Vec::new();
    for (item, of) in by_item {
        let (name, measure) = goods.item(item)?;
        let (product_kind, unit_content) = match measure {
            Measure::Of { kind, content, .. } => (Some(kind), Some(content)),
            Measure::Missing(_) | Measure::Outside => (None, None),
        };
        rows.push((
            name,
            ItemRow {
                item,
                product_kind,
                unit_content,
                opening_qty: of.opening,
                received_qty: of.received,
                issued_qty: of.issued,
                closing_qty: of.closing,
            },
        ));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

/// The goods whose card does not say what they are or how much a unit holds.
fn unmeasured(goods: &mut Goods<'_>, items: &[ItemRow], out: &mut Sorted) -> Result<()> {
    for row in items {
        if let (name, Measure::Missing(what)) = goods.item(row.item)? {
            out.obstacles
                .push(format!("Картка товару «{name}»: {what}"));
        }
    }
    Ok(())
}

/// A negative balance is no balance: the documents are wrong.
fn negative(goods: &mut Goods<'_>, closing: &Balances, out: &mut Sorted) -> Result<()> {
    for ((warehouse, item), qty) in closing {
        if qty.is_negative() {
            out.obstacles.push(format!(
                "Залишок від'ємний: {}, {}, {} на {}. Виправте документи",
                goods.item(*item)?.0,
                goods.place(*warehouse)?.name,
                format_qty_ua(*qty),
                format_date_ua(goods.month.last_day())
            ));
        }
    }
    Ok(())
}

/// Рядок 10.
fn licences(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
    out: &mut Sorted,
) -> Result<Vec<LicenceLine>> {
    let rows = licences_in(ctx, org, month)?;
    if rows.is_empty() {
        out.obstacles.push(format!(
            "У картці організації немає ліцензії на оптову торгівлю, яка діяла в {}. Додайте її: номер ліцензії — рядок 10 звіту",
            month.label_ua()
        ));
    }
    let blank = |n: &Option<String>| n.as_deref().is_none_or(|n| n.trim().is_empty());
    if rows.iter().any(|row| blank(&row.registration_number)) {
        out.obstacles.push(
            "У картці організації не вказано реєстраційний номер ліцензії на оптову торгівлю (рядок 10 звіту)"
                .into(),
        );
    }
    Ok(rows
        .into_iter()
        .map(|row| LicenceLine {
            licence_goods: row.goods,
            registration_number: row.registration_number,
        })
        .collect())
}

/// Section III: the goods left on each warehouse.
fn places(goods: &mut Goods<'_>, closing: &Balances, out: &mut Sorted) -> Result<Vec<PlaceRow>> {
    let mut by_place: BTreeMap<Ref<Warehouse>, Balances> = BTreeMap::new();
    for ((warehouse, item), qty) in closing {
        let of = by_place.entry(*warehouse).or_default();
        of.insert((*warehouse, *item), *qty);
    }

    let mut named = Vec::new();
    for (warehouse, balances) in by_place {
        let place = goods.place(warehouse)?;
        if place.number.is_none() {
            out.obstacles.push(format!(
                "Склад «{}»: вкажіть у картці номер місця зберігання з Єдиного реєстру місць зберігання. Без нього не заповнити розділ III",
                place.name
            ));
        }
        let volumes = by_kind(goods, &balances)?;
        let volumes = rounded(&goods.kinds, volumes);
        for (kind, unit, volume) in with_general(&goods.kinds, volumes) {
            named.push((
                place.name.clone(),
                PlaceRow {
                    warehouse,
                    place_number: place.number.clone(),
                    product_kind: kind,
                    unit,
                    volume,
                },
            ));
        }
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(named.into_iter().map(|(_, row)| row).collect())
}

fn rounded(kinds: &Kinds, volumes: ByKind<Exact>) -> ByKind<Exact> {
    volumes
        .into_iter()
        .filter_map(|(kind, volume)| Some((kind, kinds.data(kind)?.unit.round(volume))))
        .collect()
}

/// The volumes with the general rows added, in the order of the codes, without the empty ones.
fn with_general(
    kinds: &Kinds,
    volumes: ByKind<Exact>,
) -> Vec<(Ref<ProductKind>, VolumeUnit, Exact)> {
    let mut all = volumes.clone();
    for (kind, volume) in volumes {
        if let Some(general) = kinds.general(kind) {
            let of = all.entry(general).or_insert(Exact::ZERO);
            *of += volume;
        }
    }
    let mut rows: Vec<_> = all
        .into_iter()
        .filter(|(_, volume)| !volume.is_zero())
        .filter_map(|(kind, volume)| Some((kind, kinds.data(kind)?.unit, volume)))
        .collect();
    rows.sort_by_key(|(kind, _, _)| kinds.code(*kind));
    rows
}

/// A row of section I before the general rows are added.
#[derive(Clone, Default)]
struct Line {
    cells: Cells,
    in_stock: Exact,
    opening_in_stock: Exact,
    /// The part of графа 7 returned to nonresidents.
    returned_abroad: Exact,
    /// What the program says in графа 14.
    note: Option<String>,
}

/// Section I and the corrections of its cells.
fn section_one(
    kinds: &Kinds,
    sorted: &mut Sorted,
    start: &Start,
    entered: &ReportTables,
) -> (Vec<TurnoverRow>, Vec<CorrectionRow>) {
    let mut used: BTreeSet<Ref<ProductKind>> = sorted.cells.keys().copied().collect();
    used.extend(start.in_stock.keys());
    used.extend(start.end.keys());
    used.extend(start.filed.iter().flatten().map(|(kind, _)| *kind));

    let mut lines: ByKind<Line> = BTreeMap::new();
    let mut corrections = entered.corrections.clone();
    corrections.retain(|c| c.is_confirmed || !c.is_proposed);
    for kind in used {
        let Some(unit) = kinds.data(kind).map(|data| data.unit) else {
            continue;
        };
        let line = line_of(kind, unit, sorted, start);
        let mut line = corrected(line, (kind, unit), &mut corrections);
        line.note = calculated_note((kind, unit), &line.cells, sorted);
        lines.insert(kind, line);
    }
    unusable(kinds, &lines, &corrections, sorted);

    for (kind, line) in lines.clone() {
        if let Some(general) = kinds.general(kind) {
            let of = lines.entry(general).or_default();
            of.cells.add_all(&line.cells);
            of.in_stock += line.in_stock;
            of.opening_in_stock += line.opening_in_stock;
            of.returned_abroad += line.returned_abroad;
        }
    }
    let mut rows: Vec<TurnoverRow> = lines
        .into_iter()
        .filter(|(_, line)| !line.cells.is_empty() || !line.in_stock.is_zero())
        .filter_map(|(kind, line)| {
            let unit = kinds.data(kind)?.unit;
            Some(row_of((kind, unit), &line, entered))
        })
        .collect();
    rows.sort_by_key(|row| kinds.code(row.product_kind));
    corrections.sort_by_key(|c| (kinds.code(c.product_kind), c.report_column));
    (rows, corrections)
}

/// The rounded cells of a kind; графа 4 is that of the previous report.
fn line_of(kind: Ref<ProductKind>, unit: VolumeUnit, sorted: &Sorted, start: &Start) -> Line {
    let mut cells = match sorted.cells.get(&kind) {
        Some(cells) => cells.clone(),
        None => Cells::default(),
    };
    // Balances entered inside the month are a part of the start too.
    let opening = cells.get(Column::Opening) + volume_of(&start.in_stock, kind);
    cells.set(
        Column::Opening,
        match &start.filed {
            Some(filed) => volume_of(filed, kind),
            None => opening,
        },
    );
    Line {
        cells: cells.map(|v| unit.round(v)),
        in_stock: unit.round(volume_of(&start.end, kind)),
        opening_in_stock: unit.round(opening),
        returned_abroad: unit.round(volume_of(&sorted.returned_abroad, kind)),
        note: None,
    }
}

/// The line with the confirmed corrections; a difference left by the rounding gets a proposal.
fn corrected(
    mut line: Line,
    (kind, unit): (Ref<ProductKind>, VolumeUnit),
    corrections: &mut Vec<CorrectionRow>,
) -> Line {
    for c in corrections.iter_mut().filter(|c| c.product_kind == kind) {
        let now = line.cells.get(c.report_column);
        c.calculated = Some(now);
        if !c.is_confirmed {
            c.confirmed_at = None;
            continue;
        }
        c.confirmed_at = Some(match c.confirmed_at {
            Some(before) => before,
            None => now,
        });
        if explained(c) {
            line.cells.set(c.report_column, unit.round(c.corrected));
        }
    }

    let touched = corrections.iter().any(|c| c.product_kind == kind);
    if !touched && let Some(p) = rounding::proposal(&line.cells, unit, line.in_stock) {
        corrections.push(CorrectionRow {
            product_kind: kind,
            report_column: p.column,
            calculated: Some(p.calculated),
            corrected: p.corrected,
            explanation: Some(
                "Різниця через округлення клітинок: залишок у звіті має збігатися зі складом"
                    .into(),
            ),
            is_confirmed: false,
            confirmed_at: None,
            is_proposed: true,
        });
    }
    line
}

/// Whether a correction says why.
pub fn explained(c: &CorrectionRow) -> bool {
    c.explanation
        .as_deref()
        .is_some_and(|text| !text.trim().is_empty())
}

/// The confirmed corrections that cannot work: without a reason, or of a row that is a sum.
fn unusable(kinds: &Kinds, lines: &ByKind<Line>, corrections: &[CorrectionRow], out: &mut Sorted) {
    for c in corrections.iter().filter(|c| c.is_confirmed) {
        let title = kinds.title(c.product_kind);
        if !lines.contains_key(&c.product_kind) {
            out.obstacles.push(format!(
                "Виправлення «{title}»: такого рядка програма не рахує. Виправте рядок виду, а не загальний, або видаліть виправлення"
            ));
        } else if !explained(c) {
            out.obstacles.push(format!(
                "Виправлення «{title}», графа «{}»: напишіть пояснення",
                c.report_column.label()
            ));
        }
    }
}

/// What the program says in графа 14 of a kind: the columns that need an explanation, each with its
/// volume (Порядок, розд. III п. 12), «гр. 12 — 0,25 дал: псування, нестача». `cells` are those the
/// report shows.
fn calculated_note(
    (kind, unit): (Ref<ProductKind>, VolumeUnit),
    cells: &Cells,
    sorted: &Sorted,
) -> Option<String> {
    let columns = sorted.notes.get(&kind)?;
    let in_books = sorted.cells.get(&kind)?;
    let notes: Vec<String> = columns
        .iter()
        .map(|(column, noted)| {
            // An explanation of the whole column names the cell itself, a correction of it too.
            let volume = if in_books.get(*column) == noted.volume {
                cells.get(*column)
            } else {
                noted.volume
            };
            format!(
                "гр. {} — {}: {}",
                column.number(),
                unit.text(volume),
                noted.reasons.join(", ")
            )
        })
        .collect();
    Some(notes.join("; "))
}

/// Графа 14: what the accountant wrote, else what the program says now. A note that is the one the
/// program made before is not the accountant's.
fn note_of(kind: Ref<ProductKind>, line: &Line, entered: &ReportTables) -> Option<String> {
    let mut rows = entered.turnover.iter();
    let written = rows
        .find(|row| row.product_kind == kind)
        .filter(|row| row.has_own_note())
        .and_then(|row| row.row_note.clone());
    written.or_else(|| line.note.clone())
}

fn row_of(
    (kind, unit): (Ref<ProductKind>, VolumeUnit),
    line: &Line,
    entered: &ReportTables,
) -> TurnoverRow {
    let cell = |column: Column| unit.round(line.cells.get(column));
    let closing = unit.round(line.cells.closing());
    TurnoverRow {
        product_kind: kind,
        unit,
        opening: cell(Column::Opening),
        imported: cell(Column::Imported),
        purchased: cell(Column::Purchased),
        supplier_return: cell(Column::SupplierReturn),
        returned_abroad: unit.round(line.returned_abroad),
        to_wholesale: cell(Column::ToWholesale),
        to_retail: cell(Column::ToRetail),
        to_others: cell(Column::ToOthers),
        exported: cell(Column::Exported),
        own_shops: cell(Column::OwnShops),
        returned: cell(Column::Returned),
        reimported: cell(Column::Reimported),
        lost: cell(Column::Lost),
        closing,
        in_stock: unit.round(line.in_stock),
        difference: unit.round(line.in_stock - closing),
        opening_in_stock: unit.round(line.opening_in_stock),
        row_note: note_of(kind, line, entered),
        calculated_note: line.note.clone(),
    }
}

/// The name and the code of a side of section II.
struct Side {
    name: Option<String>,
    code: Option<String>,
}

/// Section II: the parties, those that delivered first, by name.
fn section_two(
    ctx: &dyn PostingReads,
    kinds: &Kinds,
    sorted: &Sorted,
    turnover: &[TurnoverRow],
    org: &Id,
) -> Result<Vec<PartyRow>> {
    let mut by_party: BTreeMap<(bool, Party, Option<String>, Column), ByKind<Exact>> =
        BTreeMap::new();
    for ((share, column), volume) in &sorted.shares {
        let Share {
            received,
            party,
            note,
            kind,
        } = share.clone();
        let of = by_party
            .entry((received, party, note, *column))
            .or_default();
        of.insert(kind, *volume);
    }

    let mut named = Vec::new();
    for ((received, party, note, column), volumes) in by_party {
        let side = side(ctx, &party, org)?;
        let mut volumes = rounded(kinds, volumes);
        if !received && party == Party::OwnShop {
            // The whole of графа 9 goes to the own shops, a correction of it too.
            for row in turnover
                .iter()
                .filter(|row| !kinds.is_general(row.product_kind))
            {
                if let Some(volume) = volumes.get_mut(&row.product_kind) {
                    *volume = row.own_shops;
                }
            }
        }
        for (kind, unit, volume) in with_general(kinds, volumes) {
            let (supplier_name, recipient_name) = if received {
                (side.name.clone(), None)
            } else {
                (None, side.name.clone())
            };
            let (supplier_code, recipient_code) = if received {
                (side.code.clone(), None)
            } else {
                (None, side.code.clone())
            };
            let row = PartyRow {
                supplier_name,
                supplier_code,
                recipient_name,
                recipient_code,
                product_kind: kind,
                unit,
                volume,
                turnover_column: column,
                row_note: note.clone(),
            };
            named.push(((!received, side.name.clone(), note.clone()), row));
        }
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(named.into_iter().map(|(_, row)| row).collect())
}

/// The party of a row; a surplus and an own use have none.
fn side(ctx: &dyn PostingReads, party: &Party, org: &Id) -> Result<Side> {
    let named = match party {
        Party::Of(id) => {
            let card = ctx.catalog_item_of(Counterparty::CODE, id)?;
            let f = CounterpartyData::F;
            (
                card.data.read(f.full_name)?,
                card.data.read(f.edrpou)?,
                card.name,
            )
        }
        Party::OwnShop => {
            let card = ctx.catalog_item_of(Organization::CODE, org)?;
            let f = OrganizationData::F;
            (
                card.data.read(f.full_name)?,
                card.data.read(f.edrpou)?,
                card.name,
            )
        }
        Party::Unnamed => {
            return Ok(Side {
                name: None,
                code: None,
            });
        }
    };
    let (full, code, short) = named;
    let filled = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
    Ok(Side {
        // A card without the full name is called by its short one.
        name: filled(full).or(Some(short)),
        code: filled(code),
    })
}
