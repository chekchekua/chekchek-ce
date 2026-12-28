//! The parameters of the module's reports as structures: the organization and year of the yearly
//! reports, the mode of the income book, the reporting period of the declaration preview. The
//! parameter metadata is generated from them (the same as the hand-written ones), as are the
//! parameters of a drill-down to a report of the module.

use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldEnum, FieldSet, Ref, ReportParams};

use crate::domain::decl_period::DeclPeriod;

/// The organization and the year of a report of a year.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct YearParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "Рік", plain)]
    pub year: i64,
}

impl YearParams {
    /// The parameters for a year of an organization.
    pub fn of(org: Id, year: Year) -> Self {
        YearParams {
            org: Ref::new(org),
            year: i64::from(year.get()),
        }
    }
}

/// How the entries of the income book are grouped: by day, by month or one per document
/// (пп. 296.1.1 ПКУ), or, on the screen only, by counterparty.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BookMode {
    #[value(code = "DAILY", label = "За днями")]
    Daily,
    #[value(code = "MONTHLY", label = "За місяцями")]
    Monthly,
    #[value(code = "DOCUMENTS", label = "Кожен документ окремо")]
    Documents,
    /// The print of the book in this view is by day.
    #[value(code = "COUNTERPARTIES", label = "За контрагентами й договорами")]
    Counterparties,
}

/// The parameters of «Книга обліку доходів».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct IncomeBookParams {
    #[field(flatten)]
    pub year: YearParams,
    #[field(label = "Записи", default_value(json!(BookMode::Daily.code())))]
    pub mode: Option<BookMode>,
}

/// The parameters of «Декларація платника єдиного податку (перегляд)».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct DeclarationParams {
    #[field(flatten)]
    pub year: YearParams,
    #[field(label = "Звітний період", default_value(json!(DeclPeriod::Year.code())))]
    pub period: DeclPeriod,
}

/// The parameters of a report call as JSON (for a drill-down to it).
pub fn value_of<P: FieldSet>(params: &P) -> Value {
    let mut row = Row::new();
    params.write(&mut row);
    Value::Object(row)
}

/// A section of the наказ Мінфіну № 405 form (a VAT payer of the 3rd group).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section405 {
    #[value(code = "INCOME", label = "I. Доходи")]
    Income,
    #[value(code = "EXPENSE", label = "II. Витрати")]
    Expense,
}

/// The parameters of «Облік доходів і витрат».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct IncomeExpenseParams {
    #[field(flatten)]
    pub year: YearParams,
    /// Without a default: the parameter is printed above the table, and a payer of the form № 261 has
    /// no sections. Blank shows розділ I.
    #[field(label = "Розділ (платник ПДВ групи 3, наказ № 405)")]
    pub section: Option<Section405>,
}
