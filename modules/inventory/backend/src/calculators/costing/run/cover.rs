//! Cost corrections of the issues whose shortages a receipt covered. They are rows of the issue's
//! request dated at the receipt ([`CostingRun::cover_rows`]), added to the rows of the pass
//! ([`CostingRun::book_covers`]).

use std::collections::BTreeMap;

use chrono::Datelike;
use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{COVER_COST, COVER_OF, COVER_TO, COVER_UNITS, PROVISIONAL, STORNO};

use super::marks::{attr, transfer_origin};
use super::{CostingRun, ReqRows};
use crate::domain::costing::{
    Cover, CoverUnits, Event, EventKind, IssueRef, Positions, SplitPart, SplitSpec, StockKey, Tag,
    Target,
};

impl CostingRun<'_, '_, '_> {
    /// Adds the cost corrections of the issues whose shortages the event `ev` covered to the rows
    /// of each issue's request; [`CostingRun::flush`] writes them.
    pub(super) fn book_covers(
        &mut self,
        key: &StockKey,
        rows: &mut BTreeMap<(Id, i64), ReqRows>,
        ev: &Event,
        covers: &[Cover],
    ) -> Result<()> {
        for c in covers {
            let Some(r) = rows.get_mut(&(c.issue.recorder, c.issue.line)) else {
                return Err(Error::internal(format!(
                    "перерахунок собівартості: нестачу рядка {} документа {} покрито, але рядок не перераховувався",
                    c.issue.line, c.issue.recorder
                )));
            };
            let (movements, entries) = match &r.target {
                Some(Target::Split(spec)) => {
                    self.split_cover_rows(key, r, spec, c, ev.recorder, ev.moment)?
                }
                target => {
                    self.cover_rows(key, &r.req, target.as_ref(), c, ev.recorder, ev.moment)?
                }
            };
            if movements.is_empty() && entries.is_empty() {
                continue;
            }
            r.movements.extend(movements);
            r.entries.extend(entries);
        }
        Ok(())
    }

    /// The rows of the correction of the cost of the issue `req` the document `by` made at `at` by
    /// covering `c.qty` of its shortage (НП(С)БО 6 п. 6–8 — the date of the receipt):
    /// the key of the issue changes by the difference without quantity, and the other side is
    /// where the cost of the issue went — the debit of the request (Дт 902, 23, 91–93 with its
    /// subconto: situations 1–3 of a cover); a transfer or a receipt valued by the
    /// issue — the stock of the key that received the goods, which changes too; the shortage of a
    /// regrading at a fixed amount — its loss account. An issue of an earlier year is corrected
    /// the same way (situation 2): a receipt of the new year is a new operation, its difference is
    /// the cost of the goods sold of the current period (НП(С)БО 6 п. 6–8). Positive —
    /// an additional charge, negative — a red reversal. In a period closed before the update that
    /// brought this rule it stays on Дт 949 or Кт 719 ([`super::super::EARLIER_YEAR_COVER`]).
    fn cover_rows(
        &self,
        key: &StockKey,
        req: &StoredCostingRequest,
        target: Option<&Target>,
        c: &Cover,
        by: Id,
        at: Moment,
    ) -> Result<(Vec<RegMovement>, Vec<GlEntry>)> {
        if c.delta.is_zero() {
            return Ok((Vec::new(), Vec::new()));
        }
        let content = self.cover_content(c, by)?;
        let former = c.issue.moment.date.year() < at.date.year()
            && target_is_expense(target)
            && self.former_cover_rule(at.date)?;
        let correction = Correction {
            run: self,
            key,
            req,
            cover: c,
            by,
            at,
            former,
        };

        let mut movements = vec![correction.on_issue()?];
        movements.extend(correction.on_receiver(target)?);
        let entry = correction
            .entry(target)?
            .content(content)
            .line(req.request.line_no)
            .at(at);
        Ok((movements, vec![entry]))
    }

    /// The rows of the correction of the cost of an issue received as several items (`spec`): every
    /// part comes to its amount in the corrected cost ([`CostingRun::split_amounts`], by what is
    /// booked up to and including the receipt, but for the receipt of its own parts), and the rest is the expense of the request. The
    /// changes add up to the correction exactly.
    fn split_cover_rows(
        &self,
        key: &StockKey,
        rows: &ReqRows,
        spec: &SplitSpec,
        c: &Cover,
        by: Id,
        at: Moment,
    ) -> Result<(Vec<RegMovement>, Vec<GlEntry>)> {
        if c.delta.is_zero() {
            return Ok((Vec::new(), Vec::new()));
        }
        let content = self.cover_content(c, by)?;
        let correction = Correction {
            run: self,
            key,
            req: &rows.req,
            cover: c,
            by,
            at,
            former: false,
        };
        let total = c.delta - self.booked(rows, key)?;
        // Parts that came back and covered the shortage of the assembly they left correct its cost
        // at the moment of the issue itself: the issue does not depend on what it brought.
        let through = if at == rows.req.moment {
            at
        } else {
            Moment::new(at.date, at.seq + 1)
        };
        let (amounts, _) = self.split_amounts(spec, &rows.req, total, through)?;

        let mut movements = vec![correction.on_issue()?];
        let mut entries = Vec::with_capacity(spec.parts.len() + 1);
        let mut rest = c.delta;
        for (part, amount) in spec.parts.iter().zip(amounts) {
            let change = amount - self.booked(rows, &part.key)?;
            if change.is_zero() {
                continue;
            }
            rest -= change;
            movements.push(correction.on_part(part, change)?);
            entries.push(self.part_entry(part, &rows.req.request.cr_account, change)?);
        }
        if !rest.is_zero() {
            let r = &rows.req.request;
            entries.push(
                self.entry(&r.dr_account, &r.cr_account, rest)?
                    .dr_resolved_of(r),
            );
        }
        let stock_sub = correction.stock_sub()?;
        let entries = entries
            .into_iter()
            .map(|mut e| {
                e.cr_sub = stock_sub.clone();
                e.content(content.clone())
                    .line(rows.req.request.line_no)
                    .at(at)
            })
            .collect();
        Ok((movements, entries))
    }

    /// What the rows of an issue have put on `key` so far (negative on the key of the issue).
    fn booked(&self, rows: &ReqRows, key: &StockKey) -> Result<Amount> {
        let mut out = Amount::ZERO;
        for m in self.canonical(&rows.movements, rows.req.moment)? {
            if self.layouts.key_of(&m)?.as_ref() == Some(key) {
                out += if m.sign > 0 { m.amount } else { -m.amount };
            }
        }
        Ok(out)
    }

    /// The entry Дт the account of a part of a split issue Кт `credit`, without quantities.
    pub(super) fn part_entry(
        &self,
        part: &SplitPart,
        credit: &str,
        amount: Amount,
    ) -> Result<GlEntry> {
        let mut entry = self.entry(&part.account, credit, amount)?;
        entry.dr_sub = self
            .layout(part.key.register)?
            .subs(self.chart.get(&part.account), &part.key);
        Ok(entry)
    }

    /// The content of a correction ([`CostingRun::cover_rows`]): what was covered, by what, and
    /// the costs.
    fn cover_content(&self, c: &Cover, by: Id) -> Result<String> {
        let title = self.title(by)?;
        if c.qty.is_zero() && c.source == c.issue {
            // A correction that reached the key after this issue had taken its last units
            // (`CostState::last_out`).
            return Ok(format!(
                "Коригування собівартості: документ «{title}» змінив вартість товару, який уже вибув за цим рядком, — {}",
                module_sdk_ledger::format::amount(c.delta),
            ));
        }
        Ok(match c.prices {
            Some((provisional, actual)) => format!(
                "Коригування собівартості списаного понад залишок {}: {} покрито документом «{title}» — {} замість тимчасових {}",
                module_sdk_ledger::format::date(c.issue.moment.date),
                module_sdk_ledger::format::qty(c.qty),
                module_sdk_ledger::format::amount(actual),
                module_sdk_ledger::format::amount(provisional),
            ),
            // Situation 3 of a cover: the units went further.
            None => format!(
                "Коригування собівартості: {} з тимчасовою вартістю за документом «{}» (там списано понад залишок) покрито документом «{title}» — {}",
                module_sdk_ledger::format::qty(c.qty),
                self.title(c.source.recorder)?,
                module_sdk_ledger::format::amount(c.delta),
            ),
        })
    }

    fn title(&self, id: Id) -> Result<String> {
        self.tx
            .read()
            .document_title(&id)?
            .ok_or_else(|| Error::not_found("document", id, format!("Документ {id} не знайдено")))
    }

    /// The error for a movement from another source with a fixed amount that takes units beyond the
    /// stock of its key, or units whose cost is still provisional. The calculator cannot adjust its
    /// amount to the price of the receipt that covers them, so the difference would stay in the
    /// stock without units. No document of the program makes such a movement: they all issue
    /// through costing requests.
    pub(super) fn unanswered_movement(&self, key: &StockKey, ev: &Event) -> Result<Error> {
        let EventKind::Input { qty, .. } = &ev.kind else {
            return Err(Error::internal(
                "перерахунок собівартості: рух без запиту — не прямий рух",
            ));
        };
        let item = self.tx.read().names().get(&key.item.to_string());
        Ok(Error::business(format!(
            "Документ «{}» списує {} «{}» сумою, заданою в самому документі, понад залишок або з товару, собівартість якого ще тимчасова (його списано понад залишок і надходження його ще не покрило): таку суму програма не може довести до ціни надходження. Оформіть списання документом, що списує за собівартістю",
            self.title(ev.recorder)?,
            module_sdk_ledger::format::qty(-*qty),
            item,
        )))
    }
}

