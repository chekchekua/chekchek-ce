//! The tabs of «Обороти до початку обліку» for the forms of the year that neither the turnovers of
//! classes 7–9 nor the opening balances can fill: the tax differences (the appendices РІ and АМ of
//! the profit tax return, ПКУ п. 137.4 — cumulative from 1 January) and the movements of the year
//! in form № 5 (наказ Мінфіну № 302).

use kernel::Amount;

use super::super::{path, row_msg};
use crate::accounting::year_frame::{PreStartNote, PreStartTaxDifference};
use crate::document::Document;
use crate::error::{FieldError, Result};
use crate::typed::{DocFields, FieldEnum, FieldSet, TableId};

use super::PreStartTurnoversTables;

/// The figure of the appendix РІ or АМ that the months before the start of the books bring in.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxDifferenceKind {
    #[value(
        code = "ACCOUNTING_DEPRECIATION",
        label = "РІ 1.1.1 Амортизація за бухгалтерським обліком"
    )]
    AccountingDepreciation,
    #[value(
        code = "IMPAIRMENT",
        label = "РІ 1.1.1.1 Уцінка і втрати від зменшення корисності"
    )]
    Impairment,
    #[value(
        code = "DISPOSED_BOOK_VALUE",
        label = "РІ 1.1.2 Залишкова вартість вибулих об'єктів за бухгалтерським обліком"
    )]
    DisposedBookValue,
    #[value(
        code = "NON_PRODUCTION_BOOK_VALUE",
        label = "РІ 1.1.3 Залишкова вартість невиробничих об'єктів"
    )]
    NonProductionBookValue,
    #[value(
        code = "TAX_DEPRECIATION",
        label = "РІ 1.2.1 АМ Амортизація за податковим обліком (додаток АМ, графа 5)"
    )]
    TaxDepreciation,
    #[value(
        code = "REVALUATION_GAIN",
        label = "РІ 1.2.1.1 Дооцінка в межах попередньої уцінки"
    )]
    RevaluationGain,
    #[value(
        code = "IMPAIRMENT_REVERSAL",
        label = "РІ 1.2.1.2 Відновлення корисності в межах попередніх втрат"
    )]
    ImpairmentReversal,
    #[value(
        code = "DISPOSED_TAX_VALUE",
        label = "РІ 1.2.2 Залишкова вартість вибулих об'єктів за податковим обліком"
    )]
    DisposedTaxValue,
    #[value(
        code = "NON_PRODUCTION_SOLD",
        label = "РІ 1.2.3 Вартість проданих невиробничих об'єктів"
    )]
    NonProductionSold,
    #[value(
        code = "PROVISIONS_FORMED",
        label = "РІ 2.1.1 Витрати на формування забезпечень"
    )]
    ProvisionsFormed,
    #[value(
        code = "DOUBTFUL_FORMED",
        label = "РІ 2.1.2 Витрати на формування резерву сумнівних боргів"
    )]
    DoubtfulFormed,
    #[value(
        code = "WRITTEN_OFF_OVER_RESERVE",
        label = "РІ 2.1.3 Списання дебіторської заборгованості понад резерв"
    )]
    WrittenOffOverReserve,
    #[value(
        code = "PROVISIONS_USED",
        label = "РІ 2.2.1 Витрати за рахунок забезпечень"
    )]
    ProvisionsUsed,
    #[value(
        code = "PROVISIONS_RELEASED",
        label = "РІ 2.2.1.1 Зменшення забезпечень з віднесенням на доходи"
    )]
    ProvisionsReleased,
    #[value(
        code = "DOUBTFUL_RELEASED",
        label = "РІ 2.2.2 Зменшення резерву сумнівних боргів"
    )]
    DoubtfulReleased,
    #[value(
        code = "WRITTEN_OFF_BAD",
        label = "РІ 2.2.3 Списана безнадійна заборгованість (пп. 14.1.11)"
    )]
    WrittenOffBad,
    #[value(
        code = "SINGLE_TAX_PURCHASES",
        label = "РІ 3.1.15 Придбано в платників єдиного податку (уся вартість)"
    )]
    SingleTaxPurchases,
    #[value(
        code = "TAX_VALUE_BEGIN",
        label = "АМ графа 3 Податкова вартість групи на 1 січня"
    )]
    TaxValueBegin,
}

