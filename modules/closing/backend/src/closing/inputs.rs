//! What the closing module adds to the closing of the core (`module_sdk_ledger::closing`):
//!
//! * the inputs of the fingerprint of a month (contributions `YearRows` to the point
//!   [`ClosingInputs`]): the opening tax losses of previous years entered for the year of the month
//!   ([`crate::queries::tax_losses`]) and the income of the previous year entered by the accountant
//!   ([`crate::queries::profit_tax_regime`]). They change the profit tax, so a change of them marks
//!   the closed months «потребує перезакриття». Each is fed only when present, so the fingerprint
//!   of a month without them is the same as if the tables did not exist.
//!
//! * the dates of the opening receivables ([`OpeningDebtDates`]): the reserve by the groups of
//!   non-payment ages the debts by them, and the entries of the opening balances do not show them.
//!
//! The VAT return in the snapshot of a closed month (the snapshot `vat`) comes from its owner, the
//! VAT module (`mod-vat`, `vat_return::closing::snapshot`).
//!
//! The control relations of the financial statements at the closing of a year and the totals of the
//! balance sheet for the step `final_checks` are hooks of the financial statements module
//! (`mod-statements`).

use module_sdk_ledger::closing::{ClosingInput, ClosingInputs};
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::opening_debts::OpeningDebts;

use crate::model::policy::{ClosingPolicy, DoubtfulMethod};

/// Feeds the rows of `table` of the organization for `year` into the fingerprint, if there are any.
fn feed_year_rows(
    ctx: &dyn PostingReads,
    org: &Id,
    section: &str,
    table: &'static str,
    year: i32,
    sink: &mut dyn FnMut(&[u8]),
) -> Result<()> {
    let entered = ctx.own_tables_of(org).exists(
        &format!("SELECT 1 FROM {table} WHERE org_id = :org AND year = :year"),
        &[(":year", &year)],
    )?;
    if !entered {
        return Ok(());
    }
    own::feed_rows(
        ctx,
        org,
        section,
        &format!("SELECT year, amount FROM {table} WHERE org_id = :org AND year = :year"),
        &[(":year", &year)],
        sink,
    )
}

/// «Інші тимчасові різниці» in force on 31 December: an input of December only. Nothing is fed while
/// nothing is entered.
struct OtherTaxDifferences;

impl ClosingInput for OtherTaxDifferences {
    fn code(&self) -> &str {
        "closing.other_tax_differences"
    }

    fn feed(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
        sink: &mut dyn FnMut(&[u8]),
    ) -> Result<()> {
        if period.month() != 12 {
            return Ok(());
        }
        let entered = ctx.own_tables_of(org).exists(
            "SELECT 1 FROM pri_closing_other_tax_differences WHERE org_id = :org AND year <= :year",
            &[(":year", &period.year())],
        )?;
        if !entered {
            return Ok(());
        }
        own::feed_rows(
            ctx,
            org,
            "other_tax_differences",
            "SELECT year, asset, liability FROM pri_closing_other_tax_differences WHERE org_id = :org AND year = (SELECT MAX(year) FROM pri_closing_other_tax_differences WHERE org_id = :org AND year <= :year)",
            &[(":year", &period.year())],
            sink,
        )
    }
}

/// A table of the module with rows per year, as an input of the fingerprint of the closing: the
/// rows of `table` for the year of the month shifted by `year_offset`, under `section`.
struct YearRows {
    code: &'static str,
    section: &'static str,
    table: &'static str,
    year_offset: i32,
}

impl ClosingInput for YearRows {
    fn code(&self) -> &str {
        self.code
    }

    fn feed(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
        sink: &mut dyn FnMut(&[u8]),
    ) -> Result<()> {
        feed_year_rows(
            ctx,
            org,
            self.section,
            self.table,
            period.year() + self.year_offset,
            sink,
        )
    }
}

/// The input `closing.opening_debt_dates` of the fingerprint: the days the opening receivables
/// arose, as the accountant entered them in «Введення залишків» (НП(С)БО 10 п. 8, 9: the groups by
/// the terms of non-payment). Writing them into balances that are posted already changes no entry,
/// but it changes the reserve of the closed month. Fed only while the policy estimates the reserve
/// by the groups and only for entered dates, so no other month changes.
struct OpeningDebtDates;

impl ClosingInput for OpeningDebtDates {
    fn code(&self) -> &str {
        "closing.opening_debt_dates"
    }

    fn feed(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
        sink: &mut dyn FnMut(&[u8]),
    ) -> Result<()> {
        let date = period.last_day();
        let policy = ClosingPolicy::from_policy(&ctx.policy(org, date)?)?.doubtful_debts;
        if policy.reserving_method() != Some(DoubtfulMethod::Aging) || !policy.reviews(period) {
            return Ok(());
        }

        let openings = ctx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![OPENING_BALANCE.to_string()]),
            to: Some(date),
            status: Some(DocStatus::Posted),
            ascending: true,
            ..Default::default()
        })?;
        for doc in &openings {
            let Some(debts) = OpeningDebts::of(doc)? else {
                continue;
            };
            for (counterparty, contract, amount, arose) in debts.dated_receivables() {
                // A blank analytics is an empty text of the line.
                let id = |id: Option<Id>| match id {
                    Some(id) => id.to_string(),
                    None => String::new(),
                };
                let line = format!(
                    "{}|{}|{}|{amount}|{arose}",
                    doc.id,
                    id(counterparty.map(|c| c.id())),
                    id(contract.map(|c| c.id())),
                );
                sink(line.as_bytes());
                sink(&[0x1e]);
            }
        }
        Ok(())
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<ClosingInputs>(YearRows {
        code: "closing.tax_losses",
        section: "tax_losses",
        table: "pri_closing_tax_losses",
        year_offset: 0,
    });
    // The income of the previous year decides the profit tax regime (quarter or year, mandatory
    // differences: ПКУ пп. 134.1.1, п. 137.5).
    m.contribute::<ClosingInputs>(YearRows {
        code: "closing.prior_income",
        section: "prior_income",
        table: "pri_closing_prior_incomes",
        year_offset: -1,
    });
    m.contribute::<ClosingInputs>(OtherTaxDifferences);
    m.contribute::<ClosingInputs>(OpeningDebtDates);
}