/// The correction of the cost of the issue `req` on `key` ([`CostingRun::cover_rows`]).
struct Correction<'r, 'c, 't, 'a> {
    run: &'r CostingRun<'c, 't, 'a>,
    key: &'r StockKey,
    req: &'r StoredCostingRequest,
    cover: &'r Cover,
    /// The document that covered the shortage, and when.
    by: Id,
    at: Moment,
    /// The former rule for an issue of an earlier year ([`super::super::EARLIER_YEAR_COVER`]).
    former: bool,
}

impl Correction<'_, '_, '_, '_> {
    /// A reversal is a red storno of the cost (Дт 902 Кт 281 −): the card of the key shows it as a
    /// negative issue, as the turnovers of the account have it.
    fn is_storno(&self) -> bool {
        self.cover.delta.is_negative() && !self.former
    }

    /// The movement on the key of the issue: the amount it loses (an additional charge) or gets
    /// back.
    fn on_issue(&self) -> Result<RegMovement> {
        let c = self.cover;
        let mut attrs = attr(COVER_OF, json!(self.by));
        if self.is_storno() {
            attrs[STORNO] = json!(true);
        }
        // Records the units and their provisional cost (its own shortage, or provisional units
        // another key passed on), because the liabilities of п. 198.5 ПКУ on them follow the tax
        // credit the receipt brings (`module_sdk_ledger::vat::conditional`).
        if let Some(provisional) = c.provisional {
            attrs[COVER_COST] = serde_json::to_value(module_sdk_ledger::stock::CoverCost {
                qty: c.qty,
                provisional,
            })
            .map_err(|e| Error::internal(format!("«{COVER_COST}»: {e}")))?;
        }
        let movement = if c.delta.is_positive() {
            RegMovement::expense(self.key.register)
        } else {
            RegMovement::receipt(self.key.register)
        };
        Ok(self.movement(movement, self.key, c.delta)?.attrs(attrs))
    }

