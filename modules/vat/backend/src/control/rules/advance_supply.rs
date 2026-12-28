//! `vat.advance_supply_recorded` — a «Ручна операція» that takes the VAT of a buyer's advance off
//! 643 (Дт 681 Кт 643 under one contract) records the supply of the advance in the first event of
//! the contract.
//!
//! The operation writes the event itself when its rows are a supply (Дт 681 Кт 69 or 70 for the
//! income and Дт 681 Кт 643 for its VAT). An operation posted by a release that did not write it,
//! or one whose VAT does not agree with the income, leaves the advance open in the first event: a
//! later unpaid supply under the contract is then taken as paid by this advance, its liabilities
//! are booked on 641, and no tax invoice is proposed for them (п. 187.1 «б», 201.1 ПКУ). The rule
//! names the operation and the supplies left without a tax invoice.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::vat::liability::share;
use module_sdk_ledger::{
    Area, Basis, CheckCtx, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RuleMeta,
};

use super::coverage::PKU;
use super::state::bounds_of;
use crate::control::queries::ratios::key_label;
use crate::domain::dates::DATA_START;
use crate::invoices::queries::first_event::{
    self, ContractKey, Direction, EVENTS, Event, EventKind, Step,
};
use crate::model::rates::{money, ua_date};
use crate::registers::vat_invoices::{InvoiceDirection, REGISTER, VatInvoiceRecord};

pub const ADVANCE_SUPPLY_RECORDED: &str = "vat.advance_supply_recorded";

/// How many supplies a finding names.
const NAMED: usize = 3;

/// An operation that took the VAT of an advance off 643 and told no supply.
struct Unrecorded {
    operation: Id,
    moment: Moment,
    key: ContractKey,
    /// The VAT of the advance it took off.
    vat: Amount,
}

/// A supply that the first event takes as paid by an advance already supplied.
#[derive(serde::Serialize)]
struct Missed {
    document: Id,
    date: Date,
    /// The amount without a tax invoice, with its VAT.
    gross: Amount,
    vat: Amount,
}

/// `vat.advance_supply_recorded`.
pub struct AdvanceSupplyRecorded;

impl Invariant for AdvanceSupplyRecorded {
    fn code(&self) -> &str {
        ADVANCE_SUPPLY_RECORDED
    }

    fn label(&self) -> &str {
        "Аванс, закритий ручною операцією разом з ПДВ, закрито і в першій події"
    }

    fn norm(&self) -> &str {
        "ПКУ п. 187.1 (перша подія — оплата або відвантаження), п. 201.1 (ПН на дату виникнення ПЗ)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(PKU, "п. 187.1", 2026, 11, 1))
            .also(Basis::verified(PKU, "п. 201.1", 2026, 11, 1))
            .area("vat")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(module_sdk_ledger::Cost::PerOrgPeriod)
            .registers(&[EVENTS, REGISTER])
            .accounts(&[acc::TAX_LIABILITIES.code()])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let (from, to) = bounds_of(area);
        for operation in unrecorded(ctx, org, to)? {
            let missed = missed_supplies(ctx, org, &operation, to)?;
            // A month without the operation and without such a supply has nothing to correct.
            if operation.moment.date >= from || missed.iter().any(|m| m.date >= from) {
                out.push(finding(ctx, org, &operation, &missed)?);
            }
        }
        Ok(())
    }
}

/// The operations through `to` that took the VAT of an advance off 643 and told no supply.
fn unrecorded(ctx: &CheckCtx<'_>, org: &Id, to: Date) -> Result<Vec<Unrecorded>> {
    let mut found: BTreeMap<(Id, ContractKey), Unrecorded> = BTreeMap::new();
    for e in ctx.read.gl_entries(&EntryQuery {
        org: Some(*org),
        to: Some(to),
        dr: Some(acc::ADVANCES_RECEIVED.code().into()),
        cr: Some(acc::TAX_LIABILITIES.code().into()),
        ..Default::default()
    })? {
        let g = &e.entry;
        let key = ContractKey::stored(g.dr_sub[0].as_deref(), g.dr_sub[1].as_deref())?;
        if key != ContractKey::stored(g.cr_sub[0].as_deref(), g.cr_sub[1].as_deref())? {
            continue;
        }
        found
            .entry((e.recorder_id, key))
            .or_insert_with(|| Unrecorded {
                operation: e.recorder_id,
                moment: e.moment,
                key,
                vat: Amount::ZERO,
            })
            .vat += g.amount;
    }

    let mut out = Vec::new();
    for operation in found.into_values() {
        if operation.vat.is_positive() && !tells_supply(ctx, &operation)? {
            out.push(operation);
        }
    }
    out.sort_by_key(|o| o.moment);
    Ok(out)
}

