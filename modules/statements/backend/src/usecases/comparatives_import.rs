//! `statements.comparatives.import {org, base64, replaceEntered?}`: imports the XML of the previous year's
//! statements that another program filed (J0901107, J0901205, J0900108, J0900207, J0900904): the
//! balance at the end of the year becomes the column «на початок звітного року», and the income
//! statement and the cash flow become «за аналогічний період попереднього року».
//!
//! The import replaces every line of the columns it fills. The answer lists the lines entered by hand
//! that it replaced; with `replaceEntered: false` it refuses instead and says how many there are.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::Code;
use serde::Serialize;

use crate::model::edition;
use crate::queries::store::{self, Comparative};
use crate::regforms::import::{entered_before, file_of, read_filed, store_imported};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ImportComparativesInput {
        org: ["required", "uuid"],
        base64: ["required", "string"],
        replaceEntered: ["boolean"],
    }
}

/// The import response: the file's form and period, the number of comparatives stored and the
/// year's imported comparatives as the database holds them.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "StatementsImported")]
pub struct ImportedOutput {
    /// The DPS code of the filed form (`J0901107`, …).
    pub form: String,
    pub period_year: i32,
    pub period_month: u32,
    /// Number of the comparatives stored.
    pub lines: usize,
    /// The imported comparatives of the next year (`source: import`), in the order of the
    /// store: form, month, column, line.
    pub comparatives: Vec<Comparative>,
    /// The lines entered by hand that the import replaced, with the sums they had.
    pub replaced: Vec<ReplacedOutput>,
}

/// A comparative entered by hand that an import replaced.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "StatementsReplaced")]
pub struct ReplacedOutput {
    /// The form of the statements (`1-м`, `2`, …).
    pub form: String,
    /// The code of the line.
    pub line: String,
    /// The sum the line had, in hryvnias.
    pub amount: Amount,
}

module_sdk_ledger::receipt! {
    /// A line entered by hand that the import replaced: the form (in the Latin spelling of a
    /// receipt), the code of the line and the sum it had.
    pub struct Replaced {
        pub form: Code,
        pub line: Code,
        pub amount: Amount,
    }
}

module_sdk_ledger::receipt! {
    /// What the import stored: the DPS code of the filed form, its period and the number of the
    /// comparatives stored, and the lines entered by hand that it replaced.
    pub struct Imported {
        pub org: Id,
        pub form: module_sdk_ledger::usecase::Code,
        pub period_year: i64,
        pub period_month: u32,
        pub lines: usize,
        // A receipt kept before the list was added has none.
        #[serde(default)]
        pub replaced: Vec<Replaced>,
    }
}

pub struct ComparativesImport;

impl Command for ComparativesImport {
    const NAME: &'static str = "statements.comparatives.import";
    /// A method of the screen «Фінансова звітність: комплект і затвердження» that writes, so it
    /// needs `RUN` on the processor.
    const ACCESS: Access = Access::processor("statements.packageScreen", ProcAction::Run);
    const DESCRIPTION: &'static str =
        "Імпортувати порівняльні показники з XML поданої фінзвітності попереднього року (J09…)";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("base64", "Файл XML (Base64)"),
        (
            "replaceEntered",
            "Замінити показники, внесені вручну (без ключа — так; false — відмовити й назвати їх кількість)",
        ),
    ];
    /// It replaces the comparative columns the file fills.
    const EFFECT: WriteEffect = WriteEffect::Reporting;
    type Input = ImportComparativesInput;
    /// The file imported; the answer reads the imported comparatives again.
    type Output = Imported;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<ImportedOutput>()
    }

    fn respond(&self, done: &Imported, ctx: &dyn InteractiveReads) -> Result<Value> {
        let year = i32::try_from(done.period_year + 1)
            .map_err(|_| Error::internal(format!("рік {}", done.period_year)))?;
        let comparatives = store::comparatives(ctx, &done.org, None, year)?
            .into_iter()
            .filter(|c| c.source == store::ComparativeSource::Import)
            .collect();
        Ok(serde_json::to_value(ImportedOutput {
            form: done.form.as_str().to_string(),
            period_year: year - 1,
            period_month: done.period_month,
            lines: done.lines,
            comparatives,
            replaced: done
                .replaced
                .iter()
                .map(ReplacedOutput::of)
                .collect::<Result<_>>()?,
        })?)
    }

    fn execute(&self, input: ImportComparativesInput, ctx: &mut WriteCtx<'_>) -> Result<Imported> {
        super::require_legal_org(ctx, &input.org)?;
        let imported = read_filed(&file_of(&input.base64)?)?;
        let entered = entered_before(ctx, &input.org, &imported)?;

        if input.replace_entered == Some(false) && !entered.is_empty() {
            return Err(Error::field("replaceEntered", would_replace(&entered)));
        }
        let replaced = entered.iter().map(Replaced::of).collect::<Result<_>>()?;

        let n = store_imported(ctx, &input.org, &imported)?;
        Ok(Imported {
            org: *input.org,
            form: Code::new(imported.code)?,
            period_year: i64::from(imported.period_year),
            period_month: imported.period_month,
            lines: n,
            replaced,
        })
    }
}

impl Replaced {
    fn of(c: &Comparative) -> Result<Replaced> {
        Ok(Replaced {
            form: super::receipt_form(&c.form)?,
            line: Code::new(c.line.clone())?,
            amount: c.amount()?,
        })
    }
}

impl ReplacedOutput {
    fn of(r: &Replaced) -> Result<ReplacedOutput> {
        let form = edition::form_code(r.form.as_str())
            .ok_or_else(|| Error::internal(format!("форма «{}» квитанції", r.form.as_str())))?;
        Ok(ReplacedOutput {
            form: form.to_string(),
            line: r.line.as_str().to_string(),
            amount: r.amount,
        })
    }
}

/// How many lines entered by hand the import would replace, by form.
fn would_replace(entered: &[Comparative]) -> String {
    let mut forms: Vec<(&str, usize)> = Vec::new();
    for c in entered {
        match forms.iter_mut().find(|(form, _)| *form == c.form) {
            Some((_, n)) => *n += 1,
            None => forms.push((&c.form, 1)),
        }
    }
    let forms: Vec<String> = forms
        .iter()
        .map(|(form, n)| format!("форма № {form} — {n}"))
        .collect();
    format!(
        "Імпорт замінить рядки, внесені вручну: {}",
        forms.join("; ")
    )
}
