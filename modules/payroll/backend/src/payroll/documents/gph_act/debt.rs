//! What of a payment without an act pays off a debt that is due already, and what of it is an
//! advance ([`super::advance`]).
//!
//! The credit balance of 663 is the net due to the performer: the taxes of that income are withheld
//! already, by the act or before the start of the books (Інструкція № 291, рах. 66: the debit has
//! both the payment and the withholding). Tax is withheld from one income only once (ПКУ
//! пп. 168.1.1), so a row on 663 that names no act pays the balance off first, and the payment
//! withholds the taxes only from the rest ([`covered`]).
//!
//! The acts do not take such a payment for an advance either ([`settled_debts`]). This concerns
//! the debt no act of the program stands for: an opening balance, an operation entered by hand.
//! When that debt was entered with its taxes not withheld yet, the taxes the accountant withholds on
//! the payment are of the same debt, not of the next act. A debt of an act stays with the act: a
//! payment of it that does not name the act goes to the next act of the performer, so the rests of
//! the acts together equal 663.
//!
//! 685 is kept by the counterparty and may hold debts that are not a fee, so a row on it is an
//! advance as a whole.

use std::collections::HashMap;

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::acc::OTHER_EMPLOYEE_PAYMENTS;
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::advance::{Advance, Parts, act_amount, act_employee, in_books_once};
use super::{GPH_ACT, GphActHeader};
use crate::payroll::documents::salary_payment::{
    PAYMENT_DOC, PaymentAccount, PaymentLine, T_PAYMENTS, before, row_act,
};
use crate::payroll::model::catalogs::gph_contract::GphContract;
use crate::queries::page::posted_of_parties;

/// What the organization owes the performer on 663 at `at`: the credit balance.
fn owed(
    ctx: &dyn BoundedReads,
    org: &Id,
    employee: Ref<EmployeeKind>,
    at: MomentBound,
) -> Result<Amount> {
    let key = SubcontoKey::new(OTHER_EMPLOYEE_PAYMENTS.code(), employee.id());
    Ok(-ctx.account_net_of(org, &key, at)?)
}

/// Whether the row pays `employee` from 663.
fn pays(row: &Row, employee: Ref<EmployeeKind>) -> Result<bool> {
    let f = PaymentLine::F;
    Ok(row.read(f.employee)? == Some(employee)
        && row.read(f.account)? == Some(PaymentAccount::OtherPayments))
}

/// What a row debits the settlements with: the money and the taxes withheld on the payment.
fn debit(row: &Row) -> Result<Amount> {
    let f = PaymentLine::F;
    Ok(row.read_or_default(f.amount)?
        + row.read_or_default(f.pdfo)?
        + row.read_or_default(f.military_levy)?)
}

/// The part of the amount of row `i` of `payment` (a row without an act) that pays off the debt on
/// 663. The rows of an act and the rows above take the balance first. A row that names a contract
/// is not a payment of the acts of the other contracts, so their debt does not cover it.
pub fn covered(ctx: &dyn BoundedReads, payment: &Document, i: usize) -> Result<Amount> {
    let rows = payment.rows(T_PAYMENTS);
    let f = PaymentLine::F;
    let row = &rows[i];
    let Some(employee) = row.read(f.employee)? else {
        return Ok(Amount::ZERO);
    };
    if !pays(row, employee)? {
        return Ok(Amount::ZERO);
    }
    let mut left = owed(ctx, &payment.org, employee, before(payment))?;
    if !left.is_positive() {
        return Ok(Amount::ZERO);
    }

    for (k, other) in rows.iter().enumerate() {
        if k == i || !pays(other, employee)? {
            continue;
        }
        if k < i || row_act(ctx, payment, other)?.is_some() {
            left -= debit(other)?;
        }
    }
    if let Some(contract) = row.read(f.contract)? {
        left -= owed_by_other_acts(ctx, payment, employee, contract)?;
    }
    Ok(row
        .read_or_default(f.amount)?
        .min_of(left)
        .max_of(Amount::ZERO))
}

