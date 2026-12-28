//! The walk of line 15 over the months of a contract: what every month reduces and what the
//! adjustments registered later take up.

use module_sdk_ledger::prelude::*;

use super::supplies::Supplies;
use super::{Move, Registered, ReturnCredit};
use crate::invoices::queries::first_event::{ContractKey, DecreaseDate, EventKind, Step};

/// Whether a step of the timeline is a decrease line 15 is about: a return of goods, a decrease of
/// the price (not through `former`, the last day of the former rule: such a
/// decrease stays line 14 of the month its adjustment is registered in) or a refund of a
/// prepayment.
pub(super) fn is_decrease(step: &Step, former: Option<Date>) -> bool {
    let by_former_rule = former.is_some_and(|last| step.group.moment.date <= last);
    step.delta().is_negative()
        && step.group.events.iter().any(|e| match e.kind {
            EventKind::Return => !by_former_rule || e.adjustment_reason.is_none(),
            EventKind::Payment => e.gross.is_negative(),
            EventKind::Shipment
            | EventKind::Offset
            | EventKind::Netting
            | EventKind::NettingAdvance
            | EventKind::Transfer
            | EventKind::Held
            | EventKind::Credit => false,
        })
}

/// The walk of a contract through `period` ([`contract_credit`]).
#[derive(Debug, Default)]
pub(super) struct Walk {
    /// Line 15 of the period and the adjustments it leaves out of line 14.
    pub(super) credit: Option<ReturnCredit>,
    /// What line 15 has reduced through the period and no adjustment has taken up yet
    /// ([`super::outstanding`]).
    pub(super) outstanding: Vec<(Period, Amount)>,
    /// What the adjustments registered in the period took up of the line 15 of earlier periods.
    pub(super) taken: Vec<TakenUp>,
}

/// The part of a registered decreasing adjustment that repeats the decrease of the period
/// `period`, positive.
#[derive(Debug, Clone, Copy)]
pub(super) struct TakenUp {
    pub(super) period: Period,
    pub(super) adjustment: Id,
    /// With VAT: the sum of `base` and `vat` up to the rounding.
    gross: Amount,
    pub(super) base: Amount,
    pub(super) vat: Amount,
}

/// The first event and the credit of a contract, as the walk reads them.
pub(super) struct Books<'a> {
    pub(super) key: ContractKey,
    pub(super) steps: &'a [Step],
    pub(super) registered: &'a [Registered],
    /// Read only when a supply or a prepayment has no tax invoice ([`Supplies::load`]).
    pub(super) supplies: Option<Supplies>,
    /// The last day of the former rule on a decrease of the price ([`is_decrease`]).
    pub(super) price_former: Option<Date>,
    /// The last day of the former rule that did not tell the supplies apart
    /// ([`crate::model::changed_rules::LINE_15_BY_SUPPLIES`]).
    pub(super) former: Option<Date>,
}

impl<'a> Books<'a> {
    /// By the rules in force for the organization.
    pub(super) fn load(
        ctx: &dyn PostingReads,
        org: &Id,
        key: ContractKey,
        steps: &'a [Step],
        registered: &'a [Registered],
        price_former: Option<Date>,
    ) -> Result<Self> {
        let supplies = Supplies::load(ctx, org, steps, registered, price_former)?;
        Ok(Self {
            key,
            steps,
            registered,
            price_former,
            former: supplies.as_ref().and_then(|s| s.former),
            supplies,
        })
    }

    /// Whether some supply or prepayment bore no credit in a month with a decrease.
    pub(super) fn told_apart(&self) -> bool {
        self.supplies.is_some()
    }
}

/// [`contract_months`] for the last month, `period`.
pub(super) fn contract_credit(books: &Books<'_>, period: Period) -> Walk {
    match contract_months(books, period).pop() {
        Some((p, walk)) if p == period => walk,
        // No movement of the contract through the period means there is nothing to reduce.
        Some(_) | None => Walk::default(),
    }
}

