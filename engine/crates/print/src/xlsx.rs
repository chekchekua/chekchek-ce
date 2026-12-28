//! Writes any report result to an XLSX workbook with [`rust_xlsxwriter`] (API checked against the
//! 0.102.0 sources):
//!
//! * the register details above the table: title, subtitle, «Підприємство: …, код ЄДРПОУ …»,
//!   «Сформовано: …» and, for a register with signatures, «Одиниця виміру: грн (суми)» (наказ МФУ
//!   № 356, п. 3 абз. 2 у ред. наказу № 408 — реквізити регістрів);
//! * a one- or two-tier header: a `Column.group` over adjacent columns is a merged cell, and a
//!   column without a group spans both tiers; the header repeats on every printed page and is
//!   frozen together with the first column;
//! * the tree rows in depth-first order, grouped (`group_rows`) with «+ / −» symbols above the
//!   children (`summaryBelow="0"`), the first column indented by level, group rows bold, at most 7
//!   levels (Excel's limit);
//! * numbers as numbers with formats (amounts `#,##0.00`, negative ones red), dates as dates,
//!   conditional formatting of rows and cells ([`CellStyle`]);
//! * the totals line «Разом» and, on request, the signatures «Склав» and «Головний бухгалтер».

use engine::report::CellStyle;
use engine::{Column, Error, PrintPartyExt, ReportResult, ReportRow, Result, RowStyle};
use kernel::Decimal;
use rust_xlsxwriter::{
    DocProperties, ExcelDateTime, Format, FormatAlign, FormatBorder, Workbook, Worksheet, XlsxError,
};
use serde_json::Value;

use crate::data::Signature;

/// MIME type of the workbook.
pub const CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// Maximum number of table rows in a workbook.
pub const MAX_ROWS: usize = 100_000;

/// Deepest level of rows (Excel groups rows up to 7 levels).
pub const MAX_LEVEL: u32 = 7;

/// Register details printed with the table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Requisites {
    /// Organization name; if empty, there is no «Підприємство» line.
    pub org_name: String,
    /// The organization code: ЄДРПОУ of a legal entity, РНОКПП of a ФОП; empty if there is none.
    pub code: String,
    /// How the code is named in the line «Підприємство» («код ЄДРПОУ», «РНОКПП» of a ФОП): the
    /// helper of a party, `Party::register_code_caption`.
    pub code_caption: String,
    /// «05.11.2026 10:42».
    pub generated_at: String,
    /// `(position, name)` of the person who drew up the register: the user who made the request.
    pub prepared_by: Option<(String, kernel::SignatoryName)>,
    /// Name of the chief accountant from the card of the organization (blank if the card has none);
    /// `None` leaves the line out: an entrepreneur without an accountant
    /// ([`crate::data::Signature::accountant`]).
    pub chief_accountant: Option<kernel::SignatoryName>,
    /// Print the signatures «Склав» and «Головний бухгалтер».
    pub signatures: bool,
}

/// Whether the report prints as a register with signatures: `ReportMeta.register_form` of a
/// ready register, or a run the report itself prints so (`Report::prints_as_register`: a
/// builder spec with `options.signatures`).
pub fn signatures_of(ctx: &engine::ReadCtx<'_>, code: &str, params: &Value) -> bool {
    if ctx.app().report_meta(code).is_some_and(|m| m.register_form) {
        return true;
    }
    ctx.app()
        .report(code)
        .is_ok_and(|r| r.prints_as_register(ctx, params))
}

/// «Склав»: the position and name of the requesting user; «Система» (CLI, samples) leaves the line
/// blank for a handwritten signature.
pub fn prepared_by(ctx: &engine::ReadCtx<'_>) -> Result<Option<(String, kernel::SignatoryName)>> {
    let actor = ctx.actor();
    if actor.is_system() {
        return Ok(None);
    }
    Ok(ctx
        .user_opt(&actor.user_id)?
        .map(|u| (u.position.clone(), kernel::SignatoryName::of_user(&u.name))))
}

