//! What the report warns of before it is filed. Every warning is read from the tables of the report
//! itself, so it says what the numbers in front of the accountant mean.

use std::collections::BTreeMap;

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::model::{ReportTables, TurnoverRow};
use crate::domain::columns::{Cells, Column};
use crate::domain::own_shops::{OWN_SHOP_NOTE, is_in_section_ii};
use crate::domain::volume::VolumeUnit;
use crate::model::catalogs::{ProductKind, ProductKindData};
use crate::queries::filed::month_of;
use crate::queries::sorting::SURPLUS;
use crate::queries::turnover::{explained, tables_of};
use crate::rules::notices::ExciseNotice;

/// The warnings of the report.
pub(super) fn of(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    if month_of(doc)?.is_none() {
        return Ok(Vec::new());
    }
    let tables = tables_of(doc)?;
    let kinds = Kinds::of(ctx, &tables)?;
    let mut out = Vec::new();
    nothing_to_report(&tables, &mut out);
    customs_regimes(&kinds, &tables, &mut out);
    sections(&kinds, &tables, &mut out);
    let mut own_goods = Vec::new();
    for row in &tables.turnover {
        let kind = ctx.catalog_item(&row.product_kind.id())?;
        balances(&kind.name, row, &tables, &mut out);
        if !row.own_shops.is_zero() && sold_wholesale(row).is_zero() {
            own_goods.push(kind.name.clone());
        }
        // The goods an accountant put in графа 8.3 with a choice have their own explanation.
        let to_others = !row.to_others.is_zero() && !is_chosen(&tables, row.product_kind);
        if is_tobacco(row.unit) && to_others {
            out.push(at_turnover(
                ExciseNotice::TobaccoWithoutLicence,
                format!(
                    "{}: {} продано покупцеві без ліцензії. Тютюнові вироби оптом продають лише тому, хто має ліцензію на оптову чи роздрібну торгівлю ними",
                    kind.name,
                    row.unit.text(row.to_others)
                ),
            ));
        }
    }
    own_shops(&tables, &own_goods, &mut out);
    choices(ctx, &tables, &mut out)?;
    corrections(ctx, &tables, &mut out)?;
    Ok(out)
}

/// The kinds of the rows of section I.
struct Kinds(BTreeMap<Ref<ProductKind>, (String, Option<Ref<ProductKind>>)>);

impl Kinds {
    fn of(ctx: &dyn BoundedReads, tables: &ReportTables) -> Result<Self> {
        let mut out = BTreeMap::new();
        for row in &tables.turnover {
            let card = ctx.catalog_item(&row.product_kind.id())?;
            let general = card.data::<ProductKindData>()?.general_kind;
            out.insert(row.product_kind, (card.name.clone(), general));
        }
        Ok(Kinds(out))
    }

    /// The cells of each kind without what a general row takes from the rows it includes: a volume
    /// is spoken of once.
    fn own(&self, cells: BTreeMap<Ref<ProductKind>, Cells>) -> BTreeMap<Ref<ProductKind>, Cells> {
        let mut own = cells.clone();
        for (kind, cells) in cells {
            let general = self.0.get(&kind).and_then(|(_, general)| *general);
            if let Some(of) = general.and_then(|general| own.get_mut(&general)) {
                of.add_all(&cells.map(|volume| -volume));
            }
        }
        own
    }
}

/// The goods that crossed the border without a note of the accountant: the program does not know
/// the customs regime. An operation whose column the accountant chose has a note of its own.
fn customs_regimes(kinds: &Kinds, tables: &ReportTables, out: &mut Vec<Notice>) {
    let abroad = |row: &TurnoverRow| {
        let mut cells = Cells::default();
        cells.set(Column::Imported, row.imported);
        cells.set(Column::SupplierReturn, row.returned_abroad);
        cells.set(Column::Exported, row.exported);
        cells.set(Column::Reimported, row.reimported);
        (row.product_kind, cells)
    };
    let own = kinds.own(tables.turnover.iter().map(abroad).collect());
    for row in tables.turnover.iter().filter(|row| !row.has_own_note()) {
        let (Some((name, _)), Some(cells)) =
            (kinds.0.get(&row.product_kind), own.get(&row.product_kind))
        else {
            continue;
        };
        let chosen = chosen_abroad(tables, row);
        let columns: Vec<String> = Column::ALL
            .iter()
            .filter(|c| cells.get(**c) != chosen.get(**c))
            .map(|c| format!("{} ({})", c.number(), row.unit.text(cells.get(*c))))
            .collect();
        if !columns.is_empty() {
            out.push(at_turnover(
                ExciseNotice::CustomsRegimeMissing,
                format!(
                    "{name}: вкажіть у графі 14 митний режим для граф {}",
                    columns.join(", ")
                ),
            ));
        }
    }
}