/// Walks a contract month by month from its first movement through `until` and returns each month's
/// line 15 and what is outstanding at its end. Each month reads only the steps and registrations
/// through its own last day, so a walk with the data through `until` gives every month the same
/// result as a walk through that month.
pub(super) fn contract_months(books: &Books<'_>, until: Period) -> Vec<(Period, Walk)> {
    let Books {
        key,
        steps,
        registered,
        ..
    } = *books;
    let mut out = Vec::new();
    let first = steps
        .iter()
        .map(|s| s.group.moment.date)
        .chain(registered.iter().map(|r| r.date))
        .min();
    let Some(first) = first else {
        return out;
    };
    let mut waiting = Waiting::default();
    let mut month = Period::of(first);
    while month <= until {
        // The decreasing adjustments registered in the month take up what line 15 reduced.
        let mut taken: Vec<TakenUp> = Vec::new();
        let mut excluded = Vec::new();
        for r in registered
            .iter()
            .filter(|r| r.decrease && month.contains(r.date))
        {
            let parts = waiting.take_up(r);
            if !parts.is_empty() {
                let gross = parts.iter().map(|t| t.gross).sum();
                excluded.push((r.recorder, r.part(r.base, gross), r.part(r.vat, gross)));
            }
            taken.extend(parts);
        }

        // The returns and refunds of the month: the most line 15 of the month may reduce.
        let moves: Vec<&Step> = steps
            .iter()
            .filter(|s| month.contains(s.group.moment.date) && is_decrease(s, books.price_former))
            .collect();
        let returned: Amount = moves.iter().map(|s| s.delta().abs()).sum();
        let returned_vat: Amount = moves.iter().map(|s| s.delta_vat()).sum();
        let line = if returned.is_positive() {
            books.unreduced(&waiting, month).min_of(returned)
        } else {
            Amount::ZERO
        };
        let pending = waiting.months.clone();
        if line.is_positive() {
            waiting.months.push((month, line));
        }
        let late = books.late(month, &mut waiting.months);

        let mut credit = (line.is_positive() || !excluded.is_empty()).then(|| {
            let vat = if line.is_zero() {
                Amount::ZERO
            } else if line == returned {
                returned_vat
            } else {
                Amount::new(line.decimal() * returned_vat.decimal() / returned.decimal())
            };
            ReturnCredit {
                key,
                base: line - vat,
                vat,
                date: moves.last().map(|s| s.group.moment.date),
                moves: moves_of(steps, &moves),
                pending,
                excluded,
                reduced_in: taken.first().map(|t| t.period),
                ..Default::default()
            }
        });
        if let Some(late) = late {
            credit = Some(late.added_to(credit, books));
        }
        out.push((
            month,
            Walk {
                credit,
                outstanding: waiting.months.clone(),
                taken,
            },
        ));
        month = month.next();
    }
    out
}

impl Books<'_> {
    /// The credit to reduce at the end of `month` that line 15 has not reduced yet: above the first
    /// event of the contract or, when some of its supplies bore no credit, above the supplies that
    /// did ([`super::supplies`]).
    fn unreduced(&self, waiting: &Waiting, month: Period) -> Amount {
        let day = month.last_day();
        let whole = excess_credit(self.steps, self.registered, day) - waiting.after(None);
        let by_supplies = match &self.supplies {
            Some(s) if self.former.is_none_or(|last| day > last) => {
                s.excess(day, self.former) - waiting.after(self.former)
            }
            Some(_) | None => Amount::ZERO,
        };
        whole.max_of(by_supplies).max_of(Amount::ZERO)
    }
}

/// The registered credit above the first event of the contract through `day`.
pub(super) fn excess_credit(steps: &[Step], registered: &[Registered], day: Date) -> Amount {
    let cover = match steps.iter().rev().find(|s| s.group.moment.date <= day) {
        Some(step) => step.after,
        None => Amount::ZERO,
    };
    let credit: Amount = registered
        .iter()
        .filter(|r| r.date <= day)
        .map(|r| r.gross)
        .sum();
    (credit - cover).max_of(Amount::ZERO)
}

/// What line 15 has reduced and no registered adjustment has taken up yet, with VAT, by the period
/// of the line 15, the oldest first.
#[derive(Default)]
struct Waiting {
    months: Vec<(Period, Amount)>,
}

impl Waiting {
    /// Of the months after the day `last`, or of all of them.
    fn after(&self, last: Option<Date>) -> Amount {
        self.months
            .iter()
            .filter(|(month, _)| last.is_none_or(|last| month.last_day() > last))
            .map(|(_, gross)| *gross)
            .sum()
    }