/// Register details for a report run with `params`: the organization from `params.org` (name,
/// ЄДРПОУ, chief accountant), the time of drawing up and the signatures.
pub fn requisites(ctx: &engine::PrintCtx<'_>, code: &str, params: &Value) -> Result<Requisites> {
    let org = params
        .get("org")
        .and_then(Value::as_str)
        // saturate(input): the params of the report this call draws up (the report checked them
        // when it ran); without an organization the register is drawn up without one
        .and_then(|s| kernel::Id::parse(s.trim()).ok());
    let party = match org {
        Some(id) => match ctx.catalog_item_opt(&id)? {
            Some(item) if item.catalog_type == "organization" => {
                Some(ctx.organization(&id, ctx.today())?)
            }
            _ => None,
        },
        None => None,
    };
    let chief = match &party {
        Some(p) => Signature::accountant("", p).map(|s| s.name),
        None => Some(kernel::SignatoryName::BLANK),
    };
    Ok(Requisites {
        org_name: party
            .as_ref()
            .map(|p| p.full_name.clone())
            // saturate: a register without an organization has a blank organization name
            .unwrap_or_default(),
        // saturate: a register without an organization has a blank code
        code: party.as_ref().map(|p| p.code.clone()).unwrap_or_default(),
        code_caption: party
            .as_ref()
            .map(|p| p.register_code_caption().to_string())
            // saturate: a register without an organization names no code
            .unwrap_or_default(),
        generated_at: kernel::business_time::now()
            .format("%d.%m.%Y %H:%M")
            .to_string(),
        prepared_by: prepared_by(&ctx.read())?,
        chief_accountant: chief,
        signatures: signatures_of(&ctx.read(), code, params),
    })
}

fn xlsx_err(e: XlsxError) -> Error {
    Error::internal(format!("XLSX: {e}"))
}

fn number_format(col_type: &str) -> Option<&'static str> {
    Some(match col_type {
        "amount" => "#,##0.00;[Red]-#,##0.00",
        "qty" => "#,##0.000;[Red]-#,##0.000",
        "price" => "#,##0.00##",
        "rate" => "0.0000",
        "int" => "0",
        "date" => "dd.mm.yyyy",
        _ => return None,
    })
}

fn styled(mut f: Format, style: Option<CellStyle>) -> Format {
    match style {
        Some(CellStyle::Negative) => f = f.set_font_color("#FF0000"),
        Some(CellStyle::Bold) => f = f.set_bold(),
        Some(CellStyle::Highlight) => f = f.set_background_color("#FFF2CC"),
        Some(CellStyle::Muted) => f = f.set_font_color("#808080"),
        Some(CellStyle::Good) => f = f.set_font_color("#006100"),
        Some(CellStyle::Warning) => f = f.set_font_color("#9C5700"),
        None => {}
    }
    f
}

/// A number of a cell: amounts are strings of decimals (`"1200.00"`), counts are numbers. The
/// conversion to `f64` is exact for amounts up to 10¹³ with kopecks, enough to show them.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s
            .trim()
            .parse::<Decimal>()
            // saturate: a text that is not a decimal is not a number, and the cell is written as text
            .ok()
            // saturate: a decimal that does not fit f64 is not a number, and the cell is written as text
            .and_then(|d| f64::try_from(d).ok()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(true) => "Так".into(),
        Value::Bool(false) => "Ні".into(),
        other @ (Value::Number(_) | Value::Array(_) | Value::Object(_)) => other.to_string(),
    }
}

/// A sheet name: at most 31 characters, none of `[]:*?/\`.
pub fn sheet_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if "[]:*?/\\".contains(c) { ' ' } else { c })
        .collect();
    let trimmed: String = cleaned.trim().chars().take(31).collect();
    let trimmed = trimmed.trim().to_string();
    if trimmed.is_empty() {
        "Звіт".to_string()
    } else {
        trimmed
    }
}

/// A file name: `<name>_<date>.xlsx` of letters, digits, `_` and `-` only.
pub fn file_name(name: &str, date: Option<&str>) -> String {
    let clean = |s: &str| -> String {
        let mut out = String::new();
        for c in s.trim().chars() {
            if c.is_alphanumeric() || c == '-' {
                out.push(c);
            } else if !out.ends_with('_') {
                out.push('_');
            }
        }
        out.trim_matches('_').to_string()
    };
    let mut base = clean(name);
    if base.is_empty() {
        base = "report".into();
    }
    match date.map(clean).filter(|d| !d.is_empty()) {
        Some(d) => format!("{base}_{d}.xlsx"),
        None => format!("{base}.xlsx"),
    }
}

struct Sheet<'a> {
    ws: &'a mut Worksheet,
    columns: &'a [Column],
    row: u32,
    widths: Vec<usize>,
    rows_written: usize,
}