    /// The movement on the key that received the goods, if the issue moved them to another one.
    fn on_receiver(&self, target: Option<&Target>) -> Result<Option<RegMovement>> {
        let Some((to, units)) = receiver_units(target, self.cover) else {
            return Ok(None);
        };
        let attrs = match target {
            Some(Target::Transfer(to)) => transfer_origin(self.key, to),
            Some(Target::Receive(_) | Target::Split(_)) | None => {
                Value::Object(serde_json::Map::new())
            }
        };
        self.receiver_movement(to, attrs, units, self.cover.delta)
            .map(Some)
    }

    /// The movement on the key of a part of a split issue: its share of the correction.
    fn on_part(&self, part: &SplitPart, change: Amount) -> Result<RegMovement> {
        let attrs = Value::Object(serde_json::Map::new());
        self.receiver_movement(&part.key, attrs, lot_units(self.cover, part.qty), change)
    }

    /// The correction by `change` on the key `to` that received the goods.
    fn receiver_movement(
        &self,
        to: &StockKey,
        mut attrs: Value,
        units: CoverUnits,
        change: Amount,
    ) -> Result<RegMovement> {
        attrs[COVER_TO] = json!(self.by);
        attrs[COVER_UNITS] = serde_json::to_value(units)
            .map_err(|e| Error::internal(format!("«{COVER_UNITS}» коригування: {e}")))?;
        if change.is_negative() && !self.former {
            attrs[STORNO] = json!(true);
        }
        let movement = if change.is_positive() {
            RegMovement::receipt(to.register)
        } else {
            RegMovement::expense(to.register)
        };
        Ok(self.movement(movement, to, change)?.attrs(attrs))
    }

