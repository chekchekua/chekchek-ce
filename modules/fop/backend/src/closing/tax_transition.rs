//! The part of the step `fop.income_check` for a legal entity that moved to the single tax
//! ([`crate::queries::tax_transition`]): what the periods closed or declared before the program knew
//! the rule have too much or too little in the income, and what the accountant had entered by hand
//! too: an income of a sale, a payment taken out of the income. The program changes neither: it names the document, the sum and what
//! to do.

use std::collections::BTreeSet;

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::date;
use crate::model::status::Timeline;
use crate::queries::commission_twice::{ByHand, by_hand, quarter, title};
use crate::queries::tax_transition::{
    Moved, What, contracts, decided_by_hand, former_rule_through, moved_to_single, of_contract,
};
use crate::rules::notices::FopNotice;

/// The warnings of the month.
pub(super) fn notices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    if !moved_to_single(ctx, org, timeline)? {
        return Ok(out);
    }
    let kept = former_rule_through(ctx, org)?;
    // The first month that the program books by the rule tells of all the earlier ones.
    let first = kept.is_some_and(|last| Period::of(dates::next_day(last)) == period);
    let (mut booked, mut as_booked) = (Vec::new(), Vec::new());
    for key in contracts(ctx, org, None)? {
        for moved in of_contract(ctx, org, timeline, key)? {
            if moved.as_booked {
                as_booked.push(moved);
            } else if Year::of(moved.at.moment.date) == period.year_of() {
                booked.push(moved);
            }
        }
    }
    for moved in not_corrected(ctx, org, &as_booked)? {
        if first || period.contains(moved.at.moment.date) {
            out.extend(before_update(ctx, moved)?);
        }
    }
    if !booked.is_empty() {
        out.extend(counted_twice(ctx, org, period, &booked)?);
    }
    Ok(out)
}

/// The records made by hand that the program has booked too: of the changes `booked` of the year of
/// `period`.
fn counted_twice(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    booked: &[Moved],
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let by_hand = Hand::of_year(ctx, org, period.year_of())?;
    for record in &by_hand.income {
        let same = of_record(record, booked, |moved| {
            matches!(moved.what, What::Shipped { .. }) && record.is(moved)
        });
        if let Some(same) = in_month(record, same, period) {
            out.push(income_twice(ctx, record, &same)?);
        }
    }
    for record in &by_hand.taken_out {
        let same = of_record(record, booked, |moved| {
            matches!(moved.what, What::PaidForEarlier(_))
                // Nobody is named: any payment of the quarter may be the one.
                && (record.is(moved) || record.0.agent.is_none() && record.of_quarter(moved))
        });
        let mut payments = Vec::with_capacity(same.len());
        for moved in same {
            if !decided_by_hand(ctx, &moved.at.recorder_id)? {
                payments.push(moved);
            }
        }
        if let Some(same) = in_month(record, payments, period) {
            out.push(taken_out_twice(ctx, record, &same)?);
        }
    }
    Ok(out)
}

/// A record of the income made by hand.
struct Record(ByHand);

impl Record {
    fn of_quarter(&self, moved: &Moved) -> bool {
        quarter(self.0.date) == quarter(moved.at.moment.date)
    }

    fn of_sum(&self, moved: &Moved) -> bool {
        let money = moved.what.money();
        [money.gross, money.in_income()].contains(&self.0.amount)
    }

    /// Whether the record may be about the change: of the same buyer in the same quarter, or on the
    /// same sum in the year (of the same buyer or of nobody), as
    /// [`crate::queries::commission_twice`].
    fn is(&self, moved: &Moved) -> bool {
        let same_buyer = self.0.agent == Some(moved.buyer);
        (same_buyer && self.of_quarter(moved))
            || ((same_buyer || self.0.agent.is_none()) && self.of_sum(moved))
    }
}

/// The records of a year made by hand. A record and its «Коригування» of the same sum say nothing
/// together and are in neither list.
struct Hand {
    income: Vec<Record>,
    /// Negative «Коригування».
    taken_out: Vec<Record>,
}

