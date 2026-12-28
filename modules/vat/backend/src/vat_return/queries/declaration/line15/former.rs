//! Line 15 of the months of an earlier release: what its rule showed and what the rule by the
//! supplies gives ([`super::supplies`]).

use module_sdk_ledger::kernel::dates::OPEN_END;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::fixed_through;

use super::months::{Books, Walk, contract_months};
use super::supplies::kept_before;
use super::{
    ContractKey, Direction, Filings, TakeUp, first_event, former_rule_through, line15_contracts,
    registered_of, supplier_vat_payer,
};
use crate::control::queries::ratios::key_label;
use crate::model::changed_rules::LINE_15_BY_SUPPLIES;
use crate::model::rates::money;
use crate::rules::VatReturnNotice;

/// A month whose decrease of the credit the two rules count differently.
struct Difference {
    key: ContractKey,
    month: Period,
    /// The base and the VAT, positive.
    former: (Amount, Amount),
    due: (Amount, Amount),
    /// Whether a later adjustment of the supplier has not reduced the credit yet.
    open: bool,
    /// Whether the decrease is of goods returned before their tax invoice ([`super::late`]).
    late: bool,
}

/// The remarks on the months of `org` that `of` takes, given the last day of the former rule: of a
/// month under it, its figures stay and the accountant decides on the return given; of the first two
/// open ones, which the earlier release may have shown, the figures differ from its own.
fn remarks(
    ctx: &dyn PostingReads,
    org: &Id,
    of: impl Fn(Period, Option<Date>) -> bool,
) -> Result<Vec<Notice>> {
    if !kept_before(ctx, org)? {
        return Ok(Vec::new());
    }
    let fixed = fixed_through(ctx, org, &LINE_15_BY_SUPPLIES)?;
    let mut out = Vec::new();
    for key in line15_contracts(ctx, org, MomentBound::end_of_day(OPEN_END))?.decreases {
        for d in differences(ctx, org, key)? {
            let kept = fixed.is_some_and(|last| d.month.last_day() <= last);
            let says = if kept {
                d.open
            } else {
                fixed.is_none_or(|last| d.month <= Period::of(last).next().next())
            };
            if says && of(d.month, fixed) {
                out.push(remark(ctx, &d, kept)?);
            }
        }
    }
    Ok(out)
}

/// The remarks of the return of `period`.
pub fn former_rule_notes(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Vec<Notice>> {
    remarks(ctx, org, |month, _| month == period)
}

/// The remarks of the closing of `period`: its own and, in the first month after the former rule,
/// those of every month under it.
pub fn former_rule_in_closing(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<Notice>> {
    remarks(ctx, org, |month, fixed| {
        let first = fixed.is_some_and(|last| Period::of(last).next() == period);
        month == period || (first && month < period)
    })
}

fn remark(ctx: &dyn PostingReads, d: &Difference, kept: bool) -> Result<Notice> {
    let name = key_label(ctx, d.key)?;
    let sums = |(base, vat): (Amount, Amount)| format!("{}, ПДВ {}", money(base), money(vat));
    let (due, former) = (sums(d.due), sums(d.former));
    let month = d.month.label_ua();
    let why = if d.late {
        "товар чи передоплату повернуто до реєстрації податкової накладної, і попередня версія програми цього повернення не враховувала"
    } else {
        "за договором є поставка, аванс чи борг без зареєстрованої податкової накладної, і попередня версія програми зараховувала їх проти повернення"
    };
    let text = if kept {
        format!(
            "Рядок 15: {name} — за {month} кредит мав зменшитися на {due}, а показано {former}: {why}. Числа цього місяця не змінено. Якщо декларацію подано з показаною сумою, перевірте, чи потрібен уточнюючий розрахунок (п. 50.1 ПКУ); розрахунок коригування постачальника до цього повернення ще не зареєстровано"
        )
    } else {
        format!(
            "Рядок 15: {name} — за {month} кредит зменшено на {due}, за правилом попередньої версії програми було б {former}: {why}. Звірте рядок перед поданням декларації"
        )
    };
    Ok(Notice::new(VatReturnNotice::Line15FormerRule, text))
}

/// The months of a contract that the two rules count differently.
fn differences(ctx: &dyn PostingReads, org: &Id, key: ContractKey) -> Result<Vec<Difference>> {
    let through = MomentBound::end_of_day(OPEN_END);
    let Some(events) = first_event::load(ctx, org, Direction::In, through, Some(key))?.remove(&key)
    else {
        return Ok(Vec::new());
    };
    if events.iter().all(|e| e.vat.is_zero()) {
        return Ok(Vec::new());
    }
    let steps = first_event::walk(events);
    let price = former_rule_through(ctx, org)?;
    let mut filings = Filings::default();
    let take_up = TakeUp::OwnMonthFirst;
    let registered = registered_of(ctx, org, key, through, take_up, price, &mut filings)?;
    let books = Books::load(ctx, org, key, &steps, &registered, price)?;
    let mut out = Vec::new();
    for d in compare(books) {
        if supplier_vat_payer(ctx, key, d.month.last_day())? {
            out.push(d);
        }
    }
    Ok(out)
}

/// The months of the books of a contract that the two rules count differently.
fn compare(mut books: Books<'_>) -> Vec<Difference> {
    let days = books.steps.iter().map(|s| s.group.moment.date);
    let last = days.chain(books.registered.iter().map(|r| r.date)).max();
    let Some(last) = last.filter(|_| books.told_apart()).map(Period::of) else {
        return Vec::new();
    };
    books.former = None;
    let due = contract_months(&books, last);
    books.former = Some(OPEN_END);
    let former = contract_months(&books, last);
    let waits = |month: Period| {
        due.last()
            .is_some_and(|(_, w)| w.outstanding.iter().any(|(p, _)| *p == month))
    };
    due.iter()
        .zip(&former)
        .filter(|((_, due), (_, former))| reduced(due) != reduced(former))
        .map(|((month, due), (_, former))| Difference {
            key: books.key,
            month: *month,
            former: reduced(former),
            due: reduced(due),
            open: waits(*month),
            late: due.credit.as_ref().is_some_and(|r| r.invoice.is_some()),
        })
        .collect()
}

/// The base and the VAT a month reduced.
fn reduced(walk: &Walk) -> (Amount, Amount) {
    match &walk.credit {
        Some(r) => (r.base, r.vat),
        None => (Amount::ZERO, Amount::ZERO),
    }
}
