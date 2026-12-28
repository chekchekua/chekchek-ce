//! Builds the control figures of the contracts ([`compute`]): the first event, what waits on 643
//! for a registration, the compensating liabilities, the issued documents, the decreases without an
//! adjustment and the balances of 643.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::vat::{Kind643, liability};

use super::currency::{AtInvoiceRate, returns_at_invoice_rate};
use super::{
    ContractControl, OpenDecrease, awaiting_buyer, awaiting_registration, consolidated_issued,
    expired_decreases, first_event_invoice_dates, invoiced_through,
};
use crate::domain::dates::DATA_START;
use crate::domain::rules::DeadlineRules;
use crate::invoices::queries::first_event::{
    self, ContractKey, DecreaseDate, Direction, EventKind, Step,
};
use crate::registers::vat_invoices::{InvoiceBasis, InvoiceDirection, REGISTER, VatInvoiceRecord};

/// Control figures of all contracts with VAT activity (sales side) for a period.
pub fn compute(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<ContractControl>> {
    let mut controls = Controls {
        ctx,
        org,
        period,
        by_contract: BTreeMap::new(),
        closed_roundings: BTreeMap::new(),
    };
    let decreases = controls.add_first_event()?;
    controls.add_waiting_registration()?;
    controls.add_compensating()?;
    controls.add_explained()?;
    controls.add_issued()?;
    controls.add_open_decreases(decreases)?;
    controls.add_balances()?;

    controls.drop_closed_roundings();

    let mut out: Vec<ContractControl> = controls.by_contract.into_values().collect();
    for control in &mut out {
        control.expected643_kinds = control.expected_kinds();
    }
    Ok(out)
}

/// The decreases of the first event by contract, in their order.
type Decreases = BTreeMap<ContractKey, Vec<OpenDecrease>>;

/// The figures being built, by contract.
struct Controls<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    by_contract: BTreeMap<ContractKey, ContractControl>,
    /// The kopecks of rounding in the expected balance of the contracts without an open advance
    /// ([`AdvanceVat::closed_rounding`]).
    closed_roundings: BTreeMap<ContractKey, Amount>,
}

impl Controls<'_, '_> {
    fn of(&mut self, key: ContractKey) -> &mut ContractControl {
        self.by_contract
            .entry(key)
            .or_insert_with(|| ContractControl {
                key,
                ..Default::default()
            })
    }

    /// The first event of the sales: its increases and decreases of the period, and the VAT of the
    /// advances not closed at its end. Returns every decrease through the end of the period.
    fn add_first_event(&mut self) -> Result<Decreases> {
        let end = MomentBound::end_of_day(self.period.last_day());
        let period = self.period;
        let mut decreases = Decreases::new();
        for (key, events) in first_event::load(self.ctx, self.org, Direction::Out, end, None)? {
            let misplaced = first_event::misplaced_returns(&events);
            let mut advance_vat = AdvanceVat::default();
            let mut first_event = Amount::ZERO;
            let steps = first_event::steps(self.ctx, events)?;
            let at_rate = returns_at_invoice_rate(self.ctx, key, &steps)?;
            for (step, at_rate) in steps.iter().zip(at_rate) {
                let decrease = open_decrease(step, at_rate);
                advance_vat.add(step);
                first_event += step.delta();
                if period.contains(step.group.moment.date) && !step.released {
                    add_turnover(self.of(key), step, decrease.gross);
                }
                if step.delta().is_negative() {
                    decreases.entry(key).or_default().push(decrease);
                }
            }
            let control = self.of(key);
            control.expected643 = advance_vat.required - advance_vat.shipped;
            control.awaiting_settlement = advance_vat.held;
            control.first_event = first_event;
            control.misplaced_returns = misplaced;
            if let Some(rounding) = advance_vat.closed_rounding() {
                self.closed_roundings.insert(key, rounding);
            }
        }
        Ok(decreases)
    }

