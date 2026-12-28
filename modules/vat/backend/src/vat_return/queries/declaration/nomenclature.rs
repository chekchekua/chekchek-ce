//! Line 15 of the buyer for a change of the nomenclature of an advance (a provisional decision).
//! Example: the buyer paid an advance on the supplier's tax invoice at 20 % (the credit 1 000,00),
//! and the goods came at 7 % (the VAT 392,52). The advance tax invoice's credit in excess of the
//! goods' VAT (607,48) is the decrease in the calculation of adjustment with the code 104, which
//! the supplier draws up and the buyer registers (п. 192.1 ПКУ). If it is not registered by the end
//! of the receipt's month, the credit is reduced in that month anyway (пп. «б» пп. 192.1.1 ПКУ:
//! «отримувач відповідно зменшує суму податкового кредиту за результатами такого податкового
//! періоду»; ЗІР 101.13 № 36163: «незалежно від того, вживались платником податку заходи щодо його
//! реєстрації чи ні»), by line 15 on the accountant's statement, column Б only (the compensation
//! 6 000,00 did not change). The mechanism is the same as for a return without the supplier's
//! adjustment ([`super::line15`]): the adjustment registered later is not shown again, and the
//! calculator `vat.line15` reverses its entry.
//!
//! Which advances a receipt takes, and at which rates, comes from the core lots
//! (`module_sdk_ledger::vat::advance_lots`, direction `IN`), the single rule behind the seller's
//! code 104 adjustment and its entries. In the reverse case (7 % paid, 20 % received), the credit
//! increases only through the registered adjustment (пп. 192.1.2 ПКУ, п. 198.6), so nothing happens
//! here.

use std::collections::VecDeque;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::DealKey;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::{VatRate, VatRates};
use module_sdk_ledger::vat::{advance_lots, advance_lots::Taken};

use crate::invoices::documents::INCOMING_ADJUSTMENT;
use crate::invoices::documents::incoming_tax_adjustment::IncomingTaxAdjustmentHeader;
use crate::invoices::documents::tax_adjustment::{self, Effect};
use crate::invoices::queries::first_event::{self, ContractKey, EventKind};
use crate::model::codes::{AdjustmentKind, AdjustmentReason};
use crate::registers::vat_invoices::{InvoiceDirection, InvoiceKind, REGISTER, VatInvoiceRecord};

/// The tax credit decrease from a receipt that took an advance at a different rate from its goods:
/// what line 15 of the receipt's month reduces while the supplier's adjustment is not registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NomenclatureDecrease {
    /// The receipt (the document the accountant's statement is drawn up for).
    pub receipt: Id,
    pub date: Date,
    /// The rate of the supplier's tax invoice on the advance (the column of table 2.2 of Д1).
    pub rate: VatRate,
    /// The month of that tax invoice, that is, of the payment it is drawn up on (графа 3.1).
    pub invoice: Period,
    /// The VAT the credit decreases by, positive.
    pub vat: Amount,
}

/// One month of a contract's walk: the decreases line 15 makes and the registered adjustments that
/// repeat an earlier decrease.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NomenclatureMonth {
    pub decreases: Vec<NomenclatureDecrease>,
    /// `(adjustment, base, vat)` left out of line 14: the base and VAT with which the line would
    /// take them, negated (for a change of the nomenclature: base −607,48, VAT +607,48).
    pub excluded: Vec<(Id, Amount, Amount)>,
    pub reduced_in: Option<Period>,
}

/// A registered incoming adjustment that decreases the credit for a change of the nomenclature:
/// the kind «Зміна номенклатури» that decreases it, or a decrease for the reason «Зміна
/// номенклатури» (another regime).
struct Registered {
    id: Id,
    date: Date,
    /// The base and the VAT of line 14 (signed as the line takes them).
    base: Amount,
    vat: Amount,
}

