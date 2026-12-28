//! The principal of the loans of individuals in annex 4ДФ.
//!
//! The organization that pays money to an individual shows it even when it is no taxable income (ПКУ
//! пп. «б» п. 176.2). The Довідник ознак доходів (додаток 2 до Порядку № 4) has a code for each
//! payment of a principal, which is exempt under пп. 165.1.31 ПКУ:
//!
//! * [`PAID_BACK`]: the organization returns what the individual lent;
//! * [`LENT`]: the organization lends to the individual.
//!
//! The money that comes from the individual (a loan received, a loan returned) is no payment to the
//! individual, so it has no row. The interest has its own rows ([`super::interest_tax`]). A ФОП has
//! the same codes, not ознака 157, because a loan is no income of the business (unverified: an
//! explanation of the tax service, not a norm).
//!
//! The row stands in the month of the payment: графи 3а and 3 hold the sum, the taxes are zero
//! (пп. 1.7 п. 16-1 підрозд. 10 розд. XX ПКУ for the military levy).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::ports::PersonIncomeRow;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;
use module_sdk_ledger::typed::Kind;

use crate::model::changed_rules::LOAN_PRINCIPAL_IN_DF4;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;
use crate::queries::dividends::{is_individual, kind_of_card, rnokpp_of};

/// Ознака доходу of the principal returned to the individual who lent it.
const PAID_BACK: &str = "153";
/// Ознака доходу of the principal lent to an individual.
const LENT: &str = "197";

type Rows = BTreeMap<(Id, &'static str), PersonIncomeRow>;

/// The rows of annex 4ДФ of the principal paid to individuals in a month, by the person and the
/// code. The months closed or filed before the rule acts stay without them
/// ([`LOAN_PRINCIPAL_IN_DF4`]).
pub fn income_rows(
    ctx: &dyn BoundedReads,
    org: &Id,
    period: Period,
) -> Result<Vec<PersonIncomeRow>> {
    let (first, last) = (period.first_day(), period.last_day());
    if !rule_start::acts_on(ctx, org, &LOAN_PRINCIPAL_IN_DF4, last)? {
        return Ok(Vec::new());
    }

    let chart = ctx.chart()?;
    let mut rows = Rows::new();
    for money in acc::MONEY.members() {
        for e in ctx.account_entries(org, money.code(), first, last, None)? {
            // The money received is on the debit.
            if !chart.is_under(&e.entry.cr, money.code()) {
                continue;
            }
            let Some(c) = contract_paid(ctx, &chart, &e.entry)? else {
                continue;
            };
            let Some(row) = row_of(ctx, &mut rows, &c)? else {
                continue;
            };
            row.accrued += e.entry.amount;
            row.paid += e.entry.amount;
            row.document.get_or_insert(e.recorder_id);
        }
    }
    Ok(rows
        .into_values()
        .filter(|r| !r.accrued.is_zero())
        .collect())
}

/// The financial contract whose principal the payment `g` pays; `None` for any other payment, the
/// interest included.
fn contract_paid(
    ctx: &dyn BoundedReads,
    chart: &Chart,
    g: &GlEntry,
) -> Result<Option<FinContract>> {
    if chart.is_under(&g.dr, acc::ACCRUED_INTEREST.code()) {
        return Ok(None);
    }
    let Some(slot) = chart
        .get(&g.dr)
        .and_then(|a| a.subconto_index(Contract::CODE))
    else {
        return Ok(None);
    };
    let contract = g.dr_sub[slot].as_deref();
    match module_sdk_ledger::stored_id(contract, "аналітика «Договір» проводки")?
    {
        Some(id) => contract::load(ctx, &id),
        None => Ok(None),
    }
}

/// The row of the other party of the contract, created empty; `None` when the contract is no loan or
/// the party is no individual. A card without РНОКПП gives a blank, and the 4ДФ names the person in
/// its notice.
fn row_of<'r>(
    ctx: &dyn BoundedReads,
    rows: &'r mut Rows,
    c: &FinContract,
) -> Result<Option<&'r mut PersonIncomeRow>> {
    let code = match c.kind {
        FinKind::LoanReceived | FinKind::AidReceived => PAID_BACK,
        FinKind::LoanIssued | FinKind::AidIssued => LENT,
        FinKind::Deposit
        | FinKind::LeaseInFinance
        | FinKind::LeaseInOperating
        | FinKind::LeaseOutOperating => return Ok(None),
    };
    Ok(match rows.entry((c.counterparty, code)) {
        Entry::Occupied(e) => Some(e.into_mut()),
        Entry::Vacant(e) => {
            let card = ctx.catalog_item(&c.counterparty)?;
            if !is_individual(kind_of_card(&card)?) {
                return Ok(None);
            }
            Some(e.insert(PersonIncomeRow {
                counterparty: c.counterparty,
                rnokpp: rnokpp_of(&card)?,
                income_code: code.to_string(),
                accrued: Amount::ZERO,
                paid: Amount::ZERO,
                pdfo_accrued: Amount::ZERO,
                pdfo_paid: Amount::ZERO,
                ml_accrued: Amount::ZERO,
                ml_paid: Amount::ZERO,
                document: None,
            }))
        }
    })
}
