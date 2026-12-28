//! The capital of the participants in the books: what a participant has on an account of the capital
//! ([`of_participant`]), the entries of the three documents of the capital ([`entry`]) and the rows of
//! annex 4ДФ of the participants who are individuals ([`income_rows`]).
//!
//! **The 4ДФ.** The organization withholds nothing: a contribution is not an income (ПКУ пп.
//! 165.1.44), and the income from a stake paid back is an investment profit that the participant
//! declares (пп. 170.2.2, 170.2.9, 168.1.3). It still shows both (the position of the tax service, not
//! a norm: ЗІР 103.25 № 44705, № 44724): the contribution under ознака 178, the stake paid back under
//! ознака 112, accrued in the month of the document and paid in the month of the payment.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::core_catalogs::{CounterpartyKind, EquityMovement};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::ports::PersonIncomeRow;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref};

use crate::documents::capital_change::CapitalChangeDoc;
use crate::documents::capital_contribution::{CapitalContribution, ContributionTotals};
use crate::documents::participant_exit::ParticipantExit;
use crate::model::changed_rules::CAPITAL_IN_DF4;
use crate::queries::dividends::{is_individual, kind_of_card, rnokpp_of};

/// The registered capital of the company.
pub const CAPITAL: &str = acc::SHARE_CAPITAL.code();
/// The contributions not yet registered.
pub const UNREGISTERED: &str = acc::UNREGISTERED_CAPITAL_CONTRIBUTIONS.code();
/// The contributions the participants owe.
pub const UNPAID: &str = acc::UNPAID_CAPITAL.code();
/// The debt to the participants for the stakes.
pub const PAYABLE: &str = acc::OTHER_PARTICIPANT_PAYMENTS.code();

/// The movements of equity the documents of the capital use (the lines of form № 4).
pub mod movement {
    /// 4205.
    pub const FROM_PROFIT: &str = "profit_to_capital";
    /// 4210.
    pub const RESERVE: &str = "reserve_capital";
    /// 4240.
    pub const CONTRIBUTIONS: &str = "contributions";
    /// 4245.
    pub const DEBT_REPAID: &str = "capital_debt_repaid";
    /// 4260.
    pub const BUYBACK: &str = "shares_buyback";
    /// 4275.
    pub const WITHDRAWAL: &str = "stake_withdrawal";
    /// 4290.
    pub const OTHER: &str = "other_changes";
}

/// The balance of a participant on `account` as debit less credit.
pub fn of_participant(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    account: &str,
    participant: Ref<Counterparty>,
    at: MomentBound,
) -> Result<Amount> {
    ctx.account_net_of(org, &SubcontoKey::new(account, participant.id()), at)
}

/// The balance of the whole `account` as credit less debit.
pub fn credit_of(
    ctx: &dyn PostingReads,
    org: &Id,
    account: &str,
    at: MomentBound,
) -> Result<Amount> {
    Ok(-ctx.account_net(org, &AccountQuery::new(account), at)?)
}

/// An entry of the capital of `participant`: every side that keeps the participant or the movement of
/// equity gets it.
pub fn entry(
    ctx: &PostingCtx<'_>,
    (dr, cr): (&str, &str),
    amount: Amount,
    participant: Id,
    movement: &str,
    content: String,
) -> Result<GlEntry> {
    let chart = ctx.chart()?;
    let movement = ctx
        .require_catalog_by_code(EquityMovement::CODE, movement)?
        .id;
    let subs = |account: &str| {
        resolve::slots_of(
            &chart,
            account,
            &[
                (Counterparty::CODE, Some(participant)),
                (EquityMovement::CODE, Some(movement)),
            ],
        )
        .map(Option::unwrap_or_default)
        .to_vec()
    };
    Ok(GlEntry::between(
        Account::parse(dr, &chart)?,
        Account::parse(cr, &chart)?,
        amount,
    )
    .dr_subs(subs(dr))
    .cr_subs(subs(cr))
    .content(content))
}

/// The kind of a participant; `None` if there is no such card.
pub fn kind_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    participant: &Id,
) -> Result<Option<CounterpartyKind>> {
    ctx.catalog_item_opt(participant)?
        .map(|c| kind_of_card(&c))
        .transpose()
}

/// Ознака доходу of a stake paid back.
const STAKE_PAID_BACK: &str = "112";
/// Ознака доходу of a contribution to the authorized capital.
const CONTRIBUTION: &str = "178";