impl Sheet<'_> {
    /// The line of the totals, «Разом».
    fn totals(&mut self, totals: &engine::Row) -> Result<()> {
        for (i, c) in self.columns.iter().enumerate() {
            let total = totals.get(&c.key).cloned();
            let shown = match total {
                None if i == 0 => Some(Value::String("Разом".into())),
                _ => total,
            };
            self.cell(i, shown.as_ref(), true, 0, None, true)?;
        }
        self.row += 1;
        Ok(())
    }

    fn note_width(&mut self, col: usize, text: &str, indent: u8) {
        let w = text.chars().count() + usize::from(indent) * 2;
        if let Some(cur) = self.widths.get_mut(col) {
            *cur = (*cur).max(w.min(60));
        }
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "the style switches of a cell of the sheet (bold, a top border) of its two callers in this file"
    )]
    fn cell(
        &mut self,
        col: usize,
        value: Option<&Value>,
        bold: bool,
        indent: u32,
        style: Option<CellStyle>,
        top_border: bool,
    ) -> Result<()> {
        let c = &self.columns[col];
        let mut f = Format::new();
        if bold {
            f = f.set_bold();
        }
        if top_border {
            f = f.set_border_top(FormatBorder::Thin);
        }
        // The row level as the Excel indent (a byte: a deeper level gets the deepest indent); the
        // column width counts the same indent
        // saturate: a level beyond a byte is shown at the deepest Excel indent (see above).
        let indent = u8::try_from(indent).unwrap_or(u8::MAX);
        if indent > 0 {
            f = f.set_indent(indent);
        }
        if let Some(n) = number_format(&c.col_type) {
            f = f.set_num_format(n);
        }
        let f = styled(f, style);
        let r = self.row;
        let col16 = column(col)?;
        let Some(v) = value.filter(|v| !v.is_null()) else {
            if bold || top_border || style.is_some() {
                self.ws.write_blank(r, col16, &f).map_err(xlsx_err)?;
            }
            return Ok(());
        };
        match c.col_type.as_str() {
            "amount" | "qty" | "price" | "rate" | "int" => match number(v) {
                Some(n) => {
                    self.ws
                        .write_number_with_format(r, col16, n, &f)
                        .map_err(xlsx_err)?;
                    self.note_width(col, &text(v), 0);
                }
                None => {
                    let t = text(v);
                    self.ws
                        .write_string_with_format(r, col16, &t, &f)
                        .map_err(xlsx_err)?;
                    self.note_width(col, &t, 0);
                }
            },
            "date" => {
                let t = text(v);
                // saturate: a text that is not a date is not a date, and the cell is written as text
                match kernel::parse_date(&t).ok().and_then(|d| {
                    use chrono::Datelike;
                    ExcelDateTime::from_ymd(
                        u16::try_from(d.year()).ok()?,
                        u8::try_from(d.month()).ok()?,
                        u8::try_from(d.day()).ok()?,
                    )
                    // saturate: a date outside the range of Excel dates is not a date, and the cell is written as text
                    .ok()
                }) {
                    Some(d) => {
                        self.ws
                            .write_datetime_with_format(r, col16, d, &f)
                            .map_err(xlsx_err)?;
                        self.note_width(col, "00.00.0000", 0);
                    }
                    None => {
                        self.ws
                            .write_string_with_format(r, col16, &t, &f)
                            .map_err(xlsx_err)?;
                        self.note_width(col, &t, 0);
                    }
                }
            }
            _ => {
                let t = text(v);
                self.ws
                    .write_string_with_format(r, col16, &t, &f)
                    .map_err(xlsx_err)?;
                self.note_width(col, &t, indent);
            }
        }
        Ok(())
    }

    /// Writes rows with their children and groups the child rows.
    fn tree(&mut self, rows: &[ReportRow]) -> Result<()> {
        for r in rows {
            if self.rows_written >= MAX_ROWS {
                return Err(Error::business(format!(
                    "Звіт завеликий для вивантаження: понад {} рядків. Звузьте період або відбір",
                    "100\u{a0}000"
                )));
            }
            if r.level > MAX_LEVEL {
                return Err(Error::business(
                    "У звіті понад 7 рівнів групування — Excel стільки не згортає. Зменшіть кількість групувань",
                ));
            }
            let bold = r.style != RowStyle::Normal;
            for i in 0..self.columns.len() {
                let key = &self.columns[i].key;
                let style = r.cell_formats.get(key).copied().or(r.format);
                let indent = if i == 0 { r.level } else { 0 };
                self.cell(i, r.cells.get(key), bold, indent, style, false)?;
            }
            self.row += 1;
            self.rows_written += 1;
            if !r.children.is_empty() {
                let first = self.row;
                self.tree(&r.children)?;
                let last = self.row - 1;
                if last >= first {
                    #[expect(
                        clippy::wildcard_enum_match_arm,
                        reason = "the error enum of rust_xlsxwriter (dozens of variants): one has a message of its own for the accountant, every other is an internal error with its text"
                    )]
                    self.ws.group_rows(first, last).map_err(|e| match e {
                        XlsxError::MaxGroupLevelExceeded => Error::business(
                            "У звіті понад 7 рівнів групування — Excel стільки не згортає. Зменшіть кількість групувань",
                        ),
                        other => xlsx_err(other),
                    })?;
                }
            }
        }
        Ok(())
    }
}

