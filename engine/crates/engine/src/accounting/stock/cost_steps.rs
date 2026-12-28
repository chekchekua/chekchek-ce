//! What the cost of an issue was, and how and when it changed: the steps that an amount computed
//! from the cost follows (the price difference of a return, the record on 072, the liabilities of
//! п. 198.5 ПКУ on fuel above the norm).
//!
//! An issue beyond the stock is valued provisionally; the receipt that covers the shortage corrects
//! its cost at its own date ([`COVER_OF`]: an additional charge is an expense without quantity, a
//! reversal a receipt without quantity). Every amount that depends on the cost changes on the same
//! date with the same sign, and the rows of the document itself keep the provisional cost (Закон
//! № 996-XIV ст. 9 ч. 5: the operation belongs to the period in which it was made).
//!
//! A calculator formerly added the additional charges to the rows of the document and did not see
//! the reversals. Its [`ChangedRule`] keeps the rows of the periods closed or filed before the
//! update: a charge such a row already has is not booked again ([`cost_steps`]). The posting of the
//! document again removes the rows first, so the calculator keeps what they had
//! ([`before_repost`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::NaiveDate;
use kernel::{Amount, Id, Moment, MomentBound};

use super::{COSTING, COVER_OF, COVER_TO, StockKey, ValuedLayout, store};
use crate::document::Document;
use crate::error::{Error, Result};
use crate::platform::ctx::ReadCtx;
use crate::platform::document::CostingRequest;
use crate::platform::ledger::calc::{CalcDifference, Calculator, DimKey, KeptRows, verify_full};
use crate::platform::ledger::derived::DerivedTx;
use crate::rule_start::{ChangedRule, fixed_through};
use crate::typed::AnyItemRef;

/// The cost of the rows of a document, by the line of the costing request.
pub type RowCosts = BTreeMap<i64, Amount>;

/// A change of the cost of a document at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostStep {
    pub at: Moment,
    /// Whether a later receipt changed the cost; the first step is the issue itself.
    pub correction: bool,
    /// The cost before the step (empty before the issue).
    pub before: RowCosts,
    pub after: RowCosts,
}

impl CostStep {
    /// The change of the cost of the row `line`; zero for a row without a cost.
    pub fn change_of(&self, line: i64) -> Amount {
        let cost = |costs: &RowCosts| -> Amount { costs.get(&line).copied().into_iter().sum() };
        cost(&self.after) - cost(&self.before)
    }
}

/// What the former rule of a calculator did with a cheaper receipt of a period closed or filed
/// before the update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormerReversal {
    /// It booked nothing: the closed period stays without it.
    LeftOut,
    /// The receipt was refused, so the books of the former rule have none.
    Refused,
}

/// A correction of the cost of one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Correction {
    at: Moment,
    line: i64,
    change: Amount,
}

/// What the rows of a document of a period fixed at the update had when it was posted again.
struct FormerCharges {
    recorder: Id,
    /// The moment of the last additional charge in the rows of the document ([`charges_booked`]).
    through: Option<Moment>,
}

/// The cost of the rows of a document.
struct Issued {
    at: Moment,
    own: RowCosts,
    /// In time order.
    corrections: Vec<Correction>,
}

/// [`Calculator::before_repost`] of a calculator `code` that follows the [`cost_steps`], with their
/// `register`, `rule` and `amounts`: which charges of later receipts the rows of the document
/// `recorder` have. The document posted again has the same ones.
pub fn before_repost(
    ctx: &ReadCtx<'_>,
    code: &str,
    recorder: &Id,
    register: &str,
    rule: &ChangedRule,
    amounts: impl Fn(&RowCosts) -> Result<Vec<Amount>>,
) -> Result<Option<KeptRows>> {
    let Some(doc) = ctx.document_opt(recorder)? else {
        return Ok(None);
    };
    let Some(issued) = costs_of(ctx, recorder, register)? else {
        return Ok(None);
    };
    if fixed_last(ctx, &doc.org, rule, &issued)?.is_none() {
        return Ok(None);
    }
    Ok(Some(Arc::new(FormerCharges {
        recorder: *recorder,
        through: charges_of_rows(ctx, code, recorder, &issued, amounts)?,
    })))
}