    /// Takes up the decrease of the adjustment's own month if it came in time for its return, then
    /// the oldest ones.
    fn take_up(&mut self, adjustment: &Registered) -> Vec<TakenUp> {
        let mut left = adjustment.gross.abs();
        let mut taken = Vec::new();
        while left.is_positive() {
            let own = self
                .months
                .iter()
                .position(|(period, _)| Some(*period) == adjustment.own_month);
            let oldest = (!self.months.is_empty()).then_some(0);
            let Some(i) = own.or(oldest) else {
                break;
            };
            let (period, waiting) = &mut self.months[i];
            let gross = waiting.min_of(left);
            taken.push(TakenUp {
                period: *period,
                adjustment: adjustment.recorder,
                gross,
                base: adjustment.part(adjustment.base, gross),
                vat: adjustment.part(adjustment.vat, gross),
            });
            *waiting -= gross;
            left -= gross;
            if waiting.is_zero() {
                let _spent = self.months.remove(i);
            }
        }
        taken
    }
}

impl Registered {
    /// The part of `amount` (its base or VAT) that falls on `taken` of its gross.
    fn part(&self, amount: Amount, taken: Amount) -> Amount {
        let whole = self.gross.abs();
        if taken == whole {
            amount.abs()
        } else {
            Amount::new(amount.abs().decimal() * taken.decimal() / whole.decimal())
        }
    }
}

/// The returns of goods and the decreases of the price of a step, gross positive. A decrease held
/// until the settlement at the new price (`DecreaseDate::UntilSettled`) counts in the step that
/// releases it, not in the one of its own date.
fn returned_goods(step: &Step) -> Amount {
    step.group
        .events
        .iter()
        .filter(|e| {
            e.kind == EventKind::Return
                && (step.released || e.decrease_date != DecreaseDate::UntilSettled)
        })
        .map(|e| e.gross.abs())
        .sum()
}

/// The money refunds of a step, as a positive amount.
fn refunded(step: &Step) -> Amount {
    step.group
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Payment && e.gross.is_negative())
        .map(|e| e.gross.abs())
        .sum()
}

/// The [`Move`]s of the steps `of` of a contract. The returns of paid goods that a refund pays back
/// are taken from all the steps before it, the latest return first (unverified: no norm ties a
/// refund to a return; a refund entered «на підставі» a return belongs to that return anyway).
pub(super) fn moves_of(steps: &[Step], of: &[&Step]) -> Vec<Move> {
    // Returns whose own step did not lower the first event by the full value of their goods:
    // (return, the part not yet paid back).
    let mut unpaid: Vec<(Id, Amount)> = Vec::new();
    let mut out = Vec::new();
    for s in steps {
        let goods = returned_goods(s);
        let fall = (-s.delta()).max_of(Amount::ZERO);
        let returns = if goods.is_positive() {
            let lowered = fall.min_of(goods);
            if goods > lowered {
                unpaid.push((s.group.recorder, goods - lowered));
            }
            if lowered.is_positive() {
                vec![(s.group.recorder, lowered)]
            } else {
                Vec::new()
            }
        } else {
            paid_back(&mut unpaid, refunded(s), fall)
        };
        if of.iter().any(|m| std::ptr::eq(*m, s)) {
            out.push(Move {
                recorder: s.group.recorder,
                date: s.group.moment.date,
                gross: fall,
                vat: s.delta_vat().abs(),
                returns,
            });
        }
    }
    out
}

/// Pays back the `unpaid` returns with the `money` of a refund, the latest first. Gives those the
/// `fall` of the first event by the refund stands for.
fn paid_back(
    unpaid: &mut Vec<(Id, Amount)>,
    mut money: Amount,
    mut fall: Amount,
) -> Vec<(Id, Amount)> {
    let mut returns = Vec::new();
    while money.is_positive()
        && let Some((id, rest)) = unpaid.last_mut()
    {
        let take = money.min_of(*rest);
        let of_fall = take.min_of(fall);
        if of_fall.is_positive() {
            returns.push((*id, of_fall));
            fall -= of_fall;
        }
        *rest -= take;
        money -= take;
        if rest.is_zero() {
            unpaid.pop();
        }
    }
    returns
}
