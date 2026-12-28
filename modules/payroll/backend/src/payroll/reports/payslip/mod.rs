//! Report `payroll.payslip` «Розрахунковий листок»: one employee, one month (ст. 110 КЗпП), printed
//! by the form [`print::payslip`]. An accrual, tax or contribution made by one document row carries
//! the subject of its stored explanation (`ReportRow::explain`), so the client can open the
//! calculation of the cell.

pub mod print {
    pub mod payslip;
}
mod rows;

use module_sdk_ledger::explain::Lookup;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, FieldSet, Ref, ReportParams, ReportRow, TypedRow};
use serde::Serialize;

use crate::payroll::reports::common::read_params;

/// The parameters of the payslip (and of `payroll.payslip.get`, the print form).
#[derive(ReportParams, Serialize, Debug, Clone, PartialEq)]
pub struct PayslipParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "Місяць")]
    pub period: Period,
    #[field(label = "Працівник", choice(crate::hr::worked_in_month()))]
    pub employee: Ref<module_sdk_ledger::kinds::Employee>,
}

impl PayslipParams {
    /// The parameters of a call: an organization, a month, an employee.
    pub fn of(org: Id, period: Period, employee: Ref<module_sdk_ledger::kinds::Employee>) -> Self {
        PayslipParams {
            org: Ref::new(org),
            period,
            employee,
        }
    }

    /// As the JSON parameters of the report.
    pub fn to_value(&self) -> Value {
        // saturate: the JSON of a plain struct of strings, numbers and ids: serializing it cannot fail
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The columns of the payslip: a line (a group, an accrual, a withholding) and its amount.
#[derive(ReportRow, Debug, Clone, PartialEq)]
pub struct SlipRow {
    #[column(label = "Показник")]
    pub name: String,
    #[column(label = "Період дії", kind = "period")]
    pub action_period: Option<String>,
    #[column(label = "Дні")]
    pub days: Option<i64>,
    #[column(label = "Сума")]
    pub amount: Option<Amount>,
}

/// The accounts of the settlements with the employee (wages, other operations).
const SETTLEMENT_ACCOUNTS: [&str; 2] = [
    module_sdk_ledger::acc::WAGES.code(),
    module_sdk_ledger::acc::OTHER_EMPLOYEE_PAYMENTS.code(),
];

/// «Розрахунковий листок» of one employee for one month.
pub struct Payslip;

impl Payslip {
    pub fn params() -> Vec<FieldMeta> {
        PayslipParams::field_metas()
    }
}

/// What is owed to the employee at `at` on the accounts of the settlements: the balance of the
/// employee (the first subconto) of each account, a bounded read.
pub(crate) fn owed(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    emp: Ref<module_sdk_ledger::kinds::Employee>,
    at: MomentBound,
) -> Result<Amount> {
    let mut owed = Amount::ZERO;
    for account in SETTLEMENT_ACCOUNTS {
        owed -= ctx.account_net_of(org, &SubcontoKey::new(account, emp), at)?;
    }
    Ok(owed)
}

impl Report for Payslip {
    fn meta(&self) -> ReportMeta {
        // The sections of the slip (accrued, withheld, paid, owed) keep their order.
        ReportMeta::of("payroll.payslip", "Розрахунковий листок")
            .params(Self::params())
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        rows::run(ctx, &read_params(params)?)
    }
}

/// The cell `amount` of a row explained by the cell `table/<row>/field` of a document, when the
/// stored set of its version explains it (`doc.explanation.get`).
fn explained(
    ctx: &ReadCtx<'_>,
    row: ReportRow,
    doc: &Document,
    table: &str,
    i: usize,
    field: FieldId<Amount, impl Sized>,
) -> Result<ReportRow> {
    let subject = Subject::cell(table, i, field.name()).to_string();
    Ok(match ctx.explanation(&doc.id, doc.version, &subject)? {
        Lookup::Explained { .. } => row.explain(SlipRow::F.amount.name(), doc.id, subject),
        Lookup::NoSet | Lookup::NotCalculated { .. } | Lookup::NotReproduced { .. } => row,
    })
}

/// [`explained`] by the only row of `rows` whose `field` is not zero (a sum of several rows has
/// no single explanation).
fn only_row(
    ctx: &ReadCtx<'_>,
    row: ReportRow,
    rows: &[(Document, usize)],
    table: &str,
    field: FieldId<Amount, impl Sized>,
) -> Result<ReportRow> {
    let mut used = Vec::new();
    for (doc, i) in rows {
        let zero = doc
            .rows(table)
            .get(*i)
            .map(|r| r.read(field).map(|a| a.is_none_or(|a| a.is_zero())))
            .transpose()?
            .is_none_or(|b| b);
        if !zero {
            used.push((doc, *i));
        }
    }
    match used.as_slice() {
        [(doc, i)] => explained(ctx, row, doc, table, *i, field),
        _ => Ok(row),
    }
}

/// Registers the report and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.report(Payslip);
    // The payslip prints the report and the accrual: a form of two targets, by the verb.
    m.print_form(print::payslip::PayslipForm);
}