/// The steps of the cost of the rows that `doc` issued from the valued `register`, in time order;
/// empty while nothing is valued.
///
/// `amounts` gives the amounts of the entries that the calculator books for a cost: the rows of the
/// document in a period fixed at the update (`rule`) are recognised by them as the own cost or as
/// the cost with the first additional charges, and keep what they have. Call it before the rows of
/// the calculator are deleted.
pub fn cost_steps(
    tx: &DerivedTx<'_, '_>,
    doc: &Document,
    register: &str,
    (rule, reversal): (&ChangedRule, FormerReversal),
    amounts: impl Fn(&RowCosts) -> Result<Vec<Amount>>,
) -> Result<Vec<CostStep>> {
    let ctx = tx.read();
    let Some(mut issued) = costs_of(&ctx, &doc.id, register)? else {
        return Ok(Vec::new());
    };
    if let Some(last) = fixed_last(&ctx, &doc.org, rule, &issued)? {
        let mut kept = tx.kept_before_repost::<FormerCharges>();
        let charges = match kept.find(|k| k.recorder == doc.id) {
            Some(former) => former.through,
            None => charges_of_rows(&ctx, tx.code(), &doc.id, &issued, amounts)?,
        };
        let Issued {
            own, corrections, ..
        } = &mut issued;
        corrections.retain(|c| {
            let in_document = c.change.is_positive() && charges.is_some_and(|m| c.at <= m);
            if in_document {
                add(own, c.line, c.change);
            }
            let left_out =
                reversal == FormerReversal::LeftOut && c.change.is_negative() && c.at.date <= last;
            !in_document && !left_out
        });
    }
    Ok(steps(issued.at, issued.own, &issued.corrections))
}

/// The last day fixed at the update, if the document was issued by it and a later receipt corrected
/// its cost.
fn fixed_last(
    ctx: &ReadCtx<'_>,
    org: &Id,
    rule: &ChangedRule,
    issued: &Issued,
) -> Result<Option<NaiveDate>> {
    if issued.corrections.is_empty() {
        return Ok(None);
    }
    Ok(fixed_through(ctx, org, rule)?.filter(|last| issued.at.date <= *last))
}

/// The own cost of the rows of a document and its corrections; `None` while nothing is valued.
fn costs_of(ctx: &ReadCtx<'_>, recorder: &Id, register: &str) -> Result<Option<Issued>> {
    let layout = ValuedLayout::of(ctx.app(), register)?;
    let mut at = None;
    let mut own = RowCosts::new();
    let mut corrections = Vec::new();
    for m in ctx.recorder_movements(recorder)? {
        if m.register != register || m.source != COSTING {
            continue;
        }
        let has = |key: &str| m.attrs.as_ref().is_some_and(|a| a.get(key).is_some());
        let amount = m.row.amount(layout.amount_name)?;
        if has(COVER_OF) {
            corrections.push(Correction {
                at: m.moment,
                line: m.line_no,
                change: if m.sign < 0 { amount } else { -amount },
            });
        } else if m.sign < 0 && !has(COVER_TO) {
            at = Some(m.moment);
            add(&mut own, m.line_no, amount);
        }
    }
    corrections.sort_by_key(|c| (c.at, c.line));
    Ok(at.map(|at| Issued {
        at,
        own,
        corrections,
    }))
}

/// [`charges_booked`] by the stored rows of the calculator `code` in the document `recorder`.
fn charges_of_rows(
    ctx: &ReadCtx<'_>,
    code: &str,
    recorder: &Id,
    issued: &Issued,
    amounts: impl Fn(&RowCosts) -> Result<Vec<Amount>>,
) -> Result<Option<Moment>> {
    let booked = ctx
        .recorder_entries(recorder)?
        .into_iter()
        .filter(|e| e.source.as_str() == code && e.moment == issued.at)
        .map(|e| e.entry.amount)
        .collect();
    let booked = entry_amounts(booked);
    charges_booked(&issued.own, &issued.corrections, &booked, |costs| {
        Ok(entry_amounts(amounts(costs)?))
    })
}

/// The moment through which the rows of the document already have the additional charges: the
/// shortest run of them whose cost gives the amounts `booked`. `None` if the rows have the own cost
/// or neither (the document is posted again in a period opened after the update).
fn charges_booked(
    own: &RowCosts,
    corrections: &[Correction],
    booked: &[Amount],
    amounts: impl Fn(&RowCosts) -> Result<Vec<Amount>>,
) -> Result<Option<Moment>> {
    if amounts(own)? == booked {
        return Ok(None);
    }
    let mut costs = own.clone();
    let charges: Vec<&Correction> = corrections
        .iter()
        .filter(|c| c.change.is_positive())
        .collect();
    for of_moment in charges.chunk_by(|a, b| a.at == b.at) {
        for c in of_moment {
            add(&mut costs, c.line, c.change);
        }
        if amounts(&costs)? == booked {
            return Ok(of_moment.first().map(|c| c.at));
        }
    }
    Ok(None)
}

/// Amounts to compare: without zeros, which make no entry, in one order.
fn entry_amounts(mut amounts: Vec<Amount>) -> Vec<Amount> {
    amounts.retain(|a| !a.is_zero());
    amounts.sort();
    amounts
}