/// Whether the operation has an event of a supply under the contract.
fn tells_supply(ctx: &CheckCtx<'_>, o: &Unrecorded) -> Result<bool> {
    let e = VatEventRecord::F;
    for m in ctx.read.recorder_movements(&o.operation)? {
        if m.register == EVENTS
            && m.row.dim(e.direction.name()) == Some(VatDirection::Out.code())
            && m.row.dim(e.event.name()) == Some(VatEventKind::Shipment.code())
            && m.row.ref_id(e.contract)? == o.key.contract
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The supplies through `to` that need a tax invoice once the advance is closed by the operation,
/// less the tax invoices issued under the contract beyond its first event (drawn up by hand).
fn missed_supplies(ctx: &CheckCtx<'_>, org: &Id, o: &Unrecorded, to: Date) -> Result<Vec<Missed>> {
    let bound = MomentBound::end_of_day(to);
    let mut loaded = first_event::load(&ctx.read, org, Direction::Out, bound, Some(o.key))?;
    let Some(events) = loaded.remove(&o.key) else {
        return Ok(Vec::new());
    };
    let Some(supply) = supply_of(o, &events) else {
        return Ok(Vec::new());
    };
    let mut with_supply = events.clone();
    with_supply.push(supply);
    with_supply.sort_by_key(|e| e.moment);

    let told = first_event::walk(events);
    let required: Amount = told
        .iter()
        .map(Step::delta)
        .filter(|d| d.is_positive())
        .sum();
    let mut spare = (issued(ctx, org, o.key, to)? - required).max_of(Amount::ZERO);
    let mut out = Vec::new();
    for step in first_event::walk(with_supply) {
        let rise = step.delta();
        let before = told
            .iter()
            .filter(|s| {
                s.group.recorder == step.group.recorder && s.group.moment == step.group.moment
            })
            .map(Step::delta)
            .sum::<Amount>();
        let gross = (rise - before).max_of(Amount::ZERO);
        if step.group.recorder == o.operation || !gross.is_positive() {
            continue;
        }
        let by_hand = spare.min_of(gross);
        spare -= by_hand;
        let gross = gross - by_hand;
        if gross.is_positive() {
            out.push(Missed {
                document: step.group.recorder,
                date: step.group.moment.date,
                gross,
                vat: share(step.delta_vat(), gross, rise),
            });
        }
    }
    Ok(out)
}

/// The event the operation did not tell: the supply of the part of the advance whose VAT it took
/// off, at the rate of the payments of the contract. `None` when they are without VAT.
fn supply_of(o: &Unrecorded, events: &[Event]) -> Option<Event> {
    let payment = events
        .iter()
        .find(|e| e.kind == EventKind::Payment && e.percent.is_some())?;
    let percent = payment.percent?;
    let base = Exact::from(o.vat).checked_div(Exact::from(percent))?;
    let gross = (base + Exact::from(o.vat)).round(Rounding::Kopeck);
    Some(Event {
        recorder: o.operation,
        moment: o.moment,
        kind: EventKind::Shipment,
        gross,
        vat: o.vat,
        ..payment.clone()
    })
}

/// The gross of the tax invoices issued under the contract through `to`.
fn issued(ctx: &CheckCtx<'_>, org: &Id, key: ContractKey, to: Date) -> Result<Amount> {
    let v = VatInvoiceRecord::F;
    let rows = ctx.read.turnovers(
        REGISTER,
        org,
        DATA_START,
        to,
        &key.rows().dim(v.direction, &InvoiceDirection::Out),
        &[],
        Periodicity::None,
    )?;
    let mut sum = Amount::ZERO;
    for r in rows {
        sum += r.receipt.amount(v.base.name())? + r.receipt.amount(v.vat.name())?;
    }
    Ok(sum)
}

/// The contract of a finding.
#[derive(serde::Serialize)]
struct Party {
    counterparty: Option<Id>,
    contract: Option<Id>,
}

/// The key of a finding: the operation and the contract whose advance it closed.
#[derive(serde::Serialize)]
struct OperationKey {
    document: Id,
    counterparty: Option<Id>,
    contract: Option<Id>,
}

/// The details of a finding.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OperationDetails<'a> {
    key: Party,
    advance_vat: Amount,
    missed_vat: Amount,
    supplies: &'a [Missed],
}

fn finding(ctx: &CheckCtx<'_>, org: &Id, o: &Unrecorded, missed: &[Missed]) -> Result<Finding> {
    let name = key_label(&ctx.read, o.key)?;
    let operation = ctx.read.repr(&o.operation.to_string())?;
    let consequence = if missed.is_empty() {
        "наступне неоплачене постачання за цим договором програма вважатиме оплаченим і податкової накладної на нього не запропонує".to_string()
    } else {
        let mut named = Vec::new();
        for m in missed.iter().take(NAMED) {
            named.push(format!(
                "{} — {} (ПДВ {})",
                ctx.read.repr(&m.document.to_string())?,
                money(m.gross),
                money(m.vat)
            ));
        }
        if missed.len() > NAMED {
            named.push(format!("ще {}", missed.len() - NAMED));
        }
        format!(
            "без податкової накладної лишилися постачання: {}",
            named.join("; ")
        )
    };

    let vat: Amount = missed.iter().map(|m| m.vat).sum();
    Ok(Finding::new(format!(
        "ПДВ, {name}: {operation} від {} списала з 643 ПДВ авансу {}, але в першій події договору аванс лишився незакритим — {consequence}",
        ua_date(o.moment.date),
        money(o.vat),
    ))
    .org(*org)
    .document(o.operation)
    .at(o.moment.date)
    .key(serde_json::to_value(OperationKey {
        document: o.operation,
        counterparty: o.key.counterparty,
        contract: o.key.contract,
    })?)
    .magnitude(o.vat.abs().decimal())
    .details(serde_json::to_value(OperationDetails {
        key: Party {
            counterparty: o.key.counterparty,
            contract: o.key.contract,
        },
        advance_vat: o.vat,
        missed_vat: vat,
        supplies: missed,
    })?)
    .cause("Операцію проведено попередньою версією програми, або ПДВ у рядку Дт 681 Кт 643 не відповідає доходу в рядках Дт 681 Кт 69 (70) тієї самої операції")
    .fix("Введіть дохід і його ПДВ за договором однією ручною операцією і перепроведіть її, потім натисніть «Сформувати ПН» за місяць пропущеного постачання. Якщо місяць операції закрито, спершу відкрийте його або складіть податкову накладну вручну")
    .link(Link::Document { id: o.operation }))
}