    /// The VAT of three tax invoices may be 10 000,01 against 10 000,00 of the shipment. The
    /// shipment that closes the advances takes their whole VAT off 643 and books the kopeck Дт 949
    /// Кт 641, so 643 does not hold it: a balance without the kopeck is as expected.
    fn drop_closed_roundings(&mut self) {
        for (key, rounding) in std::mem::take(&mut self.closed_roundings) {
            let control = self.of(key);
            if control.vat643 == control.expected643 - rounding {
                control.expected643 = control.vat643;
            }
        }
    }

    /// The documents that wait for their registration in ЄРПН at the end of the period.
    fn add_waiting_registration(&mut self) -> Result<()> {
        let end = self.period.last_day();
        for (key, vat) in expired_decreases(self.ctx, self.org, end)? {
            self.of(key).expired_decrease = vat;
        }
        // Decreasing adjustments waiting for their registration.
        for (key, vat) in awaiting_buyer(self.ctx, self.org, end)? {
            let control = self.of(key);
            control.awaiting_buyer = vat;
            control.expected643 += vat;
        }
        // Tax invoices of type 14.
        for (key, vat) in awaiting_registration(self.ctx, self.org, end)? {
            let control = self.of(key);
            control.awaiting_registration = vat;
            // That VAT now waits on the debit of 644 (`liability::reverse_charge_on_644`).
            if !liability::reverse_charge_on_644() {
                control.expected643 += vat;
            }
        }
        Ok(())
    }

    /// The compensating liabilities waiting for the consolidated tax invoice are those of the
    /// compensating events not yet covered by a consolidated tax invoice of type 08 (п. 198.5,
    /// ст. 199 ПКУ; Порядок № 1307 п. 11). Once it is drawn up, nothing waits. They stand on the
    /// credit of 643 only under the scheme where the tax invoice books the liability: there the
    /// event books Dt 949 Ct 643, and the consolidated tax invoice (Dt 643 Ct 641) closes that
    /// credit balance. Under the scheme in force the event books Dt 949 Ct 641 at once
    /// (`liability::direct`).
    fn add_compensating(&mut self) -> Result<()> {
        let end = self.period.last_day();
        let e = VatEventRecord::F;
        let mut waiting: BTreeMap<ContractKey, Amount> = BTreeMap::new();
        for r in self.ctx.turnovers(
            first_event::EVENTS,
            self.org,
            DATA_START,
            end,
            &DimFilter::new().dim(e.direction, &VatDirection::Out).is_in(
                e.event.name(),
                [
                    VatEventKind::NotObjectUse.code(),
                    VatEventKind::PartialUse.code(),
                    VatEventKind::ExemptUse.code(),
                ],
            ),
            &[e.counterparty.name(), e.contract.name()],
            Periodicity::None,
        )? {
            let vat = r.net_amount(e.vat_amount.name())?;
            let key = ContractKey::stored(r.dim(e.counterparty.name()), r.dim(e.contract.name()))?;
            *waiting.entry(key).or_default() += vat;
        }
        for (key, issued) in consolidated_issued(self.ctx, self.org, end)? {
            *waiting.entry(key).or_default() -= issued;
        }

        for (key, vat) in waiting {
            if !vat.is_positive() {
                continue;
            }
            let control = self.of(key);
            control.compensating += vat;
            // The compensating liabilities are on 641 since the event; only the scheme «через
            // податкову накладну» keeps them on the credit of 643 until the consolidated invoice.
            if liability::pending_on_643() {
                control.expected643 -= vat;
            }
        }
        Ok(())
    }

