//! The fields of «Звіт № 1-ОП»: the header (рядки 01–04), the three sections of the form and the
//! working tables — what each item gave, the operations whose column the accountant chooses, the
//! corrections of cells and what keeps the report from being ready.

use module_sdk_ledger::kernel::{Exact, Period};
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::links::Mentions;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDoc, DocFields, DocTables, DocTotals, FieldEnum, Link, Ref};

use crate::domain::columns::{Cells, Column};
use crate::domain::volume::VolumeUnit;
use crate::model::catalogs::ProductKind;
use crate::model::licences::WholesaleGoods;

module_sdk_ledger::document_kind!(
    /// «Звіт № 1-ОП».
    pub TurnoverReport = "excise.turnover_report"
);
module_sdk_ledger::typed_document!(TurnoverReport => header = ReportHeader, tables = ReportTables, totals = ReportTotals);

/// A section of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// The balances and the turnover.
    Turnover,
    Parties,
    /// The places of storage.
    Places,
}

impl Section {
    /// The number of the section on the form.
    pub fn code(self) -> &'static str {
        match self {
            Section::Turnover => "I",
            Section::Parties => "II",
            Section::Places => "III",
        }
    }
}

/// The type of the report (рядок 01).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportKind {
    #[value(code = "REPORTING", label = "Звітний")]
    Reporting,
    /// Replaces the report filed before, until the deadline.
    #[value(code = "NEW_REPORTING", label = "Звітний новий")]
    NewReporting,
    /// Corrects the report after the deadline.
    #[value(code = "CLARIFYING", label = "Уточнений")]
    Clarifying,
}

/// The header.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReportHeader {
    #[field(label = "Звітний місяць")]
    pub month: Period,
    #[field(
        label = "Тип звіту",
        default_value(json!(ReportKind::Reporting.code())),
        hint = "До граничного строку поданий звіт замінює «Звітний новий», після строку — «Уточнений»"
    )]
    pub report_kind: ReportKind,
    #[field(
        label = "Порядковий номер уточненого",
        plain,
        hint = "Рядок 01.4",
        visible_when(module_sdk_ledger::meta::Condition::field_in(Self::F.report_kind, &[ReportKind::Clarifying.code()]))
    )]
    pub clarifying_number: Option<i64>,
    #[field(
        label = "Реєстраційний номер звіту, який уточнюють",
        hint = "Рядок 03",
        visible_when(module_sdk_ledger::meta::Condition::field_in(Self::F.report_kind, &[ReportKind::Clarifying.code()]))
    )]
    pub corrected_number: Option<String>,
    #[field(
        label = "Реєстраційний номер попереднього уточненого",
        hint = "Рядок 04, якщо цей місяць уже уточнювали",
        visible_when(module_sdk_ledger::meta::Condition::field_in(Self::F.report_kind, &[ReportKind::Clarifying.code()]))
    )]
    pub previous_number: Option<String>,
    #[field(
        label = "Подано",
        hint = "Дата подання до ДПС. Після неї числа звіту не змінюються, а календар більше про нього не нагадує"
    )]
    pub submitted_on: Option<Date>,
    #[field(
        label = "Реєстраційний номер з квитанції",
        hint = "Потрібен, якщо звіт доведеться уточнювати"
    )]
    pub receipt_number: Option<String>,
}