fn registered(ctx: &dyn PostingReads, org: &Id, key: ContractKey) -> Result<Vec<Registered>> {
    let h = IncomingTaxAdjustmentHeader::F;
    // By the movements of `vat.invoices` (the registered credit), not by the status of the
    // documents: the calculator `vat.line15` reads them while the adjustment is being posted.
    let mut seen: Vec<Id> = Vec::new();
    let mut out = Vec::new();
    for m in ctx.movements(
        &MovementQuery::new(REGISTER, *org).filter(
            key.rows()
                .eq("direction", InvoiceDirection::In.code())
                .eq("kind", InvoiceKind::Adjustment.code()),
        ),
    )? {
        if seen.contains(&m.recorder_id) {
            continue;
        }
        seen.push(m.recorder_id);
        let Some(d) = ctx.document_opt(&m.recorder_id)? else {
            continue;
        };
        if d.doc_type != INCOMING_ADJUSTMENT {
            continue;
        }
        let kind = d.header.read(h.kind)?;
        let nomenclature = kind == Some(AdjustmentKind::Nomenclature)
            || d.header.read(h.reason)? == Some(AdjustmentReason::Nomenclature);
        if !nomenclature
            || crate::invoices::documents::incoming_tax_adjustment::effect(&d)? != Effect::Decrease
        {
            continue;
        }
        let (vat, base, _) =
            tax_adjustment::signed_change_of(kind, d.rows(crate::invoices::documents::rows::ROWS))?;
        out.push(Registered {
            id: d.id,
            date: m.moment.date,
            base,
            vat,
        });
    }
    Ok(out)
}

/// The tax credit that the supplier's registered tax invoices on advances of the contract `key`
/// gave through `through`, by the day of each movement (signed VAT from the `vat.invoices`
/// movements, as the calculator reads them while a document is being posted). It is the most a
/// change of the nomenclature can decrease: an advance without a registered tax invoice gave no
/// credit (пп. «б» пп. 192.1.1 ПКУ: the recipient decreases the credit it «збільшив … у зв'язку з
/// отриманням таких товарів»). It is read once for the whole walk of the contract
/// ([`credit_through`]).
fn advance_credits(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    through: Date,
) -> Result<Vec<(Date, Amount)>> {
    let mut out = Vec::new();
    let mut of_advance: Vec<(Id, bool)> = Vec::new();
    for m in ctx.movements(
        &MovementQuery::new(REGISTER, *org)
            .filter(
                key.rows()
                    .eq("direction", InvoiceDirection::In.code())
                    .eq("kind", InvoiceKind::Invoice.code()),
            )
            .through(MomentBound::end_of_day(through)),
    )? {
        let advance = match of_advance.iter().find(|(id, _)| *id == m.recorder_id) {
            Some((_, a)) => *a,
            None => {
                let a = match ctx.document_opt(&m.recorder_id)? {
                    Some(d) => {
                        crate::invoices::documents::incoming_tax_invoice::of_advance(ctx, &d)?
                    }
                    None => false,
                };
                of_advance.push((m.recorder_id, a));
                a
            }
        };
        if advance {
            let vat = m.row.amount(VatInvoiceRecord::F.vat.name())?;
            out.push((m.moment.date, if m.sign < 0 { -vat } else { vat }));
        }
    }
    Ok(out)
}

/// The credit of [`advance_credits`] through `date`.
fn credit_through(credits: &[(Date, Amount)], date: Date) -> Amount {
    credits
        .iter()
        .filter(|(d, _)| *d <= date)
        .map(|(_, vat)| *vat)
        .sum()
}

/// Whether the advances and supplies of a contract have more than one rate. A lot carries the rate
/// of the event that raised the advance, and a supply takes lots at the rate of its event (both by
/// `attrs.vatRate`, else by basis points, [`advance_lots::AdvanceRate::of_event`]). So events of a
/// single rate change no nomenclature, and the lots need no walk. Nettings and balance transfers
/// create no lot with a rate.
fn several_rates(steps: &[first_event::Step]) -> bool {
    let mut rates = steps
        .iter()
        .flat_map(|s| &s.group.events)
        .filter(|e| {
            !matches!(
                e.kind,
                EventKind::Offset
                    | EventKind::Netting
                    | EventKind::NettingAdvance
                    | EventKind::Transfer
            )
        })
        .map(|e| e.rate);
    match rates.next() {
        Some(first) => rates.any(|r| r != first),
        None => false,
    }
}

/// A receipt that takes an advance: its step, the rates of its date, its lines by rate and the
/// part of it the advance covers.
struct Covered<'a> {
    step: &'a first_event::Step,
    rates: VatRates,
    lines: Vec<(VatRate, Amount)>,
    covered: Amount,
}