    /// The VAT that a module accounts for on the debit of 643: for goods at a commission agent, the
    /// tax invoice of the transfer charged it, and the agent's report will take it to the revenue
    /// (пп. «е» пп. 14.1.191, п. 187.1 ПКУ, НП(С)БО 15 п. 8).
    fn add_explained(&mut self) -> Result<()> {
        let ctx = self.ctx;
        // Asks every module that explains it (`Many`; with none, nothing is explained).
        for port in ctx
            .app()
            .contributions::<dyn module_sdk_ledger::ports::VatLiabilityExplainer>()
        {
            for e in port
                .item()
                .explained_643(ctx, self.org, self.period.last_day())?
            {
                let control = self.of(ContractKey {
                    counterparty: Some(e.counterparty),
                    contract: Some(e.contract),
                });
                control.explained += e.vat;
                control.expected643 += e.vat;
            }
        }
        Ok(())
    }

    /// The tax invoices and adjustments of the first event dated in the period.
    fn add_issued(&mut self) -> Result<()> {
        let v = VatInvoiceRecord::F;
        for r in self.ctx.turnovers(
            REGISTER,
            self.org,
            self.period.first_day(),
            self.period.last_day(),
            &DimFilter::new()
                .dim(v.direction, &InvoiceDirection::Out)
                .is_in(
                    v.basis.name(),
                    [InvoiceBasis::Shipment.code(), InvoiceBasis::Payment.code()],
                ),
            &[v.counterparty.name(), v.contract.name(), v.kind.name()],
            Periodicity::None,
        )? {
            let key = ContractKey::stored(r.dim(v.counterparty.name()), r.dim(v.contract.name()))?;
            let control = self.of(key);
            control.issued += r.receipt.amount(v.base.name())? + r.receipt.amount(v.vat.name())?;
            control.decreased +=
                r.expense.amount(v.base.name())? + r.expense.amount(v.vat.name())?;
        }
        Ok(())
    }

    /// Finds the decreases of the first event that no decreasing adjustment drawn up through the
    /// end of the period covers. The adjustments are taken against the decreases in their order,
    /// and what is left waits for its adjustment on the debit of 643 (the state before the
    /// adjustment).
    fn add_open_decreases(&mut self, decreases: Decreases) -> Result<()> {
        let end = self.period.last_day();
        let invoiced = invoiced_through(self.ctx, self.org, end)?;
        // The first event of these contracts never fell, so no decrease calls for an adjustment.
        for (key, control) in &mut self.by_contract {
            let Some(sums) = invoiced.get(key).filter(|_| !decreases.contains_key(key)) else {
                continue;
            };
            control.excess_decreased = if control.misplaced_returns.is_some() {
                // The adjustments drawn up by hand answer the misplaced returns.
                sums.decreased
            } else {
                sums.undue(control.first_event)
            };
        }

        let mut invoice_dates: Option<BTreeMap<ContractKey, Vec<NaiveDate>>> = None;
        for (key, mut open) in decreases {
            // A contract without decreasing adjustments covers nothing.
            let covered = match invoiced.get(&key) {
                Some(sums) => sums.decreased,
                None => Amount::ZERO,
            };
            self.of(key).excess_decreased = cover_decreases(&mut open, covered)?;
            if open.is_empty() {
                continue;
            }

            let dates = match &mut invoice_dates {
                Some(dates) => dates,
                None => invoice_dates.insert(first_event_invoice_dates(self.ctx, self.org, end)?),
            };
            for decrease in &mut open {
                // The latest tax invoice of the contract dated through the decrease.
                let latest = dates
                    .get(&key)
                    .and_then(|dates| dates.iter().filter(|d| **d <= decrease.date).max());
                if let Some(latest) = latest {
                    let rules = DeadlineRules::load(self.ctx, *latest)?;
                    decrease.expired = rules.final_registration_day(*latest) < end;
                }
            }
            let control = self.of(key);
            for decrease in &open {
                if decrease.expired {
                    control.expired_decrease += decrease.open_vat;
                } else {
                    control.uncovered_decrease += decrease.open_vat;
                    control.expected643 += decrease.open_vat;
                }
            }
            control.open_decreases = open;
        }
        Ok(())
    }

