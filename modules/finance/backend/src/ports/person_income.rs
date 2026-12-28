//! The income of individuals that the module knows: the interest of the lenders ([`LenderInterest`],
//! [`crate::queries::interest_tax`]), the principal of the loans ([`LoanPrincipal`]) and the dividend ports (`module_sdk_ledger::ports::{PersonIncome, DividendPayments}`): the
//! 4ДФ rows of individual participants (ознака 109) for the payroll module, and the dividends each
//! payment pays, before withheld taxes, for the closing module (the base of the tax on withdrawn
//! capital on the payment date).

use module_sdk_ledger::ports::{
    DividendDecisionRow, DividendPayment, DividendPayments, DividendProfit, PersonIncome,
    PersonIncomeRow,
};
use module_sdk_ledger::prelude::*;

use crate::queries::dividends::{decision_rows, dividend_payments, person_income_rows, profits};
use crate::queries::{capital, interest_tax, loan_principal};

/// The provider of both ports.
pub struct DividendsService;

impl PersonIncome for DividendsService {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<PersonIncomeRow>> {
        person_income_rows(ctx, org, period)
    }
}

/// The provider of the 4ДФ rows of the lenders.
pub struct LenderInterest;

impl PersonIncome for LenderInterest {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<PersonIncomeRow>> {
        interest_tax::income_rows(ctx, org, period)
    }
}

/// The provider of the 4ДФ rows of the loans returned and lent to individuals.
pub struct LoanPrincipal;

impl PersonIncome for LoanPrincipal {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<PersonIncomeRow>> {
        loan_principal::income_rows(ctx, org, period)
    }
}

/// The provider of the 4ДФ rows of the contributions and of the stakes paid back.
pub struct ParticipantsCapital;

impl PersonIncome for ParticipantsCapital {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<PersonIncomeRow>> {
        capital::income_rows(ctx, org, period)
    }
}

impl DividendPayments for DividendsService {
    fn payments(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<DividendPayment>> {
        dividend_payments(ctx, org, from, to)
    }

    fn pays(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Organization>,
        payment: &Id,
    ) -> Result<bool> {
        crate::queries::dividends::pays(ctx, org, payment)
    }

    fn of_payment(&self, ctx: &dyn PostingReads, payment: &Id) -> Result<Vec<DividendPayment>> {
        let Some(doc) = ctx.document_opt(payment)? else {
            return Ok(Vec::new());
        };
        Ok(dividend_payments(ctx, &doc.org, doc.date, doc.date)?
            .into_iter()
            .filter(|p| p.payment == *payment)
            .collect())
    }

    fn decisions(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        to: Date,
    ) -> Result<Vec<DividendDecisionRow>> {
        decision_rows(ctx, org, to)
    }

    fn profits(&self, ctx: &dyn PostingReads, org: &Id) -> Result<Vec<DividendProfit>> {
        profits(ctx, org)
    }
}