/// Reorders the rows of a report as the client shows them, so that the XLSX of a sorted report
/// matches its CSV and print. [order] lists the index paths of the tree rows in screen order, as
/// the client names them (`0`, `0/2`, …: positions in the server's tree, as `visibleRows` of the
/// client names them). The client sorts by its own single rule and the server only follows it: the
/// children of every row are arranged in the order their paths appear in [order].
///
/// Returns `false` and leaves the rows unchanged if [order] does not name exactly the rows of the
/// tree, which happens when the report was formed again on different data (a document posted
/// between showing it and exporting). The workbook then keeps the server's order rather than a
/// half-sorted one.
pub fn apply_row_order(rows: &mut [ReportRow], order: &[String]) -> bool {
    fn count(rows: &[ReportRow]) -> usize {
        rows.iter().map(|r| 1 + count(&r.children)).sum()
    }
    fn path(prefix: &str, i: usize) -> String {
        if prefix.is_empty() {
            i.to_string()
        } else {
            format!("{prefix}/{i}")
        }
    }
    fn named(
        rows: &[ReportRow],
        prefix: &str,
        at: &std::collections::HashMap<&str, usize>,
    ) -> bool {
        rows.iter().enumerate().all(|(i, r)| {
            let p = path(prefix, i);
            at.contains_key(p.as_str()) && named(&r.children, &p, at)
        })
    }
    fn reorder(rows: &mut [ReportRow], prefix: &str, at: &std::collections::HashMap<&str, usize>) {
        for (i, r) in rows.iter_mut().enumerate() {
            let p = path(prefix, i);
            reorder(&mut r.children, &p, at);
        }
        // Every path is named ([named] checked it before): a level without one is left as it is.
        let keys: Option<Vec<usize>> = (0..rows.len())
            .map(|i| at.get(path(prefix, i).as_str()).copied())
            .collect();
        let Some(keys) = keys else {
            return;
        };
        let mut keyed: Vec<(usize, ReportRow)> = keys
            .into_iter()
            .zip(rows.iter_mut().map(std::mem::take))
            .collect();
        keyed.sort_by_key(|(key, _)| *key);
        for (slot, (_, row)) in rows.iter_mut().zip(keyed) {
            *slot = row;
        }
    }
    let at: std::collections::HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, p)| (p.as_str(), i))
        .collect();
    if at.len() != order.len() || order.len() != count(rows) || !named(rows, "", &at) {
        return false;
    }
    reorder(rows, "", &at);
    true
}

