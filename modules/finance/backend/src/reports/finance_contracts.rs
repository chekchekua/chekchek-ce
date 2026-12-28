//! «Реєстр кредитів, позик, депозитів і оренди» (`finance.contracts`) on a date: for every
//! financial contract the principal with its current and long-term parts, the overdue principal, the
//! accrued interest and the next payment, with drill-down to the account card and the interest
//! statement. An operating lease has no principal and no interest: its row gives the next payment.

use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::std_params;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow, ReportRowValues, ReportTotals,
};
use serde::Serialize;

use super::finance_interest_statement::INTEREST_STATEMENT;
use super::read_params;
use crate::model::contract;
use crate::model::contract::FinContract;
use crate::queries::contract_state::{ContractState, contract_state};

/// Code of the report.
pub const CONTRACTS: &str = "finance.contracts";

/// The parameters of the register: an organization on a date.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct OnDateParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: Date,
}

/// The columns of the register: a contract, its amounts in the contract currency.
#[derive(ReportRow, Debug, Clone, PartialEq)]
pub struct ContractsRow {
    #[column(label = "Договір")]
    pub contract: String,
    #[column(label = "Вид")]
    pub kind: String,
    #[column(label = "Контрагент")]
    pub counterparty: String,
    #[column(label = "Валюта")]
    pub currency: String,
    #[column(label = "Ставка, %")]
    pub rate: Percent,
    #[column(label = "Погашення")]
    pub maturity: Date,
    #[column(label = "Тіло")]
    pub principal: Amount,
    #[column(label = "Поточна частина")]
    pub current: Amount,
    #[column(label = "Довгострокова частина")]
    pub long_term: Amount,
    #[column(label = "Прострочено")]
    pub overdue: Amount,
    #[column(label = "Нараховані відсотки")]
    pub interest: Amount,
    #[column(label = "Наступний платіж")]
    pub next_date: Date,
    #[column(label = "Сума платежу")]
    pub next_total: Amount,
}

/// The totals of the hryvnia contracts (amounts of different currencies are not added).
#[derive(ReportTotals, Debug, Clone, PartialEq, Default)]
#[totals(of = ContractsRow)]
pub struct ContractsTotals {
    pub principal: Amount,
    pub current: Amount,
    pub long_term: Amount,
    pub overdue: Amount,
    pub interest: Amount,
}

/// The drill to «Картка рахунку»: the account of the contract and its counterparty.
#[derive(Serialize)]
struct AccountCardDrill<'a> {
    account: &'a str,
    sub1: Id,
}

/// The drill to «Довідка-розрахунок відсотків»: the contract over its days up to the date.
#[derive(Serialize)]
struct StatementDrill {
    org: Id,
    contract: Id,
    from: Date,
    to: Date,
}

pub struct ContractsReport;

impl Report for ContractsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(CONTRACTS, "Реєстр кредитів, позик, депозитів і оренди")
            .params(OnDateParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: OnDateParams = read_params(params)?;
        let (org, date) = (p.org.id(), p.date);
        let mut r = ReportResult::new(
            "Реєстр кредитів, позик, депозитів і оренди",
            format!("на {}", kernel::format_date_ua(date)),
            ContractsRow::columns(),
        );
        let names = ctx.names();
        let mut totals = ContractsTotals::default();

        for c in contract::of_org(ctx, &org)? {
            let s = contract_state(ctx, &c, date)?;
            let owed = !(s.principal.is_zero() && s.interest_accrued.is_zero());
            let shown = s.next.is_some() || (owed && !c.kind.is_operating_lease());
            if !shown {
                continue;
            }

            let row = ReportRow::new(0)
                .cell(ContractsRow::F.contract.name(), &c.name)
                .cell(ContractsRow::F.kind.name(), c.kind.label())
                .cell(
                    ContractsRow::F.counterparty.name(),
                    names.get(&c.counterparty.to_string()),
                )
                .cell(ContractsRow::F.currency.name(), c.currency());
            let row = if c.kind.is_operating_lease() {
                row.drill(
                    ContractsRow::F.contract.name(),
                    account_card(&org, &c, date)?,
                )
            } else {
                totals.add(&c, &s);
                with_debt(row, &org, &c, &s, date)?
            };
            r.rows.push(with_payment(row, &c, &s));
        }

        r.set_totals(&totals);
        Ok(r)
    }
}

impl ContractsTotals {
    /// Adds a hryvnia contract; a contract in another currency is not added.
    fn add(&mut self, c: &FinContract, s: &ContractState) {
        if c.is_foreign() {
            return;
        }
        self.principal += s.principal;
        self.current += s.principal_current;
        self.long_term += s.principal_long_term;
        self.overdue += s.overdue;
        self.interest += s.interest_accrued;
    }
}

/// The first day of the drills of a contract.
fn first_day(c: &FinContract, date: Date) -> Date {
    // saturate: a contract without its start date counts from the report date
    c.terms.start.unwrap_or(date).min(date)
}

/// The card of the account of the contract with its counterparty.
fn account_card(org: &Id, c: &FinContract, date: Date) -> Result<Drill> {
    let account = c.account();
    let card = AccountCardDrill {
        account: &account,
        sub1: c.counterparty,
    };
    Ok(Drill::report(
        "account_card",
        std_params(org, first_day(c, date), date, serde_json::to_value(card)?),
    ))
}

/// The rate, the principal and the interest of a contract that has them.
fn with_debt(
    row: ReportRow,
    org: &Id,
    c: &FinContract,
    s: &ContractState,
    date: Date,
) -> Result<ReportRow> {
    let f = ContractsRow::F;
    let statement = StatementDrill {
        org: *org,
        contract: c.id,
        from: first_day(c, date),
        to: date,
    };

    Ok(row
        .cell(f.rate.name(), c.terms.rate.value().normalize().to_string())
        .amount(f.principal.name(), s.principal)
        .amount(f.current.name(), s.principal_current)
        .amount(f.long_term.name(), s.principal_long_term)
        .amount(f.overdue.name(), s.overdue)
        .amount(f.interest.name(), s.interest_accrued)
        .drill(f.principal.name(), account_card(org, c, date)?)
        .drill(
            f.interest.name(),
            Drill::report(INTEREST_STATEMENT, serde_json::to_value(statement)?),
        ))
}

/// The date of maturity and the next payment.
fn with_payment(mut row: ReportRow, c: &FinContract, s: &ContractState) -> ReportRow {
    let f = ContractsRow::F;
    if let Some(m) = c.terms.maturity_date() {
        row = row.cell(f.maturity.name(), m);
    }
    if let Some(n) = &s.next {
        row = row
            .cell(f.next_date.name(), n.date)
            .amount(f.next_total.name(), n.to_pay);
    }
    row
}