    /// The balances of 643 at the end of the period by «Вид залишку ПДВ».
    fn add_balances(&mut self) -> Result<()> {
        let balances = self.ctx.account_balance(
            self.org,
            &AccountQuery::new(acc::TAX_LIABILITIES.code()).by_subconto(3),
            MomentBound::end_of_day(self.period.last_day()),
        )?;
        let mut kinds: HashMap<String, Kind643> = HashMap::new();
        for kind in Kind643::ALL {
            if let Some(item) = kind.item().find(self.ctx)? {
                kinds.insert(item.id().to_string(), kind);
            }
        }
        for b in &balances {
            // A side without a kind (or with an id no kind names) counts as «не визначено».
            let kind = match b.sub[2].as_deref().and_then(|id| kinds.get(id)) {
                Some(kind) => *kind,
                None => Kind643::Undefined,
            };
            let key = ContractKey::stored(b.sub[0].as_deref(), b.sub[1].as_deref())?;
            let control = self.of(key);
            control.vat643 += b.net();
            control.vat643_kinds[kind.index()] += b.net();
        }
        Ok(())
    }
}

/// The decrease that a step of the first event makes, open in full until the adjustments are taken
/// against it. An export has no VAT on 643, so its return counts at the rate of the tax invoice. A
/// return with VAT keeps the amount booked, because its VAT is on 643 by that amount.
fn open_decrease(step: &Step, at_rate: Option<AtInvoiceRate>) -> OpenDecrease {
    let vat = step.delta_vat();
    let gross = match &at_rate {
        Some(at_rate) if vat.is_zero() => at_rate.gross,
        _ => -step.delta(),
    };
    OpenDecrease {
        date: step.group.moment.date,
        what: decrease_what(step),
        gross,
        vat,
        at_invoice_rate: at_rate.map(|a| (a.gross, a.rounding)),
        open: gross,
        open_vat: vat,
        expired: false,
    }
}

/// The words of a decrease of the first event for a message: the event of the step that lowered
/// the cover the most.
fn decrease_what(step: &Step) -> &'static str {
    let Some(e) = step
        .group
        .events
        .iter()
        .filter(|e| e.gross.is_negative())
        .max_by_key(|e| e.gross.abs())
    else {
        return "зменшення першої події";
    };
    match e.kind {
        EventKind::Return => "повернення товарів",
        EventKind::Payment => "повернення оплати",
        EventKind::Shipment => match e.adjustment_reason {
            Some("PRICE") => "зменшення ціни",
            Some("QTY") => "зменшення обсягу послуг",
            _ => "зменшення відвантаження",
        },
        EventKind::Offset
        | EventKind::Netting
        | EventKind::NettingAdvance
        | EventKind::Transfer
        | EventKind::Held
        | EventKind::Credit => "зменшення першої події",
    }
}

/// The VAT of the first event of a contract (`required`) and of its shipments (`shipped`): their
/// difference is the VAT of the advances not closed.
#[derive(Default)]
struct AdvanceVat {
    required: Amount,
    shipped: Amount,
    /// Of that difference, the VAT of the decreases of the price not settled yet: they lowered the
    /// shipments, and the first event waits for the settlement ([`DecreaseDate::UntilSettled`]).
    held: Amount,
    /// The amounts with VAT of `required − shipped` (the advances open and the decreases held), and
    /// the steps that changed the first event.
    open: Amount,
    changes: u32,
}

impl AdvanceVat {
    /// What the VAT of the tax documents differs from the VAT of the shipments by, when no advance
    /// is open and the difference is only rounding: at most a kopeck for each tax document.
    fn closed_rounding(&self) -> Option<Amount> {
        let rounding = self.required - self.shipped;
        let limit = Amount::from_scaled(i64::from(self.changes));
        (self.open.is_zero() && !rounding.is_zero() && rounding.abs() <= limit).then_some(rounding)
    }