/// Builds the workbook of a report result.
pub fn report_to_xlsx(result: &ReportResult, req: &Requisites) -> Result<Vec<u8>> {
    let mut wb = Workbook::new();
    wb.set_properties(&DocProperties::new().set_title(&result.title));
    let ws = wb.add_worksheet();
    ws.set_name(sheet_name(&result.title)).map_err(xlsx_err)?;
    let columns = &result.columns;

    let header_top = heading(ws, result, req)? + 1;
    let row = columns_header(ws, header_top, columns)?;
    ws.set_repeat_rows(header_top, row - 1).map_err(xlsx_err)?;
    ws.set_freeze_panes(row, if columns.len() > 1 { 1 } else { 0 })
        .map_err(xlsx_err)?;
    ws.group_symbols_above(true);

    let mut sheet = Sheet {
        ws,
        columns,
        row,
        widths: columns
            .iter()
            .map(|c| c.label.chars().count().clamp(8, 30))
            .collect(),
        rows_written: 0,
    };
    sheet.tree(&result.rows)?;
    if !result.totals.is_empty() && !columns.is_empty() {
        sheet.totals(&result.totals)?;
    }
    let Sheet {
        ws, row, widths, ..
    } = sheet;

    if req.signatures {
        signatures(ws, row + 1, req)?;
    }
    for (i, w) in widths.iter().enumerate() {
        // saturate: a width beyond u32 (unreachable, as a width is capped at 60) gets the largest
        // column width, 62 with the padding
        let width = u32::try_from(*w + 2).unwrap_or(62);
        ws.set_column_width(column(i)?, width).map_err(xlsx_err)?;
    }
    if columns.len() > 6 {
        ws.set_landscape();
    }
    ws.set_print_fit_to_pages(1, 0);
    wb.save_to_buffer().map_err(xlsx_err)
}

/// The column `i` of a sheet.
fn column(i: usize) -> Result<u16> {
    u16::try_from(i).map_err(|_| Error::business("Забагато колонок для XLSX"))
}

/// The lines above the table: the title, the requisites and the notices. Returns the next row.
fn heading(ws: &mut Worksheet, result: &ReportResult, req: &Requisites) -> Result<u32> {
    let title_format = Format::new().set_bold().set_font_size(14);
    ws.write_string_with_format(0, 0, &result.title, &title_format)
        .map_err(xlsx_err)?;

    let mut lines = Vec::new();
    if !result.subtitle.is_empty() {
        lines.push(result.subtitle.clone());
    }
    if !req.org_name.is_empty() {
        lines.push(if req.code.is_empty() {
            format!("Підприємство: {}", req.org_name)
        } else {
            format!(
                "Підприємство: {}, {} {}",
                req.org_name, req.code_caption, req.code
            )
        });
    }
    if !req.generated_at.is_empty() {
        // A register (with signatures) names its unit of measure (наказ МФУ № 356, п. 3).
        lines.push(if req.signatures {
            format!(
                "Сформовано: {}. {}",
                req.generated_at,
                crate::registers::UNIT_LINE
            )
        } else {
            format!("Сформовано: {}", req.generated_at)
        });
    }

    let mut row: u32 = 1;
    for line in lines {
        ws.write_string(row, 0, line).map_err(xlsx_err)?;
        row += 1;
    }
    for n in &result.notices {
        ws.write_string_with_format(row, 0, &n.message, &Format::new().set_italic())
            .map_err(xlsx_err)?;
        row += 1;
    }
    Ok(row)
}

/// The labels of the columns from the row `top`; in two rows if some columns are in groups. Returns
/// the row after them.
fn columns_header(ws: &mut Worksheet, top: u32, columns: &[Column]) -> Result<u32> {
    let head = Format::new()
        .set_bold()
        .set_text_wrap()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_background_color("#F2F2F2");
    if columns.iter().all(|c| c.group.is_none()) {
        for (i, c) in columns.iter().enumerate() {
            ws.write_string_with_format(top, column(i)?, &c.label, &head)
                .map_err(xlsx_err)?;
        }
        return Ok(top + 1);
    }

    let mut at = 0;
    for run in columns.chunk_by(|a, b| a.group.is_some() && a.group == b.group) {
        let first = column(at)?;
        match run {
            [c] if c.group.is_none() => {
                ws.merge_range(top, first, top + 1, first, &c.label, &head)
                    .map_err(xlsx_err)?;
            }
            _ => group_header(ws, top, at, run, &head)?,
        }
        at += run.len();
    }
    Ok(top + 2)
}

/// The label of a group over the labels of its columns `run`, the first of which is the column `at`.
fn group_header(
    ws: &mut Worksheet,
    top: u32,
    at: usize,
    run: &[Column],
    head: &Format,
) -> Result<()> {
    let group = run.iter().find_map(|c| c.group.as_deref());
    if let Some(group) = group {
        if run.len() > 1 {
            ws.merge_range(
                top,
                column(at)?,
                top,
                column(at + run.len() - 1)?,
                group,
                head,
            )
        } else {
            ws.write_string_with_format(top, column(at)?, group, head)
        }
        .map_err(xlsx_err)?;
    }
    for (k, c) in run.iter().enumerate() {
        ws.write_string_with_format(top + 1, column(at + k)?, &c.label, head)
            .map_err(xlsx_err)?;
    }
    Ok(())
}