    /// The subcontos of the stock account of the issue.
    fn stock_sub(&self) -> Result<[Option<String>; 3]> {
        let account = self.run.chart.get(&self.req.request.cr_account);
        Ok(self.run.layout(self.key.register)?.subs(account, self.key))
    }

    /// The entry of the difference against the stock account of the issue.
    fn entry(&self, target: Option<&Target>) -> Result<GlEntry> {
        let r = &self.req.request;
        let delta = self.cover.delta;
        let stock = self.run.account(&r.cr_account)?;
        let stock_sub = self.stock_sub()?;
        if !self.former {
            let (debit, debit_sub) = self.debit(target)?;
            let mut entry = GlEntry::between(self.run.account(&debit)?, stock, delta);
            entry.dr_sub = debit_sub;
            entry.cr_sub = stock_sub;
            return Ok(entry);
        }
        if delta.is_positive() {
            let expense = acc::OTHER_OPERATING_EXPENSE_ITEMS.account();
            let mut entry = GlEntry::between(expense, stock, delta);
            entry.cr_sub = stock_sub;
            Ok(entry)
        } else {
            let income = acc::OTHER_OPERATING_INCOME_ITEMS.account();
            let mut entry = GlEntry::between(stock, income, delta.abs());
            entry.dr_sub = stock_sub;
            Ok(entry)
        }
    }

    /// The account and the subcontos where the cost of the issue went.
    fn debit(&self, target: Option<&Target>) -> Result<(String, [Option<String>; 3])> {
        let r = &self.req.request;
        let to = match target {
            Some(Target::Transfer(to)) => to,
            Some(Target::Receive(spec)) => match &spec.fixed {
                Some(fixed) => return Ok((fixed.loss_account.clone(), fixed.loss_sub.clone())),
                None => &spec.key,
            },
            Some(Target::Split(_)) | None => {
                return Ok((r.dr_account.clone(), r.dr_sub.clone()));
            }
        };
        let subs = if r.dr_sub.iter().all(Option::is_none) {
            let account = self.run.chart.get(&r.dr_account);
            self.run.layout(to.register)?.subs(account, to)
        } else {
            r.dr_sub.clone()
        };
        Ok((r.dr_account.clone(), subs))
    }