fn steps(issued: Moment, own: RowCosts, corrections: &[Correction]) -> Vec<CostStep> {
    let mut out = vec![CostStep {
        at: issued,
        correction: false,
        before: RowCosts::new(),
        after: own.clone(),
    }];
    let mut costs = own;
    for of_moment in corrections.chunk_by(|a, b| a.at == b.at) {
        let before = costs.clone();
        for c in of_moment {
            add(&mut costs, c.line, c.change);
        }
        if let Some(first) = of_moment.first() {
            out.push(CostStep {
                at: first.at,
                correction: true,
                before,
                after: costs.clone(),
            });
        }
    }
    out
}

fn add(costs: &mut RowCosts, line: i64, change: Amount) {
    *costs.entry(line).or_insert(Amount::ZERO) += change;
}

/// The cost keys of the changed `keys` of the valued `registers`, each once.
fn cost_keys(
    tx: &DerivedTx<'_, '_>,
    keys: &[DimKey],
    registers: &[&str],
) -> Result<BTreeSet<StockKey>> {
    let mut out = BTreeSet::new();
    for key in keys {
        if !registers.contains(&key.register.as_str()) {
            continue;
        }
        let layout = ValuedLayout::of(tx.app(), &key.register)?;
        out.extend(layout.key_of_dims(&key.dims)?);
    }
    Ok(out)
}

/// The documents whose amounts a change of the keys `keys` of the valued `registers` from `from`
/// may change: those with a request `marked` there from `from` on, and the earlier ones whose cost
/// a receipt from `from` on corrected.
pub fn recorders_of_keys(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    keys: &[DimKey],
    from: Moment,
    registers: &[&str],
    marked: impl Fn(&CostingRequest) -> Result<bool>,
) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    let layouts = store::Layouts::of(tx.app())?;
    for k in cost_keys(tx, keys, registers)? {
        for r in tx.costing_requests_at(
            org,
            k.register,
            &k.location,
            AnyItemRef(k.item),
            Some(MomentBound::Before(from)),
        )? {
            if marked(&r.request)? {
                out.insert(r.recorder_id);
            }
        }
        for id in store::cover_recorders_shared(tx, &layouts, org, &k, from)? {
            if out.contains(&id) {
                continue;
            }
            for r in tx.recorder_costing_requests(&id)? {
                if marked(&r.request)? {
                    out.insert(id);
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// [`Calculator::verify`] of a calculator that follows the [`cost_steps`]: the documents of the
/// periods fixed at the update keep the rows of the former `rule`, which a recalculation from
/// nothing cannot repeat, so they are not compared.
pub fn verify<C: Calculator + ?Sized>(
    calc: &C,
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    rule: &ChangedRule,
) -> Result<Vec<CalcDifference>> {
    let found = verify_full(calc, tx, org)?;
    if found.is_empty() {
        return Ok(found);
    }
    let Some(last) = fixed_through(&tx.read(), org, rule)? else {
        return Ok(found);
    };
    let mut out = Vec::new();
    for difference in found {
        let doc = tx.document_opt(&difference.recorder)?.ok_or_else(|| {
            Error::internal(format!("документ {} не знайдено", difference.recorder))
        })?;
        if doc.date > last {
            out.push(difference);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uah(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn at(date: &str) -> Moment {
        Moment::new(date.parse().unwrap(), 1)
    }

    fn change(date: &str, line: i64, change: &str) -> Correction {
        Correction {
            at: at(date),
            line,
            change: uah(change),
        }
    }

    /// The record on 072: one entry of the cost per row.
    fn per_row(costs: &RowCosts) -> Result<Vec<Amount>> {
        Ok(entry_amounts(costs.values().copied().collect()))
    }

    #[test]
    fn a_correction_is_a_step_of_its_own_date_with_its_sign() {
        let own = RowCosts::from([(1, uah("200")), (2, uah("50"))]);
        let found = steps(
            at("2026-03-10"),
            own.clone(),
            &[change("2026-04-05", 1, "20"), change("2026-04-08", 1, "-5")],
        );
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].at, &found[0].after), (at("2026-03-10"), &own));
        assert!(found[0].before.is_empty() && !found[0].correction);
        assert_eq!(found[1].at, at("2026-04-05"));
        assert_eq!(found[1].change_of(1), uah("20"));
        assert_eq!(found[1].change_of(3), Amount::ZERO);
        assert_eq!(found[2].after[&1], uah("215"));
        assert_eq!(found[2].after[&2], uah("50"));
    }

    #[test]
    fn the_rows_of_the_former_rule_show_the_charges_they_have() {
        let own = RowCosts::from([(1, uah("200"))]);
        let corrections = [
            change("2026-04-05", 1, "20"),
            change("2026-04-06", 1, "-7"),
            change("2026-04-08", 1, "10"),
        ];
        let through =
            |booked: &str| charges_booked(&own, &corrections, &[uah(booked)], per_row).unwrap();
        assert_eq!(through("200"), None);
        assert_eq!(through("220"), Some(at("2026-04-05")));
        assert_eq!(through("230"), Some(at("2026-04-08")));
        // Rows of neither cost: the document was changed since.
        assert_eq!(through("300"), None);
    }
}
