//! `fop.declaration.get {org, year, period | month}` — the rows of the single tax declaration
//! computed from the data, with КВЕД, annex 1 (ЄСВ) and the deadlines; with `month`, the monthly
//! declaration of the 2 % regime (п. 9 підрозд. 8 розд. XX ПКУ, 01.04.2022–31.07.2023).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::decl_period::DeclPeriod;
use crate::queries::declaration::{self, Declaration, MartialDeclaration};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DeclarationFillInput {
        org: ["required", "uuid"],
        year: ["required", "positive_integer"],
        period: [{"one_of": DeclPeriod}],
        month: ["positive_integer", {"max_number": 12}],
    }
}

/// The declaration of a reporting period, or the monthly declaration of the 2 % regime.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
#[schemars(rename = "FopDeclarationResult")]
pub enum DeclarationResult {
    Period(Box<Declaration>),
    Month(MartialDeclaration),
}

pub struct DeclarationGet;

impl Query for DeclarationGet {
    const NAME: &'static str = "fop.declaration.get";
    /// The data of the report «Декларація платника єдиного податку: розрахунок».
    const ACCESS: Access = Access::report_of("fop.declaration_preview");
    const DESCRIPTION: &'static str = "Рядки декларації платника єдиного податку за даними обліку";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("year", "Рік"),
        ("period", "Звітний період"),
        ("month", "Місяць (режим 2 %)"),
    ];
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = DeclarationFillInput;
    type Output = DeclarationResult;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DeclarationFillInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<DeclarationResult> {
        super::require_org(ctx, &input.org)?;
        let year = crate::domain::calendar::year_field(input.year, "year", "Некоректний рік")?;
        if let Some(month) = input.month {
            let month =
                u32::try_from(month).map_err(|_| Error::field("month", "Оберіть місяць: 1–12"))?;
            let period = Period::new(year.get(), month)
                .map_err(|_| Error::field("month", "Оберіть місяць: 1–12"))?;
            return Ok(DeclarationResult::Month(declaration::martial_declaration(
                ctx, &input.org, period,
            )?));
        }
        let period = input
            .period
            .map(|p| p.get())
            .ok_or_else(|| Error::field("period", "Оберіть звітний період: Q1, H1, M9 або YEAR"))?;
        Ok(DeclarationResult::Period(Box::new(
            declaration::declaration(ctx, &input.org, year, period)?,
        )))
    }
}