/// The lines for the signatures of a register, from the row `row`.
fn signatures(ws: &mut Worksheet, row: u32, req: &Requisites) -> Result<()> {
    const BLANK: &str = "____________";
    // An unknown name stays blank, to be written in by hand.
    let unnamed = kernel::SignatoryName::BLANK;
    let (position, name) = match &req.prepared_by {
        Some((position, name)) if !position.is_empty() => (position.as_str(), name),
        Some((_, name)) => (BLANK, name),
        None => (BLANK, &unnamed),
    };
    let prepared = format!("Склав: {position} {BLANK} {name}");
    ws.write_string(row, 0, prepared.trim_end())
        .map_err(xlsx_err)?;

    if let Some(name) = &req.chief_accountant {
        let accountant = format!("Головний бухгалтер {BLANK} {name}");
        ws.write_string(row + 2, 0, accountant.trim_end())
            .map_err(xlsx_err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `decimal` report column (the rate of a norm, a power) goes to XLSX as a string without a
    /// number format, and to PDF as its text. The help lists this as a limitation of «Конструктор
    /// звітів»; the test pins it until such a column becomes a number.
    #[test]
    fn a_decimal_column_is_text_in_xlsx_and_pdf() {
        assert_eq!(number_format("decimal"), None);
        assert!(number_format("rate").is_some());
        // PDF: the text as it came, not a number of the locale
        assert_eq!(
            crate::generic::report_cell("decimal", &serde_json::json!("0.0125")),
            "0.0125"
        );
    }

    #[test]
    fn names_of_sheets_and_files_are_safe() {
        assert_eq!(
            sheet_name("Обороти: 36 [I кв.]/2025?"),
            "Обороти  36  I кв.  2025"
        );
        assert_eq!(sheet_name("  "), "Звіт");
        assert_eq!(sheet_name(&"Я".repeat(40)).chars().count(), 31);
        assert_eq!(
            file_name("Покупці за кварталами", Some("2025-06-30")),
            "Покупці_за_кварталами_2025-06-30.xlsx"
        );
        assert_eq!(file_name("trial_balance", None), "trial_balance.xlsx");
        assert_eq!(file_name("«»", Some("")), "report.xlsx");
    }

    fn named(label: &str) -> ReportRow {
        ReportRow::new(0).cell("row", label)
    }

    fn labels(rows: &[ReportRow]) -> Vec<String> {
        let mut out = Vec::new();
        for r in rows {
            out.push(text(r.cells.get("row").unwrap_or(&Value::Null)));
            out.extend(labels(&r.children));
        }
        out
    }

    #[test]
    fn the_rows_follow_the_order_of_the_screen() {
        let mut rows = vec![
            named("36").child(named("361")).child(named("362")),
            named("63").child(named("631")),
            named("Разом"),
        ];
        let order: Vec<String> = ["1", "1/0", "0", "0/1", "0/0", "2"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert!(apply_row_order(&mut rows, &order));
        assert_eq!(labels(&rows), ["63", "631", "36", "362", "361", "Разом"]);
    }

    #[test]
    fn an_order_of_other_rows_leaves_the_order_of_the_server() {
        let fresh = || vec![named("36").child(named("361")), named("63")];
        let as_formed = labels(&fresh());
        for order in [
            vec!["1", "0"],               // a row less
            vec!["1", "0", "0/0", "0/1"], // a row more
            vec!["1", "0", "0/5"],        // a row that is not there
            vec!["1", "0", "0"],          // a row twice
        ] {
            let mut rows = fresh();
            let order: Vec<String> = order.iter().map(|s| (*s).to_string()).collect();
            assert!(!apply_row_order(&mut rows, &order), "{order:?}");
            assert_eq!(labels(&rows), as_formed, "{order:?}");
        }
    }

    #[test]
    fn numbers_of_cells_are_read_from_decimal_strings() {
        assert_eq!(number(&Value::String("1200.50".into())), Some(1200.5));
        assert_eq!(number(&serde_json::json!(3)), Some(3.0));
        assert_eq!(number(&Value::String("x".into())), None);
        assert_eq!(number_format("amount"), Some("#,##0.00;[Red]-#,##0.00"));
        assert_eq!(number_format("string"), None);
    }
}