/// A row of section I: графи 1–14. The program does not keep goods in custody (графи 6, 13.1, 13.2).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TurnoverRow {
    #[field(label = "Вид продукції", read_only)]
    pub product_kind: Ref<ProductKind>,
    #[field(label = "Одиниця", read_only)]
    pub unit: VolumeUnit,
    #[field(label = "4. Залишок на початок", read_only)]
    pub opening: Exact,
    #[field(label = "5.1. Ввезено", read_only)]
    pub imported: Exact,
    #[field(label = "5.2. Придбано в Україні", read_only)]
    pub purchased: Exact,
    #[field(label = "7. Повернуто постачальникам", read_only)]
    pub supplier_return: Exact,
    #[field(
        label = "7. З них нерезидентам",
        read_only,
        hint = "Частина графи 7, повернута постачальникам за кордон: для неї у примітках зазначають митний режим"
    )]
    pub returned_abroad: Exact,
    #[field(label = "8.1. Оптовим продавцям", read_only)]
    pub to_wholesale: Exact,
    #[field(label = "8.2. Роздрібним продавцям", read_only)]
    pub to_retail: Exact,
    #[field(label = "8.3. Іншим", read_only)]
    pub to_others: Exact,
    #[field(label = "8.4. Вивезено", read_only)]
    pub exported: Exact,
    #[field(label = "9. У власні магазини", read_only)]
    pub own_shops: Exact,
    #[field(label = "10. Повернуто", read_only)]
    pub returned: Exact,
    #[field(label = "11. Повернуто з вивезеного", read_only)]
    pub reimported: Exact,
    #[field(label = "12. Втрачено", read_only)]
    pub lost: Exact,
    #[field(
        label = "13. Залишок на кінець",
        read_only,
        hint = "За формулою звіту: 4 + 5 − 7 − 8 − 9 + 10 + 11 − 12"
    )]
    pub closing: Exact,
    #[field(
        label = "Залишок за складом",
        read_only,
        hint = "Скільки товару на оптових складах на останній день місяця"
    )]
    pub in_stock: Exact,
    #[field(
        label = "Різниця",
        read_only,
        hint = "Залишок за складом мінус графа 13. Її дає округлення клітинок, або документи змінено після поданого звіту"
    )]
    pub difference: Exact,
    #[field(
        label = "Початок за складом",
        read_only,
        hint = "Скільки товару було на оптових складах на початок місяця. Графа 4 — із попереднього звіту"
    )]
    pub opening_in_stock: Exact,
    #[field(
        label = "14. Примітки",
        hint = "Митний режим для ввезеного й вивезеного, обставини втрат. Обставини програма пише сама й оновлює, доки ви не змінили примітку"
    )]
    pub row_note: Option<String>,
    /// The note the program made, to tell it from the accountant's.
    #[field(label = "Примітка за документами", read_only, hidden)]
    pub calculated_note: Option<String>,
}

impl TurnoverRow {
    /// Whether the accountant wrote графа 14.
    pub fn has_own_note(&self) -> bool {
        let is_blank = self.row_note.as_deref().is_none_or(|n| n.trim().is_empty());
        !is_blank && self.row_note != self.calculated_note
    }

    /// The cells of the row by column.
    pub fn cells(&self) -> Cells {
        let mut cells = Cells::default();
        for column in Column::ALL.iter().copied() {
            cells.set(column, self.cell(column));
        }
        cells
    }

    /// The volume of a column.
    pub fn cell(&self, column: Column) -> Exact {
        match column {
            Column::Opening => self.opening,
            Column::Imported => self.imported,
            Column::Purchased => self.purchased,
            Column::SupplierReturn => self.supplier_return,
            Column::ToWholesale => self.to_wholesale,
            Column::ToRetail => self.to_retail,
            Column::ToOthers => self.to_others,
            Column::Exported => self.exported,
            Column::OwnShops => self.own_shops,
            Column::Returned => self.returned,
            Column::Reimported => self.reimported,
            Column::Lost => self.lost,
        }
    }
}

/// A row of section II: графи 1–9.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PartyRow {
    #[field(label = "1. Постачальник", read_only)]
    pub supplier_name: Option<String>,
    #[field(label = "2. Код постачальника", read_only)]
    pub supplier_code: Option<String>,
    #[field(label = "3. Отримувач", read_only)]
    pub recipient_name: Option<String>,
    #[field(label = "4. Код отримувача", read_only)]
    pub recipient_code: Option<String>,
    #[field(label = "5–7. Вид продукції", read_only)]
    pub product_kind: Ref<ProductKind>,
    #[field(label = "6. Одиниця", read_only)]
    pub unit: VolumeUnit,
    #[field(label = "8. Обсяг", read_only)]
    pub volume: Exact,
    #[field(
        label = "Графа розділу I",
        read_only,
        hint = "Де цей обсяг показано в розділі I"
    )]
    pub turnover_column: Column,
    #[field(label = "9. Примітки", read_only)]
    pub row_note: Option<String>,
}

/// A row of section III: графи 1, 3–6.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PlaceRow {
    #[field(label = "Склад", read_only)]
    pub warehouse: Ref<Warehouse>,
    #[field(label = "1. Номер місця зберігання", read_only)]
    pub place_number: Option<String>,
    #[field(label = "3–5. Вид продукції", read_only)]
    pub product_kind: Ref<ProductKind>,
    #[field(label = "4. Одиниця", read_only)]
    pub unit: VolumeUnit,
    #[field(label = "6. Обсяг", read_only)]
    pub volume: Exact,
}