/// The volumes of a row in the columns of the border that the accountant chose and explained. Графа 7
/// is not among them: the program itself knows what went back to a nonresident.
fn chosen_abroad(tables: &ReportTables, row: &TurnoverRow) -> Cells {
    let mut cells = Cells::default();
    for choice in &tables.choices {
        if choice.product_kind != row.product_kind {
            continue;
        }
        if let Some((column @ (Column::Imported | Column::Exported | Column::Reimported), _)) =
            choice.explained()
        {
            cells.add(column, choice.volume);
        }
    }
    cells.map(|volume| row.unit.round(volume))
}

/// Section II against section I: the volume of each party is rounded on its own, and a correction of
/// a cell does not reach the parties. The numbers stay as they are.
fn sections(kinds: &Kinds, tables: &ReportTables, out: &mut Vec<Notice>) {
    let turnover = tables.turnover.iter().map(|r| (r.product_kind, r.cells()));
    let turnover = kinds.own(turnover.collect());
    let mut parties: BTreeMap<Ref<ProductKind>, Cells> = BTreeMap::new();
    for row in &tables.parties {
        let of = parties.entry(row.product_kind).or_default();
        of.add(row.turnover_column, row.volume);
    }
    let parties = kinds.own(parties);

    let none = Cells::default();
    for row in &tables.turnover {
        let kind = row.product_kind;
        let (Some((name, _)), Some(cells)) = (kinds.0.get(&kind), turnover.get(&kind)) else {
            continue;
        };
        let of_parties = match parties.get(&kind) {
            Some(of_parties) => of_parties,
            None => &none,
        };
        for column in Column::ALL.iter().copied().filter(|c| is_in_section_ii(*c)) {
            let (cell, sum) = (cells.get(column), of_parties.get(column));
            if cell == sum {
                continue;
            }
            let is_corrected = tables
                .corrections
                .iter()
                .any(|c| c.is_confirmed && (c.product_kind, c.report_column) == (kind, column));
            let why = if is_corrected {
                "Виправлення клітинки розділу I не змінює розділу II"
            } else {
                "Обсяг кожного контрагента округлено окремо"
            };
            out.push(
                Notice::new(
                    ExciseNotice::PartiesDifferFromTurnover,
                    format!(
                        "{name}, графа {}: у розділі II разом {}, а в розділі I — {}. {why}. Чисел програма не змінює: порівняйте їх із накладними, перш ніж подавати звіт",
                        column.number(),
                        row.unit.text(sum),
                        row.unit.text(cell)
                    ),
                )
                .at(ReportTables::F.parties.name()),
            );
        }
    }
}

fn at_turnover(notice: ExciseNotice, text: String) -> Notice {
    Notice::new(notice, text).at(ReportTables::F.turnover.name())
}

fn sold_wholesale(row: &TurnoverRow) -> module_sdk_ledger::kernel::Exact {
    row.to_wholesale + row.to_retail + row.to_others + row.exported
}

/// Tobacco is reported in pieces and in tonnes; the drinks and the liquids are not.
fn is_tobacco(unit: VolumeUnit) -> bool {
    match unit {
        VolumeUnit::MillionPieces | VolumeUnit::Tonne => true,
        VolumeUnit::Decalitre | VolumeUnit::Litre => false,
    }
}

fn is_chosen(tables: &ReportTables, kind: Ref<ProductKind>) -> bool {
    tables.choices.iter().any(|c| c.product_kind == kind)
}

/// A month without goods is reported too.
fn nothing_to_report(tables: &ReportTables, out: &mut Vec<Notice>) {
    if tables.turnover.is_empty() && tables.obstacles.is_empty() {
        out.push(at_turnover(
            ExciseNotice::EmptyReport,
            "Операцій і залишків за місяць немає. Звіт усе одно подають, поки діє ліцензія на оптову торгівлю"
                .into(),
        ));
    }
}