impl Hand {
    fn of_year(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Hand> {
        let (mut income, corrections) = by_hand(ctx, org, year.first_day(), year.last_day())?;
        let mut taken_out = Vec::new();
        for c in corrections {
            let of_record = income.iter().position(|r| {
                r.amount == c.amount
                    && (r.agent == c.agent || r.agent.is_none() || c.agent.is_none())
            });
            match of_record {
                Some(i) => {
                    income.remove(i);
                }
                None => taken_out.push(Record(c)),
            }
        }
        Ok(Hand {
            income: income.into_iter().map(Record).collect(),
            taken_out,
        })
    }
}

/// The changes the record may be about: of the same sum alone, when there are such.
fn of_record<'a>(
    record: &Record,
    booked: &'a [Moved],
    is: impl Fn(&Moved) -> bool,
) -> Vec<&'a Moved> {
    let mut same: Vec<&Moved> = booked.iter().filter(|moved| is(moved)).collect();
    if same.iter().any(|moved| record.of_sum(moved)) {
        same.retain(|moved| record.of_sum(moved));
    }
    same
}

/// The changes, when the month has the record or one of them.
fn in_month<'a>(record: &Record, same: Vec<&'a Moved>, period: Period) -> Option<Vec<&'a Moved>> {
    let of_month = !same.is_empty()
        && (period.contains(record.0.date)
            || same
                .iter()
                .any(|moved| period.contains(moved.at.moment.date)));
    of_month.then_some(same)
}

/// The sums of the changes in the income with the titles of their documents.
fn listed(ctx: &ReadCtx<'_>, same: &[&Moved], what: &str) -> Result<String> {
    let mut sums: Vec<(Id, Amount)> = Vec::new();
    for moved in same {
        let sum = moved.what.money().in_income();
        match sums.iter_mut().find(|(id, _)| *id == moved.at.recorder_id) {
            Some((_, total)) => *total += sum,
            None => sums.push((moved.at.recorder_id, sum)),
        }
    }
    let mut out = Vec::with_capacity(sums.len());
    for (document, sum) in sums {
        out.push(format!(
            "{} грн {what} «{}»",
            format::amount(sum),
            title(ctx, &document)?
        ));
    }
    Ok(out.join(", "))
}

/// The accountant had entered the income of a sale by hand, and now the program books it.
fn income_twice(ctx: &ReadCtx<'_>, record: &Record, same: &[&Moved]) -> Result<Notice> {
    let Record(record) = record;
    Ok(Notice::new(
        FopNotice::EarlierAdvanceTwice,
        format!(
            "Дохід може бути враховано двічі: «{}» на {} грн, а програма вже внесла до доходу {}",
            title(ctx, &record.document)?,
            format::amount(record.amount),
            listed(ctx, same, "за відвантаженням")?
        ),
    )
    .cause("Відвантаження за авансом, одержаним до переходу на єдиний податок, програма вносить до доходу сама (п. 292.3, 292.6 ПКУ)")
    .link(Link::Document {
        id: record.document,
    }))
}

/// The accountant had taken a payment out of the income by hand, and now the program does not count
/// it.
fn taken_out_twice(ctx: &ReadCtx<'_>, record: &Record, same: &[&Moved]) -> Result<Notice> {
    let Record(record) = record;
    Ok(Notice::new(
        FopNotice::EarlierSaleTakenOutTwice,
        format!(
            "Дохід може бути зменшено двічі: «{}» зменшує його на {} грн, а програма вже не бере до доходу {}",
            title(ctx, &record.document)?,
            format::amount(record.amount),
            listed(ctx, same, "з оплати")?
        ),
    )
    .cause("Оплату за продане до переходу на єдиний податок програма не вносить до доходу сама (пп. 6 п. 292.11 ПКУ)")
    .link(Link::Document {
        id: record.document,
    }))
}