/// The decreases from the receipts of the contract `key`, walked by `steps` (direction `IN`): for
/// each receipt and tax invoice on an advance, the amount by which the credit that the lots taken
/// at another rate gave exceeds the VAT of the goods. That credit comes from the registered tax
/// invoices on advances ([`advance_credits`], through the end of the receipt's month) that earlier
/// receipts did not take, lots of the same rate first, as the receipt takes them. An advance
/// without a registered tax invoice gave none, so its change decreases nothing. The lots before
/// each receipt come from one walk of the contract ([`advance_lots::replay_before_each`]).
fn decreases(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    steps: &[first_event::Step],
) -> Result<Vec<NomenclatureDecrease>> {
    let (Some(counterparty), Some(contract)) = (key.counterparty, key.contract) else {
        return Ok(Vec::new());
    };
    let mut out: Vec<NomenclatureDecrease> = Vec::new();
    if !several_rates(steps) {
        return Ok(out);
    }
    let receipts: Vec<&first_event::Step> = steps
        .iter()
        .filter(|s| !s.released && s.group.has(EventKind::Shipment))
        .collect();
    // If the contract has no registered tax invoice on an advance through its last receipt, there
    // is no credit for a change of the nomenclature to decrease, so the lots are not walked.
    let Some(last) = receipts.iter().map(|s| s.group.moment.date).max() else {
        return Ok(out);
    };
    let credits = advance_credits(ctx, org, key, Period::of(last).last_day())?;
    if !credit_through(&credits, Period::of(last).last_day()).is_positive() {
        return Ok(out);
    }
    let covered = covered_receipts(ctx, receipts)?;
    // Computes the lots before each receipt, with one walk per run of receipts that have the same
    // list of rates.
    let deal = (&counterparty, &contract, DealKey::Contract);
    let mut lots_before = Vec::with_capacity(covered.len());
    for run in covered.chunk_by(|a, b| a.rates == b.rates) {
        let points: Vec<Moment> = run.iter().map(|c| c.step.group.moment).collect();
        let rates = &run[0].rates;
        lots_before.extend(advance_lots::replay_before_each(
            ctx,
            org,
            module_sdk_ledger::vat::IN,
            deal,
            &points,
            rates,
        )?);
    }

    // The advance tax invoice credit that receipts have taken so far.
    let mut used = Amount::ZERO;
    for (c, mut lots) in covered.into_iter().zip(lots_before) {
        let taken = lots.take_for_supply(&c.lines, c.covered)?;
        let month_end = Period::of(c.step.group.moment.date).last_day();
        let mut credit = CreditLeft {
            left: (credit_through(&credits, month_end) - used).max_of(Amount::ZERO),
            used,
        };
        out.extend(c.decreases(ctx, &taken, &mut credit)?);
        used = credit.used;
    }
    Ok(out)
}

/// The receipts that take an advance.
fn covered_receipts<'a>(
    ctx: &dyn PostingReads,
    receipts: Vec<&'a first_event::Step>,
) -> Result<Vec<Covered<'a>>> {
    let mut covered: Vec<Covered<'a>> = Vec::new();
    for step in receipts {
        let date = step.group.moment.date;
        let rates = match covered.last() {
            Some(c) if c.step.group.moment.date == date => c.rates.clone(),
            Some(_) | None => VatRates::on(ctx, date)?,
        };
        let supplies = step
            .group
            .events
            .iter()
            .filter(|e| e.kind == EventKind::Shipment)
            .map(|e| (e.rate, e.gross));
        let lines = advance_lots::supply_lines(supplies)?;
        let shipped: Amount = lines.iter().map(|l| l.1).sum();
        let part = shipped - step.delta().max_of(Amount::ZERO);
        if part.is_positive() {
            covered.push(Covered {
                step,
                rates,
                lines,
                covered: part,
            });
        }
    }
    Ok(covered)
}

/// The credit of the advance tax invoices a receipt may take.
struct CreditLeft {
    left: Amount,
    /// What this and the earlier receipts have taken.
    used: Amount,
}

impl CreditLeft {
    fn take(&mut self, vat: Amount) -> Amount {
        let taken = vat.min_of(self.left);
        self.left -= taken;
        self.used += taken;
        taken
    }
}