    fn add(&mut self, step: &Step) {
        self.open += step.delta() + step.shift;
        self.changes += u32::from(!step.delta().is_zero());
        self.required += if step.delta().is_negative() {
            -step.delta_vat()
        } else {
            step.delta_vat()
        };
        // A step that releases held decreases repeats the events of the step they came from, so
        // they are counted there.
        if !step.released {
            self.shipped += step
                .group
                .events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::Shipment | EventKind::Return))
                .map(|e| e.vat)
                .sum::<Amount>();
            self.open -= step
                .group
                .events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::Shipment | EventKind::Return))
                .map(|e| e.gross)
                .sum::<Amount>();
        }
        let held = step
            .group
            .events
            .iter()
            .filter(|e| {
                e.kind == EventKind::Return && e.decrease_date == DecreaseDate::UntilSettled
            })
            .map(|e| e.vat.abs())
            .sum::<Amount>();
        self.held += if step.released { -held } else { held };
        self.add_transfer(step);
    }

    /// A balance moved by a replacement of a party carries its VAT, so 643 of the contract holds
    /// the VAT of its advance. An advance taken over brings the VAT of the cover it brought
    /// (`shift`) onto 643 of this contract, and an advance given away takes its VAT off as a
    /// shipment would. A debt taken over brings its cover and its shipment alike, while a debt
    /// given away changes neither, so it adds nothing.
    fn add_transfer(&mut self, step: &Step) {
        let mut moved = Amount::ZERO;
        let mut moved_vat = Amount::ZERO;
        for e in &step.group.events {
            if e.kind == EventKind::Transfer {
                moved += e.gross;
                moved_vat += e.vat;
            }
        }
        if moved.is_positive() {
            self.shipped += moved_vat - liability::share(moved_vat, step.shift, moved);
        } else if moved.is_negative() {
            self.required += liability::share(-moved_vat, step.shift, -moved);
        }
    }
}

/// Adds a step of the period: its payments and shipments, and the tax documents it requires;
/// `decrease` is the amount of the decreasing adjustment.
fn add_turnover(control: &mut ContractControl, step: &Step, decrease: Amount) {
    for e in &step.group.events {
        match e.kind {
            // The money a payment agent credited is money received.
            EventKind::Payment | EventKind::Credit => control.payments += e.gross,
            // The money of returned goods credited as an advance moves no money, and neither does a
            // netting or the money a payment agent holds.
            EventKind::Offset
            | EventKind::Netting
            | EventKind::NettingAdvance
            | EventKind::Transfer
            | EventKind::Held => {}
            EventKind::Shipment | EventKind::Return => control.shipments += e.gross,
        }
    }
    let delta = step.delta();
    if delta.is_positive() {
        control.required += delta;
    } else {
        control.required_decrease += decrease;
    }
}

/// Takes the decreasing adjustments (`covered`, gross) against the decreases in their order and
/// keeps those left open. Returns the excess of the adjustments over all the decreases.
fn cover_decreases(decreases: &mut Vec<OpenDecrease>, covered: Amount) -> Result<Amount> {
    let mut left = covered;
    let mut called_for = Amount::ZERO;
    let mut allowed = Amount::ZERO;
    for d in decreases.iter_mut() {
        let (adjustment, rounding) = d.adjustment();
        called_for += adjustment;
        allowed += rounding;
        let taken = left.min_of(d.gross).max_of(Amount::ZERO);
        left -= taken;
        d.open = d.gross - taken;
        if d.vat.is_zero() && d.open <= rounding {
            d.open = Amount::ZERO;
        }
        d.open_vat = if d.open == d.gross {
            d.vat
        } else if d.open.is_zero() {
            Amount::ZERO
        } else {
            Amount::allocate(d.vat, &[d.open.decimal(), taken.decimal()])?[0]
        };
    }
    decreases.retain(|d| d.open.is_positive());
    let excess = covered - called_for;
    Ok(if excess > allowed {
        excess
    } else {
        Amount::ZERO
    })
}