    /// The movement `m` of the correction on `key`: zero quantity, the amount `change`, at the
    /// moment of the receipt.
    fn movement(&self, mut m: RegMovement, key: &StockKey, change: Amount) -> Result<RegMovement> {
        let layout = self.run.layout(key.register)?;
        for (name, value) in layout.dims(key, None) {
            m = m.dim(name, value);
        }
        Ok(m.qty(layout.qty_name, Qty::ZERO)
            .amount(layout.amount_name, change.abs())
            .line(self.req.request.line_no)
            .at(self.at))
    }
}

/// The key that received the goods of the issue that `c` corrects, and the units the correction
/// concerns there. `None` if the goods left the stock, and for a split issue, whose parts have
/// their own rows (`split_cover_rows`).
pub(super) fn receiver_units<'t>(
    target: Option<&'t Target>,
    c: &Cover,
) -> Option<(&'t StockKey, CoverUnits)> {
    match target {
        // The provisional units the correction concerns move on with the transfer: the
        // receiving key passes the correction to whoever holds them (`domain::costing::chain`).
        Some(Target::Transfer(to)) => Some((
            to,
            CoverUnits {
                source: c.of,
                positions: c.positions.clone(),
                keep: c.keep.clone(),
                provisional: c.provisional,
                path: c.path.clone(),
                whole: c.whole,
                depth: c.depth,
            },
        )),
        // Corrects the product of the issue: every unit of the lot takes its share.
        Some(Target::Receive(spec)) if spec.fixed.is_none() => {
            Some((&spec.key, lot_units(c, spec.qty)))
        }
        Some(Target::Receive(_) | Target::Split(_)) | None => None,
    }
}

/// The units of a lot of `qty` received from the issue: every unit takes its share. The lot keeps
/// the way of the correction: a kit taken apart where its parts were short returns them to cover
/// that very shortage, and without the way the correction would go round the ring forever.
fn lot_units(c: &Cover, qty: Qty) -> CoverUnits {
    CoverUnits {
        source: c.issue,
        positions: Positions::span(qty),
        keep: Positions::default(),
        provisional: None,
        path: c.path.clone(),
        whole: true,
        depth: c.depth,
    }
}

/// Whether the cost of an issue to `target` is an expense of its period rather than the stock of a
/// key that received the goods.
fn target_is_expense(target: Option<&Target>) -> bool {
    match target {
        None => true,
        Some(Target::Receive(spec)) => spec.fixed.is_some(),
        Some(Target::Transfer(_) | Target::Split(_)) => false,
    }
}

/// Stamps, on the tags that the rows of `own` pass on ([`PROVISIONAL`], `domain::costing::chain`),
/// the moment when the chain of `own`'s provisional units ends. For provisional units that a
/// transfer passes on, it is when `own`'s shortage is covered (`own_until`: `None` if there was
/// none, `Some(None)` if still open). On the product of a receipt valued by the issue, it is the
/// latest of that moment and those of the sources of the provisional units the issue took
/// (`taken`), and it stays open while any of them is open.
pub(super) fn stamp_until(
    movements: &mut [RegMovement],
    own: IssueRef,
    own_until: Option<Option<Moment>>,
    taken: &[Option<Moment>],
) -> Result<()> {
    let ends: Vec<Option<Moment>> = taken.iter().copied().chain(own_until).collect();
    let product_until = if ends.iter().any(Option::is_none) {
        None
    } else {
        ends.into_iter().flatten().max()
    };
    for m in movements {
        let Some(value) = m.attrs.as_mut().and_then(|a| a.get_mut(PROVISIONAL)) else {
            continue;
        };
        let mut tags: Vec<Tag> = serde_json::from_value(value.clone())
            .map_err(|e| Error::internal(format!("«{PROVISIONAL}»: {e}")))?;
        for t in tags.iter_mut().filter(|t| t.source == own) {
            if t.whole {
                t.until = product_until;
            } else if let Some(u) = own_until {
                t.until = u;
            }
        }
        *value = serde_json::to_value(&tags)
            .map_err(|e| Error::internal(format!("«{PROVISIONAL}»: {e}")))?;
    }
    Ok(())
}