type Rows = BTreeMap<(Id, &'static str), PersonIncomeRow>;

/// The rows of annex 4ДФ of the participants who are individuals for a month. The contributions
/// entered by other documents (a bank receipt) are shown from the first month neither closed nor
/// filed ([`CAPITAL_IN_DF4`]).
pub fn income_rows(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<PersonIncomeRow>> {
    let mut rows = Rows::new();
    if rule_start::acts_on(ctx, org, &CAPITAL_IN_DF4, period.last_day())? {
        contributions(ctx, org, period, &mut rows)?;
    }
    stakes_paid_back(ctx, org, period, &mut rows)?;
    Ok(rows.into_values().collect())
}

/// The contributions of the month: what came to 46 or 404 from outside the equity. A contribution in
/// kind that pays for the stake is its whole agreed value, with the part above the nominal on 422 (the
/// norm is ambiguous: ПКУ пп. 165.1.44, 14.1.58); one that is all above the nominal gives no rights
/// in exchange and has no row.
fn contributions(ctx: &dyn PostingReads, org: &Id, period: Period, rows: &mut Rows) -> Result<()> {
    let (first, last) = (period.first_day(), period.last_day());
    let mut seen = BTreeSet::new();
    for account in [UNPAID, UNREGISTERED] {
        for e in ctx.account_entries(org, account, first, last, None)? {
            let g = &e.entry;
            if !g.cr.code().starts_with(account) || is_equity(g.dr.code()) {
                continue;
            }
            let Some(participant) =
                module_sdk_ledger::stored_id(g.cr_sub[0].as_deref(), "Учасник")?
            else {
                continue;
            };
            let in_kind =
                ctx.document_type_of(&e.recorder_id)?.as_deref() == Some(CapitalContribution::CODE);
            let amount = if in_kind {
                if !seen.insert(e.recorder_id) {
                    continue;
                }
                let doc = ctx.document(&e.recorder_id)?;
                ContributionTotals::read_draft(&doc.totals)
                    .strict()?
                    .total
                    .ok_or_else(|| {
                        Error::internal("внесок до статутного капіталу проведено без підсумку")
                    })?
            } else {
                g.amount
            };
            if let Some(row) = row_of(ctx, rows, participant, CONTRIBUTION)? {
                row.accrued += amount;
                row.paid += amount;
                row.document.get_or_insert(e.recorder_id);
            }
        }
    }
    Ok(())
}

/// Whether the account is one of the equity (class 4 but the provisions).
fn is_equity(account: &str) -> bool {
    [
        acc::REGISTERED_CAPITAL.code(),
        acc::REVALUATION_CAPITAL.code(),
        acc::ADDITIONAL_CAPITAL.code(),
        acc::RESERVE_CAPITAL.code(),
        acc::RETAINED_PROFIT.code(),
        acc::UNCOVERED_LOSSES.code(),
        acc::PROFIT_USED.code(),
        acc::WITHDRAWN_CAPITAL.code(),
        acc::UNPAID_CAPITAL.code(),
    ]
    .iter()
    .any(|a| account.starts_with(a))
}

/// The stakes accrued by «Вихід учасника» and «Зміна статутного капіталу», and paid in the month. A
/// payment settles them in their order; what is paid above them is another payment of the
/// participant.
fn stakes_paid_back(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    rows: &mut Rows,
) -> Result<()> {
    let (first, last) = (period.first_day(), period.last_day());
    let mut participants = BTreeSet::new();
    for e in ctx.account_entries(org, PAYABLE, first, last, None)? {
        for (account, subs) in [
            (&e.entry.dr, &e.entry.dr_sub),
            (&e.entry.cr, &e.entry.cr_sub),
        ] {
            if account.code().starts_with(PAYABLE)
                && let Some(id) = module_sdk_ledger::stored_id(subs[0].as_deref(), "Учасник")?
            {
                participants.insert(id);
            }
        }
    }

    for participant in participants {
        let mut entries = ctx.key_entries(
            org,
            &SubcontoKey::new(PAYABLE, participant),
            None,
            Some(last),
        )?;
        entries.sort_by_key(|e| (e.moment, e.id));
        let (mut accrued, mut paid) = (Amount::ZERO, Amount::ZERO);
        let mut month = (Amount::ZERO, Amount::ZERO);
        let mut document = None;
        for e in &entries {
            let of_month = period.contains(e.moment.date);
            if e.entry.cr.code().starts_with(PAYABLE) {
                let by = ctx.document_type_of(&e.recorder_id)?;
                if ![ParticipantExit::CODE, CapitalChangeDoc::CODE]
                    .iter()
                    .any(|t| by.as_deref() == Some(*t))
                {
                    continue;
                }
                accrued += e.entry.amount;
                if of_month {
                    month.0 += e.entry.amount;
                }
            } else {
                let settled = e.entry.amount.min_of(accrued - paid);
                paid += settled;
                if of_month {
                    month.1 += settled;
                }
            }
            if of_month {
                document.get_or_insert(e.recorder_id);
            }
        }
        if month.0.is_zero() && month.1.is_zero() {
            continue;
        }
        if let Some(row) = row_of(ctx, rows, participant, STAKE_PAID_BACK)? {
            row.accrued += month.0;
            row.paid += month.1;
            row.document = document;
        }
    }
    Ok(())
}

/// The row of a participant, created empty; `None` for a participant who is not an individual.
fn row_of<'r>(
    ctx: &dyn PostingReads,
    rows: &'r mut Rows,
    participant: Id,
    code: &'static str,
) -> Result<Option<&'r mut PersonIncomeRow>> {
    let card = ctx.catalog_item(&participant)?;
    if !is_individual(kind_of_card(&card)?) {
        return Ok(None);
    }
    let rnokpp = rnokpp_of(&card)?;
    Ok(Some(rows.entry((participant, code)).or_insert_with(|| {
        PersonIncomeRow {
            counterparty: participant,
            rnokpp,
            income_code: code.to_string(),
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            pdfo_accrued: Amount::ZERO,
            pdfo_paid: Amount::ZERO,
            ml_accrued: Amount::ZERO,
            ml_paid: Amount::ZERO,
            document: None,
        }
    })))
}