/// An item of the report, in the units of its accounting.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ItemRow {
    #[field(label = "Номенклатура", read_only)]
    pub item: Ref<Item>,
    #[field(label = "Вид продукції", read_only)]
    pub product_kind: Option<Ref<ProductKind>>,
    #[field(
        label = "В одиниці",
        read_only,
        hint = "Літрів, штук або кілограмів нетто в одиниці товару — з картки"
    )]
    pub unit_content: Option<Exact>,
    #[field(label = "На початок", read_only)]
    pub opening_qty: Qty,
    #[field(label = "Надійшло на склади", read_only)]
    pub received_qty: Qty,
    #[field(label = "Вибуло зі складів", read_only)]
    pub issued_qty: Qty,
    #[field(label = "На кінець", read_only)]
    pub closing_qty: Qty,
}

/// An operation the form has no column for: the program proposes one, the accountant chooses.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ChoiceRow {
    #[field(label = "Документ", read_only)]
    pub document: Link<Mentions, AnyDoc>,
    #[field(label = "Операція", read_only)]
    pub operation_kind: String,
    #[field(label = "Вид продукції", read_only)]
    pub product_kind: Ref<ProductKind>,
    #[field(label = "Надійшло на склад", read_only)]
    pub is_received: bool,
    #[field(label = "Обсяг", read_only)]
    pub volume: Exact,
    #[field(label = "Пропозиція програми", read_only)]
    pub proposed_column: Option<Column>,
    #[field(
        label = "Графа",
        hint = "Акт не називає графи для такої операції, тож виберіть її самі. Без графи й примітки звіт не провести"
    )]
    pub chosen_column: Option<Column>,
    #[field(label = "Примітка")]
    pub row_note: Option<String>,
}

impl ChoiceRow {
    /// The chosen column, when it fits the operation and the accountant explained it: only then the
    /// operation enters the report.
    pub fn explained(&self) -> Option<(Column, &str)> {
        let column = self.chosen_column.filter(|c| c.fits(self.is_received))?;
        let note = self.row_note.as_deref()?;
        (!note.trim().is_empty()).then_some((column, note))
    }
}

/// A correction of a cell of section I. It works only when confirmed.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CorrectionRow {
    #[field(label = "Вид продукції")]
    pub product_kind: Ref<ProductKind>,
    #[field(label = "Графа")]
    pub report_column: Column,
    #[field(label = "Розраховано", read_only)]
    pub calculated: Option<Exact>,
    #[field(label = "Виправлено на")]
    pub corrected: Exact,
    #[field(label = "Пояснення")]
    pub explanation: Option<String>,
    #[field(
        label = "Підтверджено",
        hint = "Без позначки виправлення у звіт не йде"
    )]
    pub is_confirmed: bool,
    #[field(
        label = "Розраховано під час підтвердження",
        read_only,
        hint = "Якщо документи змінились, програма виправлення не стирає, а попереджає"
    )]
    pub confirmed_at: Option<Exact>,
    #[field(label = "Запропонувала програма", read_only)]
    pub is_proposed: bool,
}

/// A licence of рядок 10.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LicenceLine {
    #[field(label = "Що продають оптом", read_only)]
    pub licence_goods: WholesaleGoods,
    #[field(label = "10. Реєстраційний номер ліцензії", read_only)]
    pub registration_number: Option<String>,
}

/// What keeps the report from being ready.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ObstacleRow {
    #[field(label = "Що виправити", read_only)]
    pub obstacle: String,
}

/// The tables.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ReportTables {
    #[table(label = "Що перешкоджає подати")]
    pub obstacles: Vec<ObstacleRow>,
    #[table(label = "Розділ I. Залишки й обіг")]
    pub turnover: Vec<TurnoverRow>,
    #[table(label = "Розділ II. Контрагенти")]
    pub parties: Vec<PartyRow>,
    #[table(label = "Розділ III. Місця зберігання")]
    pub places: Vec<PlaceRow>,
    #[table(label = "Ліцензії")]
    pub licences: Vec<LicenceLine>,
    #[table(label = "Операції без графи")]
    pub choices: Vec<ChoiceRow>,
    #[table(label = "Виправлення клітинок")]
    pub corrections: Vec<CorrectionRow>,
    #[table(label = "Розшифровка за товарами")]
    pub items: Vec<ItemRow>,
}

/// The totals.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ReportTotals {
    #[field(label = "Рядків у розділі I", default)]
    pub kinds_count: i64,
    #[field(label = "Перешкод", default)]
    pub obstacles_count: i64,
}