/// What the acts of the performer under the contracts other than `contract` still owe on the date of
/// `payment`: «До виплати» less the payments that name the act.
fn owed_by_other_acts(
    ctx: &dyn BoundedReads,
    payment: &Document,
    employee: Ref<EmployeeKind>,
    contract: Ref<GphContract>,
) -> Result<Amount> {
    let of = |t: &str| {
        posted_of_parties(
            ctx,
            &payment.org,
            &[t],
            &[employee.id()],
            None,
            Some(payment.date),
        )
    };
    let mut rest: HashMap<Id, Amount> = HashMap::new();
    for act in of(GPH_ACT)? {
        if act_employee(&act)? == Some(employee)
            && act.header.read(GphActHeader::F.contract)? != Some(contract)
        {
            rest.insert(act.id, act_amount(&act, GphActHeader::F.to_pay)?);
        }
    }
    if rest.is_empty() {
        return Ok(Amount::ZERO);
    }

    for paid in of(PAYMENT_DOC)?.iter().filter(|p| p.id != payment.id) {
        for row in paid.rows(T_PAYMENTS) {
            if let Some(act) = row_act(ctx, paid, row)?
                && let Some(left) = rest.get_mut(&act)
            {
                *left -= row.read_or_default(PaymentLine::F.amount)?;
            }
        }
    }
    Ok(rest.values().map(|a| a.max_of(Amount::ZERO)).sum())
}

/// What each of `advances` paid off of a debt no act of the program stands for: first its net, then
/// the taxes it withheld. The debt is the balance of 663 before the payment less what the acts and
/// the payments of the performer (`acts`, `payments`) had made of it by then.
pub(super) fn settled_debts(
    ctx: &dyn BoundedReads,
    employee: Ref<EmployeeKind>,
    (payments, acts): (&[Document], &[Document]),
    books: &mut HashMap<Id, bool>,
    advances: &[Advance],
) -> Result<Vec<Parts>> {
    let mut own: Option<Vec<(Moment, Amount)>> = None;
    let mut settled = Amount::ZERO;
    let mut out = vec![[Amount::ZERO; 3]; advances.len()];
    for (a, parts) in advances.iter().zip(&mut out) {
        if !pays(&a.payment.rows(T_PAYMENTS)[a.row], employee)? {
            continue;
        }
        let at = a.payment.moment();
        let balance = owed(ctx, &a.payment.org, employee, MomentBound::Before(at))?;
        // Nothing is owed, so nothing is left of the debt either.
        if !balance.is_positive() {
            continue;
        }

        let made = match &own {
            Some(made) => made,
            None => own.insert(made_by(ctx, employee, payments, acts, books)?),
        };
        let by_then: Amount = made.iter().filter(|(m, _)| *m < at).map(|(_, v)| *v).sum();
        let mut debt = (balance - by_then - settled).max_of(Amount::ZERO);
        for (part, paid) in parts.iter_mut().zip(a.parts) {
            *part = paid.min_of(debt).max_of(Amount::ZERO);
            debt -= *part;
            settled += *part;
        }
    }
    Ok(out)
}

/// What each act and each payment of the performer in the books adds to the balance of 663, with
/// its moment. It is read from the entries, the offsets of the advances included.
fn made_by(
    ctx: &dyn BoundedReads,
    employee: Ref<EmployeeKind>,
    payments: &[Document],
    acts: &[Document],
    books: &mut HashMap<Id, bool>,
) -> Result<Vec<(Moment, Amount)>> {
    let mut docs: Vec<&Document> = Vec::new();
    for p in payments {
        for row in p.rows(T_PAYMENTS) {
            if pays(row, employee)? {
                docs.push(p);
                break;
            }
        }
    }
    for a in acts {
        if act_employee(a)? == Some(employee) {
            docs.push(a);
        }
    }

    let id = employee.id().to_string();
    let mine = |account: &str, subs: &[Option<String>]| {
        account.starts_with(OTHER_EMPLOYEE_PAYMENTS.code())
            && subs.first().and_then(Option::as_deref) == Some(id.as_str())
    };
    let mut out = Vec::new();
    for d in docs {
        if !in_books_once(ctx, books, d)? {
            continue;
        }
        let mut made = Amount::ZERO;
        for e in ctx.recorder_entries(&d.id)? {
            let e = &e.entry;
            if mine(e.cr.code(), &e.cr_sub) {
                made += e.amount;
            }
            if mine(e.dr.code(), &e.dr_sub) {
                made -= e.amount;
            }
        }
        out.push((d.moment(), made));
    }
    Ok(out)
}