/// The start and the end of the row against the warehouse.
fn balances(name: &str, row: &TurnoverRow, tables: &ReportTables, out: &mut Vec<Notice>) {
    if row.opening != row.opening_in_stock {
        out.push(at_turnover(
            ExciseNotice::OpeningDiffersFromStock,
            format!(
                "{name}: у попередньому звіті залишок на кінець — {}, а на складах на початок місяця — {}. У звіт узято поданий залишок. Якщо документи попереднього місяця змінено, подайте за нього уточнений звіт",
                row.unit.text(row.opening),
                row.unit.text(row.opening_in_stock)
            ),
        ));
    }
    if row.difference.is_zero() {
        return;
    }
    let is_offered = tables
        .corrections
        .iter()
        .any(|c| c.product_kind == row.product_kind && c.is_proposed && !c.is_confirmed);
    let advice = if is_offered {
        "Це округлення клітинок: перевірте запропоноване виправлення й підтвердьте його"
    } else {
        "З'ясуйте причину, перш ніж подавати звіт"
    };
    out.push(at_turnover(
        ExciseNotice::ClosingDiffersFromStock,
        format!(
            "{name}: залишок за формулою звіту — {}, а на складах — {}. {advice}",
            row.unit.text(row.closing),
            row.unit.text(row.in_stock)
        ),
    ));
}

/// What the report shows of the shops of the organization, where the practice is silent.
fn own_shops(tables: &ReportTables, own_goods: &[String], out: &mut Vec<Notice>) {
    if !own_goods.is_empty() {
        out.push(at_turnover(
            ExciseNotice::GoodsOfOwnShops,
            format!(
                "{}: оптом у цьому місяці не продавали, лише передали у власні магазини. Звіт показує і придбання, і передачу (графи 5 і 9). ДПС прямо про такий товар не писала, тож за потреби отримайте індивідуальну консультацію",
                own_goods.join(", ")
            ),
        ));
    }
    let named = tables
        .parties
        .iter()
        .any(|p| p.row_note.as_deref() == Some(OWN_SHOP_NOTE));
    if named {
        out.push(
            Notice::new(
                ExciseNotice::OwnShopsAmongParties,
                "У розділі II передане у власні магазини й повернуте з них показано рядками з назвою і кодом вашої організації. Для звіту виробника ДПС вимагає саме так, а про звіт № 1-ОП прямо не писала",
            )
            .at(ReportTables::F.parties.name()),
        );
    }
}

/// Goods that were not in the books before.
fn choices(ctx: &dyn BoundedReads, tables: &ReportTables, out: &mut Vec<Notice>) -> Result<()> {
    for (i, c) in tables.choices.iter().enumerate() {
        if c.operation_kind != SURPLUS || !c.is_received {
            continue;
        }
        let kind = ctx.catalog_item(&c.product_kind.id())?;
        let unit = kind.data::<ProductKindData>()?.unit;
        out.push(
            Notice::new(
                ExciseNotice::SurplusOnWarehouse,
                format!(
                    "На оптовому складі оприбутковано лишки: {}, {}. Товар, якого не було в обліку, — підстава припинити ліцензію на оптову торгівлю. З'ясуйте причину: якщо це незаписане надходження чи повернення, проведіть його тим місяцем, коли товар прийшов",
                    kind.name,
                    unit.text(c.volume)
                ),
            )
            .at(format!("{}[{i}]", ReportTables::F.choices.name())),
        );
    }
    Ok(())
}

/// The corrections made on other numbers than those the books give now.
fn corrections(ctx: &dyn BoundedReads, tables: &ReportTables, out: &mut Vec<Notice>) -> Result<()> {
    for (i, c) in tables.corrections.iter().enumerate() {
        if !c.is_confirmed || !explained(c) || c.confirmed_at == c.calculated {
            continue;
        }
        let (Some(before), Some(now)) = (c.confirmed_at, c.calculated) else {
            continue;
        };
        let kind = ctx.catalog_item(&c.product_kind.id())?;
        let unit = kind.data::<ProductKindData>()?.unit;
        out.push(
            Notice::new(
                ExciseNotice::CorrectionBasisChanged,
                format!(
                    "{}, графа «{}»: коли ви підтверджували виправлення, програма рахувала {}, а тепер — {}. У звіті лишилося ваше число {}. Перевірте його",
                    kind.name,
                    c.report_column.label(),
                    unit.text(before),
                    unit.text(now),
                    unit.text(c.corrected)
                ),
            )
            .at(format!("{}[{i}]", ReportTables::F.corrections.name())),
        );
    }
    Ok(())
}
