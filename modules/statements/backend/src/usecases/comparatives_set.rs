//! `statements.comparatives.set {org, form, year, month?, column, edition?, lines:[{line, exact?,
//! presented?, comment?}], removed?:[line]}`: comparative figures of a form entered manually. `begin` is the balance
//! sheet on 31.12 of the previous year, `previous` the same period of the previous year (`month` is
//! the end of the period: 3, 6, 9 or 12). They take priority over the ledger.
//!
//! Without `removed` the `lines` replace the whole column, so an empty `lines` removes it. With
//! `removed` (codes of lines, possibly none) only the lines named change: `lines` are written,
//! `removed` are removed, and every other line stays as it was entered or imported.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::model::edition::{self, Edition, FormKind};
use crate::queries::store::{self, Comparative, ComparativeColumn, ComparativesKey};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct SetComparativesInput {
        org: ["required", "uuid"],
        form: ["required", "string"],
        year: ["required", "integer"],
        // not-a-norm: technical: a calendar constant, the last months of the quarters 3, 6, 9, 12
        month: [{"default": 12}, {"one_of": [3, 6, 9, 12]}],
        column: ["required", {"one_of": ComparativeColumn}],
        edition: ["string"],
        lines: ["required", {"list_of_objects": {
            line: ["trim", "required", "string"],
            exact: ["amount"],
            presented: ["number"],
            comment: ["trim", "string"],
        }}],
        removed: {"list_of": ["trim", "required", "string"]},
    }
}

pub struct ComparativesSet;

impl Command for ComparativesSet {
    const NAME: &'static str = "statements.comparatives.set";
    /// A method of the screen «Фінансова звітність: комплект і затвердження» that writes, so it
    /// needs `RUN` on the processor.
    const ACCESS: Access = Access::processor("statements.packageScreen", ProcAction::Run);
    const DESCRIPTION: &'static str =
        "Ввести порівняльні показники форми (на початок року або за попередній рік)";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("form", "Форма звітності"),
        ("year", "Рік"),
        ("month", "Місяць кінця періоду"),
        ("column", "Графа"),
        ("edition", "Видання форми"),
        ("lines", "Рядки"),
        ("lines.line", "Код рядка"),
        ("lines.exact", "Точне значення, грн"),
        ("lines.presented", "Подане значення, тис. грн"),
        ("lines.comment", "Коментар"),
        (
            "removed",
            "Прибрати рядки (з цим переліком, навіть порожнім, решта рядків графи лишається; без нього рядки замінюють усю графу)",
        ),
    ];
    /// The journal group: a setting of the statements.
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Reporting);
    /// It replaces the comparatives of a column of the form, or only the lines named.
    const EFFECT: WriteEffect = WriteEffect::Reporting;
    type Input = SetComparativesInput;
    /// The form and year written; the response is what the database holds for the form in that year
    /// after the save.
    type Output = super::FormYear;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Vec<Comparative>>()
    }

    fn respond(&self, done: &super::FormYear, ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(store::comparatives(
            ctx,
            &done.org,
            Some(done.form()?),
            done.year()?,
        )?)?)
    }

    fn execute(
        &self,
        input: SetComparativesInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<super::FormYear> {
        super::require_legal_org(ctx, &input.org)?;
        let year = super::check_year(input.year)?;
        let form = edition::form_code(&input.form).ok_or_else(|| {
            Error::field(
                "form",
                format!("Невідома форма фінансової звітності «{}»", input.form),
            )
        })?;
        let month: u32 = match input.month {
            // not-a-norm: technical: a calendar constant, the last months of the quarters 3, 6, 9,
            // 12
            3 => 3,
            6 => 6,
            9 => 9,
            _ => 12,
        };
        let to = chrono::NaiveDate::from_ymd_opt(year, month, 1)
            .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
            .and_then(|d| d.pred_opt())
            .ok_or_else(|| Error::field("year", "Некоректний період"))?;
        let ed = edition::select(form, to, input.edition.as_deref())
            .map_err(|e| Error::field("edition", e))?;
        let column = input.column.get();
        check_column(ed, column)?;
        let key = ComparativesKey {
            form,
            edition: &ed.edition,
            year,
            month: if column == ComparativeColumn::Begin {
                0
            } else {
                month
            },
            column: column.code(),
        };

        let mut lines = entered_lines(&input, ed, &key)?;

        if let Some(removed) = &input.removed {
            lines.extend(kept_lines(ctx, &input.org, ed, &key, &lines, removed)?);
        }
        store::set_comparatives(ctx, &input.org, &key, &lines)?;
        super::FormYear::of(*input.org, form, year, 0)
    }
}

