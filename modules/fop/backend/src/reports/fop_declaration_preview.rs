//! «Декларація платника єдиного податку: розрахунок» `fop.declaration_preview`: the rows of the
//! declaration with a drill into the income book; printed by the form of the declaration
//! document (`documents::fop_declaration::print::fop_declaration_form`).

use module_sdk_ledger::format;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRow as TypedRow, ReportRowValues};

use super::params::{BookMode, DeclarationParams, IncomeBookParams, YearParams, value_of};
use super::{nz, payer_line, read_year, typed_row};
use crate::domain::calendar::roman;
use crate::domain::declaration::Meaning;
use crate::model::declaration_rows::fop;
use crate::model::status::Timeline;
use crate::model::visibility::for_single_tax;
use crate::queries::declaration::{self, Declaration, FixedAdvance};
use crate::queries::esv::EsvMonth;
use module_sdk_ledger::kernel::Year;

/// «Декларація платника єдиного податку: попередній розрахунок» — rows of the declaration with a
/// drill into the income book.
pub struct DeclarationPreview;

/// A row of the preview: the form line, its content and the amount.
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct PreviewRow {
    #[column(label = "Рядок")]
    line: Option<String>,
    #[column(label = "Показник")]
    label: Option<String>,
    #[column(label = "Сума, грн")]
    value: Option<Amount>,
}

impl PreviewRow {
    fn of(line: impl Into<String>, label: impl Into<String>) -> Self {
        PreviewRow {
            line: Some(line.into()),
            label: Some(label.into()),
            value: None,
        }
    }
}

impl DeclarationPreview {
    /// Report code.
    pub const CODE: &'static str = "fop.declaration_preview";
}

impl Report for DeclarationPreview {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            Self::CODE,
            "Декларація платника єдиного податку: розрахунок",
        )
        .params(DeclarationParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, year) = read_year(params)?;
        let period_field = DeclarationParams::F.period;
        let period = match module_sdk_ledger::report::params_object(params) {
            Ok(p) => DeclarationParams::read_draft(&p).strict()?.period,
            // saturate: params that are not an object choose no period — the error below names it
            Err(_) => None,
        }
        .ok_or_else(|| Error::field(period_field.name(), "Оберіть звітний період"))?;
        let d = declaration::declaration(ctx, &org, year, period)?;
        let t = Timeline::load(ctx, &org)?;
        let mut r = ReportResult::new(
            format!(
                "Декларація платника єдиного податку ({}) за {}",
                d.form.code(),
                d.period_label
            ),
            payer_line(ctx, &org, &t, year)?,
            PreviewRow::columns(),
        );
        r.rows.extend(form_rows(&d, org, year));
        r.rows.extend(d.advances.iter().map(advance_row));
        r.rows.extend(service_rows(&d));
        r.rows.push(deadline_row(&d, org, year));
        r.totals = typed_row(
            0,
            &PreviewRow {
                value: Some(d.get(Meaning::TaxPayable)),
                ..Default::default()
            },
        )
        .cells;
        Ok(r)
    }
}

/// The rows of the form; those of the income (01–08 in F0103309, 01–05 in J0103509) lead to the
/// income book, row 21 opens the months of ЄСВ.
fn form_rows(d: &Declaration, org: Id, year: Year) -> Vec<ReportRow> {
    let book = Drill::report(
        super::IncomeBook::CODE,
        value_of(&IncomeBookParams {
            year: YearParams::of(org, year),
            mode: Some(BookMode::Documents),
        }),
    );
    let mut rows = Vec::new();
    for l in d.rows.lines() {
        let line = PreviewRow {
            value: nz(l.value),
            ..PreviewRow::of(l.number, l.label)
        };
        let mut row = typed_row(0, &line);
        if l.income {
            row = row.drill(PreviewRow::F.value.name(), book.clone());
        }
        if !d.legal && l.code == fop::R21.as_str() {
            row = d.esv.iter().map(esv_row).fold(row, ReportRow::child);
        }
        rows.push(row);
    }
    rows
}

fn esv_row(e: &EsvMonth) -> ReportRow {
    let label = format!(
        "{}: база {} грн",
        e.period.label_ua(),
        format::amount(e.base)
    );
    let line = PreviewRow {
        value: nz(e.esv),
        ..PreviewRow::of(e.period.to_string(), label)
    };
    typed_row(1, &line)
}

/// The rows of розд. II / III of the form: the monthly single tax advances of group 1 / 2 by
/// quarter (графи 1–4; R02G1…G4, R03G1…G4 in the XML), as accrued, whether paid or not.
fn advance_row(a: &FixedAdvance) -> ReportRow {
    let label = format!(
        "Щомісячні авансові внески єдиного податку групи {}, {} квартал",
        a.group,
        roman(a.quarter)
    );
    let line = PreviewRow {
        value: nz(a.amount),
        ..PreviewRow::of(roman(a.group + 1), label)
    };
    typed_row(0, &line)
}

/// The months of row 22, the КВЕД and the number of employees.
fn service_rows(d: &Declaration) -> Vec<ReportRow> {
    let mut lines = Vec::new();
    if !d.ml_months.is_empty() {
        let months: Vec<String> = d.ml_months.iter().map(u32::to_string).collect();
        lines.push(PreviewRow::of(
            "22",
            format!(
                "Місяці, за які нараховано військовий збір: {}",
                months.join(", ")
            ),
        ));
    }
    let kveds: Vec<String> = d
        .kveds
        .iter()
        .map(|k| {
            let main = if k.main { " (основний)" } else { "" };
            format!("{} {}{main}", k.code, k.name)
        })
        .collect();
    // The КВЕД: row 10 of the service part in F0103309, row 4 of розд. I in J0103509.
    lines.push(PreviewRow::of(
        if d.legal { "4" } else { "10" },
        format!("Види діяльності: {}", kveds.join("; ")),
    ));
    if !d.legal {
        lines.push(PreviewRow::of(
            "9",
            format!("Кількість найманих працівників: {}", d.employees),
        ));
    }
    lines.iter().map(|line| typed_row(0, line)).collect()
}

/// The deadlines, with the way to the tax calendar.
fn deadline_row(d: &Declaration, org: Id, year: Year) -> ReportRow {
    let line = PreviewRow::of(
        "",
        format!(
            "Подати до {}, сплатити до {}",
            module_sdk_ledger::kernel::format_date_ua(d.submit),
            module_sdk_ledger::kernel::format_date_ua(d.pay)
        ),
    );
    typed_row(0, &line).drill(
        PreviewRow::F.label.name(),
        Drill::report(
            super::TaxCalendar::CODE,
            value_of(&YearParams::of(org, year)),
        ),
    )
}

/// Where the report appears in the menu, in order. Registered with the report as `Menu::place`: the
/// metadata do not place the type.
pub(crate) fn placements() -> [Placement; 1] {
    [Placement::new("reporting", "regulatory", 42)
        .label("Декларація ЄП: попередній розрахунок")
        .visible(for_single_tax())]
}
