//! [`module_sdk_ledger::ports::DebtLimitation`]: the part of a debt of a counterparty past its
//! limitation period, for the count of the settlements. It is counted by the parts of the debt the
//! register `settlements` keeps, with the terms of payment and the confirmed acknowledgements, as
//! in the check of the offsets and of the write-offs
//! ([`crate::rules::offset_within_limitation`]).

use module_sdk_ledger::acc;
use module_sdk_ledger::ports::{DebtLimitation, DebtQuery, ExpiredDebt};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;

use crate::documents::common::limitation::{limitation_on, restarted_parts};
use crate::rules::offset_within_limitation::DebtOf;

/// [`DebtLimitation`] of the trade settlements.
struct TradeTerms;

/// The side of the settlements a debt belongs to and whether it is an advance; `None` for an
/// account whose terms the register does not keep.
fn side_of(account: &str, receivable: bool) -> Option<(Side, bool)> {
    let of = |group: &str| account.starts_with(group);
    match receivable {
        true if of(acc::CUSTOMERS.code()) => Some((Side::Customer, false)),
        true if of(acc::ADVANCES_ISSUED.code()) => Some((Side::Supplier, true)),
        false if of(acc::SUPPLIERS_GROUP.code()) => Some((Side::Supplier, false)),
        false if of(acc::ADVANCES_RECEIVED.code()) => Some((Side::Customer, true)),
        _ => None,
    }
}

impl DebtLimitation for TradeTerms {
    fn expired(&self, ctx: &dyn BoundedReads, debt: &DebtQuery<'_>) -> Result<Option<ExpiredDebt>> {
        let Some((side, advance)) = side_of(debt.account, debt.receivable) else {
            return Ok(None);
        };
        let Some(period) = limitation_on(ctx, &debt.org, debt.on)? else {
            return Ok(None);
        };
        let of = DebtOf {
            org: debt.org,
            counterparty: debt.counterparty,
            contract: debt.contract,
            side,
            advance,
            at: debt.at,
            exclude: None,
        };
        let mut out: Option<ExpiredDebt> = None;
        for part in restarted_parts(ctx, &period, &of, debt.on)? {
            if period.end(part.since).is_none_or(|end| end >= debt.on) {
                continue;
            }
            let found = out.get_or_insert(ExpiredDebt {
                amount: Amount::ZERO,
                due: part.due,
            });
            found.amount += part.amount;
            found.due = found.due.min(part.due);
        }
        Ok(out)
    }
}

pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn DebtLimitation>(TradeTerms);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debt_belongs_to_the_side_of_its_account_and_balance() {
        assert_eq!(side_of("361", true), Some((Side::Customer, false)));
        assert_eq!(side_of("371", true), Some((Side::Supplier, true)));
        assert_eq!(side_of("631", false), Some((Side::Supplier, false)));
        assert_eq!(side_of("681", false), Some((Side::Customer, true)));
        // An overpaid supplier and other debtors: the register keeps no term for them.
        assert_eq!(side_of("631", true), None);
        assert_eq!(side_of("377", true), None);
    }
}