/// The changes of the periods of the former rule that the records made by hand have not set right. A
/// record of the same sum settles one change; the rest of the records of a buyer settle the rest of
/// its changes of the quarter only when they are not less: a record on a smaller sum is about
/// something else, or about a part.
fn not_corrected<'a>(ctx: &ReadCtx<'_>, org: &Id, changes: &'a [Moved]) -> Result<Vec<&'a Moved>> {
    let years: BTreeSet<Year> = changes
        .iter()
        .map(|moved| Year::of(moved.at.moment.date))
        .collect();
    let mut out = Vec::new();
    for year in years {
        let Hand { income, taken_out } = Hand::of_year(ctx, org, year)?;
        let of_year = |is: fn(&What) -> bool| {
            changes
                .iter()
                .filter(|moved| Year::of(moved.at.moment.date) == year && is(&moved.what))
                .collect::<Vec<_>>()
        };
        let shipped = of_year(|what| matches!(what, What::Shipped { .. }));
        let paid = of_year(|what| matches!(what, What::PaidForEarlier(_)));
        out.extend(left_by(income, shipped));
        out.extend(left_by(taken_out, paid));
        // A refund is set right by its own class only.
        out.extend(of_year(|what| matches!(what, What::ReturnedNotIncome(_))));
    }
    Ok(out)
}

/// The changes that the records leave.
fn left_by(mut records: Vec<Record>, mut changes: Vec<&Moved>) -> Vec<&Moved> {
    changes.retain(|moved| {
        let same = records.iter().position(|record| {
            let buyer = record.0.agent;
            buyer.is_none_or(|buyer| buyer == moved.buyer) && record.of_sum(moved)
        });
        same.map(|i| records.remove(i)).is_none()
    });
    let entered = |moved: &Moved| -> Amount {
        let of_buyer = |record: &&Record| record.0.agent == Some(moved.buyer);
        let own = records.iter().filter(of_buyer);
        own.filter(|record| record.of_quarter(moved))
            .map(|record| record.0.amount)
            .sum()
    };
    let needed = |moved: &Moved| -> Amount {
        changes
            .iter()
            .filter(|other| {
                other.buyer == moved.buyer
                    && quarter(other.at.moment.date) == quarter(moved.at.moment.date)
            })
            .map(|other| other.what.money().in_income())
            .sum()
    };
    changes
        .iter()
        .copied()
        .filter(|moved| entered(moved) < needed(moved))
        .collect()
}

/// What a period of the former rule has too much or too little, unless the accountant decided on the
/// payment.
fn before_update(ctx: &ReadCtx<'_>, moved: &Moved) -> Result<Option<Notice>> {
    let document = moved.at.recorder_id;
    let of_payment = matches!(
        moved.what,
        What::PaidForEarlier(_) | What::ReturnedNotIncome(_)
    );
    if of_payment && decided_by_hand(ctx, &document)? {
        return Ok(None);
    }
    let (code, text) = too_much_or_too_little(moved, &title(ctx, &document)?);
    Ok(Some(
        Notice::new(code, text)
            .cause(
                "Період закрито чи задекларовано до оновлення програми, тож вона його не змінила",
            )
            .link(Link::Document { id: document }),
    ))
}

/// The notice of a change the program did not make; `title`: of its document.
fn too_much_or_too_little(moved: &Moved, title: &str) -> (FopNotice, String) {
    let day = date(moved.at.moment.date);
    let sum = format::amount(moved.what.money().in_income());
    match moved.what {
        What::PaidForEarlier(_) => (
            FopNotice::EarlierSaleInIncome,
            format!(
                "У доході єдиного податку є {sum} грн з оплати «{title}» ({day}) за продане до переходу на єдиний податок"
            ),
        ),
        What::ReturnedNotIncome(_) => (
            FopNotice::EarlierSaleInIncome,
            format!(
                "Дохід єдиного податку зменшено на {sum} грн поверненням «{title}» ({day}), хоча ці гроші доходом не були"
            ),
        ),
        What::Shipped { .. } => (
            FopNotice::EarlierAdvanceNotInIncome,
            format!(
                "У доході єдиного податку немає {sum} грн за відвантаженням «{title}» ({day}), оплаченим авансом до переходу на єдиний податок"
            ),
        ),
    }
}