impl Covered<'_> {
    /// The decreases of the receipt from the lots it took, one per payment.
    fn decreases(
        &self,
        ctx: &dyn PostingReads,
        taken: &[Taken],
        credit: &mut CreditLeft,
    ) -> Result<Vec<NomenclatureDecrease>> {
        // The parts at the rate of the goods take their credit first.
        let mut payments: Vec<Id> = Vec::new();
        for t in taken {
            if !t.changes_rate() {
                let _credited = credit.take(t.vat);
            } else if !payments.contains(&t.recorder) {
                payments.push(t.recorder);
            }
        }

        let mut out = Vec::new();
        for payment in payments {
            let parts: Vec<&Taken> = taken
                .iter()
                .filter(|t| t.recorder == payment && t.changes_rate())
                .collect();
            let credited = credit.take(parts.iter().map(|t| t.vat).sum());
            let mut goods = Amount::ZERO;
            for t in &parts {
                goods += t.vat_at_supply_rate(&self.rates)?;
            }
            let vat = credited - goods;
            if !vat.is_positive() {
                continue;
            }
            let largest = parts.iter().max_by_key(|t| t.vat);
            let Some(rate) = largest.and_then(|t| t.from.known()) else {
                continue;
            };
            out.push(NomenclatureDecrease {
                receipt: self.step.group.recorder,
                date: self.step.group.moment.date,
                rate,
                invoice: Period::of(ctx.document(&payment)?.date),
                vat,
            });
        }
        Ok(out)
    }
}

/// Walks a contract month by month through `until`: the decreases each month's line 15 makes (what
/// the adjustments registered in the month do not cover), and the adjustments registered later that
/// repeat them, which are left out of line 14.
pub fn months(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    steps: &[first_event::Step],
    until: Period,
) -> Result<Vec<(Period, NomenclatureMonth)>> {
    let all = decreases(ctx, org, key, steps)?;
    let mut out = Vec::new();
    // With no line 15 decrease, no adjustment registered later can repeat one, so there is nothing
    // to read.
    if all.is_empty() {
        return Ok(out);
    }
    let regs = registered(ctx, org, key)?;
    let Some(first) = all
        .iter()
        .map(|d| d.date)
        .chain(regs.iter().map(|r| r.date))
        .min()
    else {
        return Ok(out);
    };
    let mut month = Period::of(first);
    if month > until {
        return Ok(out);
    }
    // What line 15 has reduced and no registered adjustment has taken up yet, the oldest first.
    let mut reduced: VecDeque<(Period, Amount)> = VecDeque::new();
    loop {
        let mut m = NomenclatureMonth::default();
        let mut registered_left = Amount::ZERO;
        for r in regs.iter().filter(|r| month.contains(r.date)) {
            let whole = -r.vat;
            let mut left = whole;
            while left.is_positive() && !reduced.is_empty() {
                let take = reduced[0].1.min_of(left);
                m.reduced_in.get_or_insert(reduced[0].0);
                reduced[0].1 -= take;
                left -= take;
                if reduced[0].1.is_zero() {
                    reduced.pop_front();
                }
            }
            let taken = whole - left;
            if taken.is_positive() {
                let share = |a: Amount| {
                    if taken == whole {
                        a
                    } else {
                        Amount::new(a.decimal() * taken.decimal() / whole.decimal())
                    }
                };
                m.excluded.push((r.id, share(-r.base), share(-r.vat)));
            }
            registered_left += left;
        }
        let of_month: Vec<&NomenclatureDecrease> =
            all.iter().filter(|d| month.contains(d.date)).collect();
        let due: Amount = of_month.iter().map(|d| d.vat).sum();
        let line = (due - registered_left).max_of(Amount::ZERO);
        if line.is_positive() {
            reduced.push_back((month, line));
            // Scales the month's decreases to the line when an adjustment of the month took part of
            // them; the last decrease takes the remainder.
            let mut rest = line;
            for (i, d) in of_month.iter().enumerate() {
                let vat = if i + 1 == of_month.len() {
                    rest
                } else if line == due {
                    d.vat
                } else {
                    Amount::new(d.vat.decimal() * line.decimal() / due.decimal())
                };
                rest -= vat;
                if vat.is_positive() {
                    m.decreases.push(NomenclatureDecrease {
                        vat,
                        ..(*d).clone()
                    });
                }
            }
        }
        if !m.decreases.is_empty() || !m.excluded.is_empty() {
            out.push((month, m));
        }
        if month >= until {
            return Ok(out);
        }
        month = month.next();
    }
}
