//! The VAT a return declares for its period, for the calendar of the reporting
//! (`regforms::DeclaredNet`): line 9 less line 17 without the negative value carried in
//! (line 16).
//!
//! «Усі показники у податковій звітності проставляються у гривнях без копійок з відповідним
//! округленням» (Порядок № 21 розд. III п. 4): the return rounds each line, and its total is the
//! sum of the rounded lines — not the rounded net of the books. The payer pays the total of the
//! return (п. 57.1 ПКУ), so the calendar takes it: with the rounded net a payment made exactly by
//! the return left a hryvnia or two «paid» or «owed» for the next month.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::role::{DeclarationPart, RoleReader};
use module_sdk_ledger::xml::{MovedAccrual, ReportPeriod};

use crate::invoices::registers::erpn;
use crate::vat_return::closing::snapshot;
use crate::vat_return::domain::lines;
use crate::vat_return::queries::declaration::{span_figures_but_10_4, span_of};

/// The entries of 641/ПДВ dated in `from..=to` that the return takes into another month: a
/// decreasing adjustment registered within its term is declared in the month it was drawn up (пп.
/// 192.1.1 ПКУ), and so is the credit of a tax invoice of type 14 (п. 198.2, 198.6, 208.2), while
/// the entry has the date of the registration. The roles of the entries tell the month
/// ([`RoleReader`]), as in the reconciliation of the return with the books. Such an entry closes 643
/// or 644 by a document registered in these days, so only the entries of those documents are read.
pub(super) fn moved_to_their_return(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<MovedAccrual>> {
    let registered: BTreeSet<Id> = erpn::registered_between(ctx, org, from, to)?
        .into_iter()
        .collect();
    if registered.is_empty() {
        return Ok(Vec::new());
    }

    let mut roles = RoleReader::new(ctx)?;
    let mut moved = Vec::new();
    for closed in [
        module_sdk_ledger::acc::TAX_LIABILITIES.code(),
        module_sdk_ledger::acc::TAX_CREDIT.code(),
    ] {
        let entries = ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(from),
            to: Some(to),
            dr: Some(module_sdk_ledger::acc::TAXES.code().into()),
            cr: Some(closed.into()),
            ..Default::default()
        })?;
        for e in entries
            .iter()
            .filter(|e| registered.contains(&e.recorder_id))
        {
            let Some(posting) = roles.role(e)? else {
                continue;
            };
            let Some(part) = posting.role.part() else {
                continue;
            };
            if Period::of(posting.declared) == Period::of(e.moment.date) {
                continue;
            }
            let effect = roles.effect(&e.entry, part);
            moved.push(MovedAccrual {
                booked: e.moment.date,
                declared: posting.declared,
                net: match part {
                    DeclarationPart::Liabilities => effect,
                    DeclarationPart::Credit => -effect,
                },
            });
        }
    }
    Ok(moved)
}

/// The net the return of `period` declares, given the net accrual `books` of account 641/ПДВ: the
/// figures kept with the closed month, else the lines of the period made anew. `None` when the
/// return differs from the books by more than the rounding of its lines can make
/// ([`lines::rounding_bound`]): the books hold an entry the return does not know (a manual entry,
/// an amending return posted in the period), and the accrual of the books stays.
pub(super) fn net_of_period(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
    books: Amount,
) -> Result<Option<Amount>> {
    let last = Period::of(period.last_day());
    let of_books = |net: &Amount| (*net - books).abs() <= lines::rounding_bound();
    if let Some(net) = snapshot::net_of_closed(ctx, org, last)?.filter(of_books) {
        return Ok(Some(net));
    }
    let span = span_of(ctx, org, last)?;
    let figures = span_figures_but_10_4(ctx, org, &span)?;
    Ok(Some(figures.liabilities() - figures.credit_without_carry()).filter(of_books))
}