impl TaxDifferenceKind {
    /// The appendix АМ has the figure by tax group.
    pub fn by_tax_group(self) -> bool {
        matches!(
            self,
            TaxDifferenceKind::TaxDepreciation | TaxDifferenceKind::TaxValueBegin
        )
    }
}

/// A row of the appendix АМ: a tax group of ПКУ пп. 138.3.3 or п. 138.3.4 that has one.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaxAssetGroup {
    #[value(
        code = "2",
        label = "Група 2 — капітальні витрати на поліпшення земель"
    )]
    Land,
    #[value(
        code = "3",
        label = "Група 3 — будівлі, споруди, передавальні пристрої"
    )]
    Buildings,
    #[value(code = "4", label = "Група 4 — машини та обладнання")]
    Machines,
    #[value(code = "5", label = "Група 5 — транспортні засоби")]
    Vehicles,
    #[value(code = "6", label = "Група 6 — інструменти, прилади, інвентар, меблі")]
    Tools,
    #[value(code = "7", label = "Група 7 — тварини")]
    Animals,
    #[value(code = "8", label = "Група 8 — багаторічні насадження")]
    Plantings,
    #[value(code = "9", label = "Група 9 — інші основні засоби")]
    Other,
    #[value(code = "12", label = "Група 12 — тимчасові (нетитульні) споруди")]
    Temporary,
    #[value(code = "14", label = "Група 14 — інвентарна тара")]
    Containers,
    #[value(code = "15", label = "Група 15 — предмети прокату")]
    Hire,
    #[value(code = "16", label = "Група 16 — довгострокові біологічні активи")]
    Biological,
    #[value(
        code = "NMA1",
        label = "НМА група 1 — права користування природними ресурсами"
    )]
    NaturalRights,
    #[value(code = "NMA2", label = "НМА група 2 — права користування майном")]
    PropertyRights,
    #[value(code = "NMA3", label = "НМА група 3 — права на комерційні позначення")]
    Trademarks,
    #[value(
        code = "NMA4",
        label = "НМА група 4 — права на об'єкти промислової власності"
    )]
    Industrial,
    #[value(
        code = "NMA5",
        label = "НМА група 5 — авторське право та суміжні з ним права"
    )]
    Copyright,
    #[value(code = "NMA6", label = "НМА група 6 — інші нематеріальні активи")]
    OtherIntangible,
}

impl TaxAssetGroup {
    /// The code of the group on the card of an asset. Group 3 has three of them on the card and one
    /// row of the appendix.
    pub fn card_code(self) -> &'static str {
        match self {
            TaxAssetGroup::Land => "2",
            TaxAssetGroup::Buildings => "3.1",
            TaxAssetGroup::Machines => "4",
            TaxAssetGroup::Vehicles => "5",
            TaxAssetGroup::Tools => "6",
            TaxAssetGroup::Animals => "7",
            TaxAssetGroup::Plantings => "8",
            TaxAssetGroup::Other => "9",
            TaxAssetGroup::Temporary => "12",
            TaxAssetGroup::Containers => "14",
            TaxAssetGroup::Hire => "15",
            TaxAssetGroup::Biological => "16",
            TaxAssetGroup::NaturalRights => "NMA1",
            TaxAssetGroup::PropertyRights => "NMA2",
            TaxAssetGroup::Trademarks => "NMA3",
            TaxAssetGroup::Industrial => "NMA4",
            TaxAssetGroup::Copyright => "NMA5",
            TaxAssetGroup::OtherIntangible => "NMA6",
        }
    }
}

/// A row of «Податкові різниці»: a figure of the appendix РІ or АМ from 1 January to the day before
/// the start of the books. A zero says that there was no such difference.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TaxDifferenceLine {
    #[field(label = "Рядок додатка")]
    pub annex_row: TaxDifferenceKind,
    #[field(
        label = "Податкова група (пп. 138.3.3, п. 138.3.4 ПКУ)",
        hint = "Лише для рядків додатка АМ: амортизація і вартість — за групами"
    )]
    pub tax_group: Option<TaxAssetGroup>,
    #[field(label = "Сума", hint = "0 — такої різниці не було")]
    pub amount: Amount,
}