/// A balance sheet compares with the beginning of the year, the other forms with the same period of
/// the previous year.
fn check_column(ed: &Edition, column: ComparativeColumn) -> Result<()> {
    let (expected, message) = match ed.kind {
        FormKind::Balance => (
            ComparativeColumn::Begin,
            "Для балансу порівняльна графа — «на початок звітного року» (begin)",
        ),
        FormKind::Income
        | FormKind::CashFlow
        | FormKind::CashFlowIndirect
        | FormKind::Equity
        | FormKind::Notes => (
            ComparativeColumn::Previous,
            "Для цієї форми порівняльна графа — «за аналогічний період попереднього року» (previous)",
        ),
    };
    if column != expected {
        return Err(Error::field("column", message));
    }
    Ok(())
}

/// The entered lines as comparatives of `key`, or the errors of all of them.
fn entered_lines(
    input: &SetComparativesInput,
    ed: &Edition,
    key: &ComparativesKey<'_>,
) -> Result<Vec<Comparative>> {
    let mut errors = Vec::new();
    let mut lines = Vec::new();
    for (i, l) in input.lines.iter().enumerate() {
        if ed.line(&l.line).is_none_or(|d| !d.has_value()) {
            errors.push(FieldError::new(
                format!("lines[{i}].line"),
                format!(
                    "Рядки, рядок {}: рядка {} немає у {}",
                    i + 1,
                    l.line,
                    ed.display()
                ),
            ));
            continue;
        }
        if l.exact.is_none() && l.presented.is_none() {
            errors.push(FieldError::new(
                format!("lines[{i}].exact"),
                format!(
                    "Рядки, рядок {}: вкажіть точне (грн) або подане (тис. грн) значення",
                    i + 1
                ),
            ));
            continue;
        }
        lines.push(Comparative {
            form: key.form.to_string(),
            edition: key.edition.to_string(),
            year: key.year,
            month: key.month,
            column: key.column.to_string(),
            line: l.line.clone(),
            exact: l.exact.map(|a| *a),
            presented: l
                .presented
                .map(|d| crate::queries::run::Thousands::as_filed(*d)),
            source: store::ComparativeSource::Manual,
            // saturate: a missing comment becomes an empty one
            comment: l.comment.clone().unwrap_or_default(),
        });
    }
    Error::check(errors)?;
    Ok(lines)
}

/// The stored comparatives of the column that neither the sent lines replace nor `removed` names.
fn kept_lines(
    ctx: &WriteCtx<'_>,
    org: &Id,
    ed: &Edition,
    key: &ComparativesKey<'_>,
    sent: &[Comparative],
    removed: &[String],
) -> Result<Vec<Comparative>> {
    let mut stored = store::comparatives(ctx, org, Some(key.form), key.year)?;
    stored.retain(|c| c.month == key.month && c.column == key.column);

    let errors = removed
        .iter()
        .enumerate()
        .filter_map(|(i, line)| {
            let message = if sent.iter().any(|c| c.line == *line) {
                format!("Рядок {line} надіслано і зі значенням, і на вилучення")
            } else if ed.line(line).is_none() && !stored.iter().any(|c| c.line == *line) {
                format!(
                    "Прибрати рядок {line} не можна: {} його не має",
                    ed.display()
                )
            } else {
                return None;
            };
            Some(FieldError::new(format!("removed[{i}]"), message))
        })
        .collect();
    Error::check(errors)?;

    stored.retain(|c| !removed.contains(&c.line) && !sent.iter().any(|s| s.line == c.line));

    // The same code may mean another set of accounts in another edition (1410, 2180), so lines of two
    // editions never stand in one column.
    if let Some(other) = stored
        .iter()
        .find(|c| !sent.is_empty() && c.edition != key.edition)
    {
        return Err(Error::field(
            "edition",
            format!(
                "Показники цієї графи внесено за виданням {}, а нові рядки — за виданням {}: рядки різних видань не поєднуються. Розкладіть усі показники за новим виданням і приберіть попередні",
                other.edition, key.edition
            ),
        ));
    }
    Ok(stored)
}