/// A row of «Примітки (форма № 5)»: a cell of form № 5 from 1 January to the day before the start
/// of the books, or its state on 1 January.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct NoteLine {
    #[field(
        label = "Рядок ф. № 5",
        hint = "Код рядка, наприклад 130; підсумкові рядки програма рахує сама"
    )]
    pub note_row: String,
    #[field(
        label = "Графа",
        hint = "Номер графи: рух за рік або залишок на початок року"
    )]
    pub column: String,
    #[field(label = "Сума", hint = "0 — руху не було")]
    pub amount: Amount,
}

pub(super) const TAX_DIFFERENCES: TableId<TaxDifferenceLine, PreStartTurnoversTables> =
    PreStartTurnoversTables::F.tax_differences;
pub(super) const NOTES: TableId<NoteLine, PreStartTurnoversTables> =
    PreStartTurnoversTables::F.notes;

/// Rows of «Податкові різниці» and «Примітки (форма № 5)»: no negative figure of an appendix, the
/// tax group for the rows of АМ and only for them, the codes of form № 5 as numbers.
pub(super) fn check_rows(doc: &Document, errors: &mut Vec<FieldError>) -> Result<()> {
    check_tax_differences(doc, errors)?;
    check_notes(doc, errors)
}

fn check_tax_differences(doc: &Document, errors: &mut Vec<FieldError>) -> Result<()> {
    let (name, label) = (TAX_DIFFERENCES.name(), TAX_DIFFERENCES.label());
    let f = TaxDifferenceLine::F;
    for (i, row) in doc.rows(name).iter().enumerate() {
        let line = TaxDifferenceLine::read_draft(row).strict()?;
        if line.amount.is_some_and(|a| a.is_negative()) {
            errors.push(FieldError::new(
                path(name, i, f.amount.name()),
                row_msg(
                    label,
                    i,
                    "сума не може бути від'ємною: збільшує чи зменшує вона результат, визначає рядок додатка",
                ),
            ));
        }

        // The required-field check reports a blank row.
        let Some(kind) = line.annex_row else { continue };
        let problem = match (kind.by_tax_group(), line.tax_group) {
            (true, None) => "вкажіть податкову групу: додаток АМ складають за групами",
            (false, Some(_)) => "податкова група — лише для рядків додатка АМ",
            (true, Some(_)) | (false, None) => continue,
        };
        errors.push(FieldError::new(
            path(name, i, f.tax_group.name()),
            row_msg(label, i, problem),
        ));
    }
    Ok(())
}

fn check_notes(doc: &Document, errors: &mut Vec<FieldError>) -> Result<()> {
    let (name, label) = (NOTES.name(), NOTES.label());
    let f = NoteLine::F;
    for (i, row) in doc.rows(name).iter().enumerate() {
        let line = NoteLine::read_draft(row).strict()?;
        for (field, value, what) in [
            (
                f.note_row.name(),
                &line.note_row,
                "код рядка форми № 5 — три чи чотири цифри",
            ),
            (
                f.column.name(),
                &line.column,
                "номер графи форми № 5 — одна чи дві цифри",
            ),
        ] {
            let digits = if field == f.note_row.name() {
                3..=4
            } else {
                1..=2
            };
            // The required-field check reports a blank cell.
            let Some(text) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) else {
                continue;
            };
            if !digits.contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_digit()) {
                errors.push(FieldError::new(
                    path(name, i, field),
                    row_msg(label, i, what),
                ));
            }
        }
    }
    Ok(())
}

impl From<TaxDifferenceLine> for PreStartTaxDifference {
    fn from(l: TaxDifferenceLine) -> Self {
        PreStartTaxDifference {
            kind: l.annex_row,
            group: l.tax_group,
            amount: l.amount,
        }
    }
}

impl From<NoteLine> for PreStartNote {
    fn from(l: NoteLine) -> Self {
        PreStartNote {
            row: l.note_row.trim().to_string(),
            column: l.column.trim().to_string(),
            amount: l.amount,
        }
    }
}
