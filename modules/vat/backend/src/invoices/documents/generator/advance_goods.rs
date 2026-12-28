//! The goods of an invoice for payment that a partial prepayment pays for.
//!
//! A payment of a part of an invoice for payment is a first event, and its tax invoice names the
//! goods it pays for, with their quantity and price (п. 187.1 «а», пп. «е», «є» п. 201.1 ПКУ;
//! п. 16 пп. 4, 5 Порядку № 1307). By default the payment is spread over all the rows of the
//! invoice in proportion to them. The accountant may name the rows instead, with the amounts or
//! without them (then in proportion within the rows named): [`PickedRow`], [`pick`].
//!
//! The later documents continue from the rows already named: the next payment for the same invoice
//! and the tax invoice on the rest of the shipment take what the tax invoices on the advances left
//! of every row ([`open_rows`]). Of an invoice of 6 000,00, 3 600,00 and 2 400,00 with 4 800,00 paid
//! for the second row in full and a half of the third, the rest of the shipment is the first row
//! and the other half of the third, not 60 % of each.
//!
//! An advance may pay for several shipments. The tax invoice on a later one then names what was
//! shipped so far and no tax invoice names yet ([`rest_of_shipments`]).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::AnyDocRef;
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::payment::paid_goods;
use schemars::JsonSchema;
use serde::Serialize;

use super::lookup::first_event_invoices;
use super::templates::{
    Template, TemplateSource, invoice_templates, supply_templates, templates_for,
};
use crate::invoices::documents::common::adjustments_of;
use crate::invoices::documents::contract_currency;
use crate::invoices::documents::rows::InvoicePrice;
use crate::invoices::queries::first_event::{self, ContractKey, Direction, EventKind, Step};
use crate::model::rates::money;

/// The parameter of `vat.taxInvoice.generate` with the rows picked.
pub const ADVANCE_ROWS: &str = "advanceRows";

/// A row of the invoice for payment that the accountant names for a payment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickedRow {
    /// The position in the request (the path of an error).
    pub index: usize,
    /// The payment.
    pub source: Id,
    /// The number of the row in the invoice for payment, from one ([`AdvanceGoodsRow::line`]).
    pub line: i64,
    /// The part of the payment for the row, with VAT; `None`: in proportion to the rows named.
    pub amount: Option<Amount>,
}

impl PickedRow {
    fn error(&self, field: &str, text: String) -> Error {
        Error::field(format!("{ADVANCE_ROWS}[{}].{field}", self.index), text)
    }
}

/// A payment of the month for a part of an invoice for payment that has no tax invoice yet.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatAdvanceGoods")]
pub struct AdvanceGoods {
    /// The payment.
    pub source: Id,
    pub number: String,
    pub date: Date,
    pub counterparty: Option<Id>,
    /// The display name of the buyer.
    #[serde(rename = "counterparty$")]
    pub counterparty_name: Option<String>,
    pub contract: Option<Id>,
    /// The part of the payment that is a first event, with VAT.
    pub amount: Amount,
    pub rows: Vec<AdvanceGoodsRow>,
}

/// A row of the invoice for payment.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatAdvanceGoodsRow")]
pub struct AdvanceGoodsRow {
    /// The number of the row, from one.
    pub line: i64,
    pub item: Option<Id>,
    pub description: String,
    pub vat_rate: String,
    /// The amount of the row with VAT.
    pub total: Amount,
    /// The part of it that no tax invoice on an advance names yet.
    pub open: Amount,
    /// The part of the payment for the row by default, in proportion to the rows.
    pub part: Amount,
}

/// The amount with VAT of a row.
fn total_of_row(t: &Template) -> Amount {
    Amount::new(t.weight.decimal())
}

/// A count as an amount in kopecks.
fn kopecks(count: usize) -> Result<i64> {
    i64::try_from(count).map_err(|e| Error::internal(e.to_string()))
}

/// The part of every row that the tax invoices on the advances `issued` left open. `None` when they
/// say nothing about the rows: no goods named, goods or a rate that the rows do not have, more than
/// the rows hold, or every row covered in proportion (the ordinary share of the document then
/// applies).
///
/// A row of an invoice covers the rows of its goods and rate at its price, or all the rows of the
/// goods when none has that price; several such rows — in proportion to what is open of them.
fn open_rows(templates: &[Template], issued: &[Document]) -> Result<Option<Vec<Amount>>> {
    let Some(named) = named_rows(templates, issued)? else {
        return Ok(None);
    };
    let covered: Amount = named.iter().map(|(_, amount)| *amount).sum();
    if !covered.is_positive() {
        return Ok(None);
    }
    let mut open: Vec<Amount> = templates.iter().map(total_of_row).collect();
    for (rows, amount) in named {
        let room: Amount = rows.iter().map(|i| open[*i]).sum();
        if amount > room {
            return Ok(None);
        }
        let shares = allocate(amount, rows.iter().map(|i| Exact::new(open[*i].decimal())))?;
        for (i, share) in rows.iter().zip(shares) {
            open[*i] -= share;
        }
    }
    let even = allocate(covered, templates.iter().map(|t| t.weight))?;
    // Every invoice rounds its shares to the kopeck.
    let tolerance = Amount::from_scaled(kopecks(issued.len())?);
    let proportional = templates
        .iter()
        .zip(&open)
        .zip(even)
        .all(|((t, open), even)| (total_of_row(t) - *open - even).abs() <= tolerance);
    Ok((!proportional).then_some(open))
}

/// Rows of a document (their numbers) and what the invoices took of them together.
type NamedRows = Vec<(Vec<usize>, Amount)>;

/// What the invoices `issued` took of the rows they name; the rows found by the price first: the
/// others share what is open after them. `None` when an invoice names no goods or goods or a rate
/// that `templates` do not have.
fn named_rows(templates: &[Template], issued: &[Document]) -> Result<Option<NamedRows>> {
    let mut named: BTreeMap<Vec<usize>, Amount> = BTreeMap::new();
    for t in issued
        .iter()
        .map(invoice_templates)
        .collect::<Result<Vec<_>>>()?
        .iter()
        .flatten()
    {
        let rows = rows_of_goods(templates, t);
        if t.item.is_none() || rows.is_empty() {
            return Ok(None);
        }
        *named.entry(rows).or_default() += total_of_row(t);
    }
    let mut named: NamedRows = named.into_iter().collect();
    named.sort_by_key(|(rows, _)| rows.len());
    Ok(Some(named))
}

/// The rows of `templates` that the row `t` of a tax invoice covers: of its goods and rate, those
/// at its price if there are any.
fn rows_of_goods(templates: &[Template], t: &Template) -> Vec<usize> {
    let price = |t: &Template| t.net_price.map(|p| InvoicePrice::of(p.decimal()));
    let mut rows: Vec<usize> = Vec::new();
    for (i, row) in templates.iter().enumerate() {
        if row.item == t.item && row.rate == t.rate {
            rows.push(i);
        }
    }
    let at_price: Vec<usize> = rows
        .iter()
        .copied()
        .filter(|i| price(t).is_some() && price(&templates[*i]) == price(t))
        .collect();
    if at_price.is_empty() { rows } else { at_price }
}

/// The rows with the part `amounts` of each; a row without a part is left out, except one supplied
/// free of charge, whose tax invoice states the whole quantity.
fn parts(templates: Vec<Template>, amounts: &[Amount]) -> Vec<Template> {
    templates
        .into_iter()
        .zip(amounts)
        .filter(|(t, amount)| amount.is_positive() || t.free)
        .map(|(t, amount)| {
            if t.free {
                return t;
            }
            Template {
                part: Some(Exact::new(amount.decimal() / t.weight.decimal())),
                weight: Exact::new(amount.decimal()),
                ..t
            }
        })
        .collect()
}

/// The tax invoices on the payments `steps`; `None` when one of them has an adjustment, so its rows
/// are no longer the goods it covers.
fn invoices_of<'s>(
    ctx: &dyn BoundedReads,
    org: &Id,
    key: ContractKey,
    steps: impl Iterator<Item = &'s Step>,
) -> Result<Option<Vec<Document>>> {
    let mut out = Vec::new();
    for s in steps {
        for d in first_event_invoices(ctx, org, &AnyDocRef(s.group.recorder), key)? {
            if !adjustments_of(ctx, &d.id, None)?.is_empty() {
                return Ok(None);
            }
            out.push(d);
        }
    }
    Ok(Some(out))
}

/// The prices of the contract are in hryvnias: only then the amounts of the rows and of the tax
/// invoices compare.
fn in_hryvnias(ctx: &dyn BoundedReads, key: ContractKey) -> Result<bool> {
    Ok(contract_currency(ctx, key.contract)? == module_sdk_ledger::fx::UAH)
}

/// The rows of the shipment `step` that its advances left, when the tax invoices on the advances
/// name other parts of the rows than their common share. `None`: the common share applies.
pub(super) fn rest_of_shipment(
    ctx: &dyn BoundedReads,
    org: &Id,
    key: ContractKey,
    step: &Step,
    steps: &[Step],
    templates: &[Template],
) -> Result<Option<Vec<Template>>> {
    let shipped: Amount = templates.iter().map(total_of_row).sum();
    let mut left = shipped - step.delta();
    if !left.is_positive() || !step.delta().is_positive() || !in_hryvnias(ctx, key)? {
        return Ok(None);
    }
    // The open advance is the last payments before the shipment.
    let mut advances = Vec::new();
    for s in steps.iter().rev().filter(|s| {
        s.group.moment < step.group.moment
            && s.basis() == EventKind::Payment
            && s.delta().is_positive()
    }) {
        left -= s.delta();
        advances.push(s);
        if !left.is_positive() {
            break;
        }
    }
    // An advance that also pays for another shipment: the rows of all the shipments tell what is left.
    if !left.is_zero() {
        return rest_of_shipments(ctx, (org, key), step, steps, templates);
    }
    let Some(issued) = invoices_of(ctx, org, key, advances.into_iter())? else {
        return Ok(None);
    };
    Ok(match open_rows(templates, &issued)? {
        Some(open) if open.iter().copied().sum::<Amount>() == step.delta() => {
            Some(parts(templates.to_vec(), &open))
        }
        Some(_) | None => None,
    })
}

/// The rows are all of one rate. The books take an advance of several rates in lots of each rate
/// (`module_sdk_ledger::vat::advance_lots`), so its shipment has those lots, not the rows left.
fn one_rate(templates: &[Template]) -> bool {
    templates
        .windows(2)
        .all(|pair| pair[0].rate == pair[1].rate)
}

/// The invoice for payment that the events of a step belong to.
fn invoice_of(step: &Step) -> Option<Id> {
    step.group.events.iter().find_map(|e| e.invoice)
}

/// The rows of the shipment `step` that no earlier tax invoice names, when an advance pays for
/// several shipments: what was shipped so far less what the tax invoices so far name. `None` when
/// these documents do not agree on the rows. That is so when a tax invoice names goods not shipped
/// yet, when an earlier shipment has goods without a tax invoice, or when the rows left are not the
/// amount of the first event. `None` also for goods of several rates ([`one_rate`]).
fn rest_of_shipments(
    ctx: &dyn BoundedReads,
    (org, key): (&Id, ContractKey),
    step: &Step,
    steps: &[Step],
    templates: &[Template],
) -> Result<Option<Vec<Template>>> {
    let invoice = invoice_of(step);
    let mut earlier = Vec::new();
    for s in steps {
        if s.group.moment < step.group.moment && invoice_of(s) == invoice {
            earlier.push(s);
        }
    }
    let mut shipped: Vec<Template> = Vec::new();
    for s in earlier.iter().filter(|s| s.group.has(EventKind::Shipment)) {
        let document = ctx.document(&s.group.recorder)?;
        let Some(lines) = supply_templates(ctx, ctx.app(), &document)? else {
            return Ok(None);
        };
        shipped.extend(lines);
    }
    let before = shipped.len();
    shipped.extend_from_slice(templates);
    if !one_rate(&shipped) {
        return Ok(None);
    }

    let raised = earlier.into_iter().filter(|s| s.delta().is_positive());
    let Some(issued) = invoices_of(ctx, org, key, raised)? else {
        return Ok(None);
    };
    let Some(named) = named_rows(&shipped, &issued)? else {
        return Ok(None);
    };
    // Every invoice rounds its shares to the kopeck.
    let tolerance = Amount::from_scaled(kopecks(issued.len())?);
    let Some(open) = unnamed(&shipped, named, tolerance) else {
        return Ok(None);
    };
    let (of_earlier, of_step) = open.split_at(before);
    if of_earlier.iter().any(|a| !a.is_zero()) {
        return Ok(None);
    }
    Ok(settle_kopecks(of_step.to_vec(), step.delta(), tolerance)
        .map(|open| parts(templates.to_vec(), &open)))
}

/// What the invoices `named` left of the rows shipped, the earlier rows of the same goods taken
/// first; a rest within the `tolerance` is none. `None` when they name more than was shipped.
fn unnamed(shipped: &[Template], named: NamedRows, tolerance: Amount) -> Option<Vec<Amount>> {
    let mut open: Vec<Amount> = shipped.iter().map(total_of_row).collect();
    for (rows, mut amount) in named {
        for i in rows {
            let taken = amount.min_of(open[i]);
            open[i] -= taken;
            amount -= taken;
        }
        if amount > tolerance {
            return None;
        }
    }
    for rest in open.iter_mut().filter(|a| **a <= tolerance) {
        *rest = Amount::ZERO;
    }
    Some(open)
}

/// The parts `open` with the kopecks they differ from `total` by in the largest of them; `None`
/// when they differ by more than the `tolerance`.
fn settle_kopecks(mut open: Vec<Amount>, total: Amount, tolerance: Amount) -> Option<Vec<Amount>> {
    let sum: Amount = open.iter().copied().sum();
    let differs = total - sum;
    if differs.abs() > tolerance {
        return None;
    }
    *open.iter_mut().max()? += differs;
    Some(open)
}

/// The part of every row of the invoice for payment `base` that the earlier payments and shipments
/// for it left; `None`: their tax invoices cover the rows in proportion, or there are none.
fn open_of_invoice(
    ctx: &dyn BoundedReads,
    (org, key): (&Id, ContractKey),
    (step, steps): (&Step, &[Step]),
    base: &Document,
    templates: &[Template],
) -> Result<Option<Vec<Amount>>> {
    let mut earlier = Vec::new();
    for s in steps.iter().filter(|s| {
        s.group.moment < step.group.moment
            && s.group.moment.date >= base.date
            && s.delta().is_positive()
    }) {
        // A shipment under the invoice names its goods too: they are not paid in advance any more.
        if s.basis() == EventKind::Shipment {
            if one_rate(templates) && invoice_of(s) == Some(base.id) {
                earlier.push(s);
            }
            continue;
        }
        let Some(payment) = ctx.document_opt(&s.group.recorder)? else {
            continue;
        };
        if invoice_paid(ctx, &payment)?.is_some_and(|b| b.id == base.id) {
            earlier.push(s);
        }
    }
    match invoices_of(ctx, org, key, earlier.into_iter())? {
        Some(issued) => open_rows(templates, &issued),
        None => Ok(None),
    }
}

/// The document whose goods a payment of a buyer pays for.
fn invoice_paid(ctx: &dyn BoundedReads, payment: &Document) -> Result<Option<Document>> {
    let Some(payer) = deal_party_id(ctx.app(), payment)? else {
        return Ok(None);
    };
    paid_goods(ctx, payment, Side::Customer, &payer)
}

/// The rows of the invoice for payment that the payment `step` pays for: those the accountant
/// named (`picks`), else those the earlier payments left. `None`: all the rows in proportion.
pub(super) fn rows_paid(
    ctx: &dyn BoundedReads,
    (org, key): (&Id, ContractKey),
    (step, steps): (&Step, &[Step]),
    payment: &Document,
    templates: &[Template],
    picks: &[&PickedRow],
) -> Result<Option<Vec<Template>>> {
    let total: Amount = templates.iter().map(total_of_row).sum();
    if picks.is_empty() && step.delta() >= total {
        return Ok(None);
    }
    let base = invoice_paid(ctx, payment)?;
    let open = match &base {
        Some(base) if in_hryvnias(ctx, key)? => {
            open_of_invoice(ctx, (org, key), (step, steps), base, templates)?
        }
        Some(_) | None => None,
    };
    if picks.is_empty() {
        return Ok(match open {
            Some(open) if open.iter().copied().sum::<Amount>() >= step.delta() => {
                Some(parts(templates.to_vec(), &open))
            }
            Some(_) | None => None,
        });
    }
    if let Some(first) = picks.first()
        && (base.is_none() || !in_hryvnias(ctx, key)?)
    {
        return Err(first.error(
            "source",
            "Позиції вибирають для оплати за рахунком на оплату в гривнях: ця оплата не називає такого рахунка".to_string(),
        ));
    }
    let open = open.unwrap_or_else(|| templates.iter().map(total_of_row).collect());
    let amounts = pick(templates, &open, step, picks)?;
    Ok(Some(parts(templates.to_vec(), &amounts)))
}

/// The part of the payment for every row by the rows the accountant named: their sum is the
/// payment, in total and by rate, because the payment has booked its VAT by the rates.
fn pick(
    templates: &[Template],
    open: &[Amount],
    step: &Step,
    picks: &[&PickedRow],
) -> Result<Vec<Amount>> {
    let mut amounts = vec![Amount::ZERO; templates.len()];
    let mut named: BTreeSet<usize> = BTreeSet::new();
    let given = picks.iter().filter(|p| p.amount.is_some()).count();

    for p in picks {
        let place = (1i64..).zip(templates).position(|(n, _)| n == p.line);
        let Some(row) = place else {
            return Err(p.error(
                "line",
                format!("У рахунку на оплату немає позиції {}", p.line),
            ));
        };
        if !named.insert(row) {
            return Err(p.error("line", format!("Позицію {} вибрано двічі", p.line)));
        }
        if given != 0 && p.amount.is_none() {
            return Err(p.error(
                "amount",
                "Вкажіть суму в кожній вибраній позиції або не вказуйте в жодній".to_string(),
            ));
        }
        if let Some(amount) = p.amount {
            if !amount.is_positive() || amount > open[row] {
                return Err(p.error(
                    "amount",
                    format!(
                        "Сума позиції {} — більша за нуль і не більша за неоплачену частину {}",
                        p.line,
                        money(open[row])
                    ),
                ));
            }
            amounts[row] = amount;
        }
    }

    for (rate, paid, _) in step.delta_by_rate() {
        let rows: Vec<usize> = named
            .iter()
            .copied()
            .filter(|i| templates[*i].rate == rate)
            .collect();
        if given == 0 {
            spread(&mut amounts, open, &rows, paid)?;
        }
        let sum: Amount = rows.iter().map(|i| amounts[*i]).sum();
        if sum != paid {
            return Err(sum_error(picks, rate, sum, paid));
        }
    }
    let sum: Amount = amounts.iter().copied().sum();
    if sum != step.delta() {
        return Err(sum_error(picks, "", sum, step.delta()));
    }
    Ok(amounts)
}

/// Divides `total` in proportion to `weights`, to the kopeck.
fn allocate(total: Amount, weights: impl Iterator<Item = Exact>) -> Result<Vec<Amount>> {
    let weights: Vec<_> = weights.map(|w| w.decimal()).collect();
    Amount::allocate(total, &weights).map_err(|e| Error::internal(e.to_string()))
}

/// Spreads `paid` over the open parts of `rows` in proportion to them.
fn spread(amounts: &mut [Amount], open: &[Amount], rows: &[usize], paid: Amount) -> Result<()> {
    let room: Amount = rows.iter().map(|i| open[*i]).sum();
    // Less room than the money: the sum then differs from the payment, which the caller reports.
    let paid = paid.min_of(room);
    if !paid.is_positive() {
        return Ok(());
    }
    let shares = allocate(paid, rows.iter().map(|i| Exact::new(open[*i].decimal())))?;
    for (i, share) in rows.iter().zip(shares) {
        amounts[*i] = share;
    }
    Ok(())
}

/// The sum of the rows differs from the payment (of one rate, or in total).
fn sum_error(picks: &[&PickedRow], rate: &str, sum: Amount, paid: Amount) -> Error {
    let of_rate = match VatRate::parse(rate) {
        Some(r) => format!(" за ставкою «{}»", r.label()),
        None => String::new(),
    };
    Error::field(
        match picks.first() {
            Some(p) => format!("{ADVANCE_ROWS}[{}].amount", p.index),
            None => ADVANCE_ROWS.to_string(),
        },
        format!(
            "Вибрані позиції{of_rate} — {}, а оплата{of_rate} — {}: суми мають збігатися. Оплату розподілено за ставками ПДВ товарів рахунка, тож вибирайте позиції на суму кожної ставки або змініть ставку в документі оплати",
            money(sum),
            money(paid)
        ),
    )
}

/// The payments of the month for a part of an invoice for payment that have no tax invoice yet,
/// with the rows of the invoice (`vat.advanceGoods.list`).
pub fn pending(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<AdvanceGoods>> {
    let events = first_event::load(
        ctx,
        org,
        Direction::Out,
        MomentBound::end_of_day(period.last_day()),
        None,
    )?;
    let mut out = Vec::new();
    for (key, list) in events {
        let steps = first_event::walk(list);
        for step in steps.iter().filter(|s| {
            period.contains(s.group.moment.date)
                && s.basis() == EventKind::Payment
                && s.delta().is_positive()
        }) {
            out.extend(pending_step(ctx, org, key, step, &steps)?);
        }
    }
    out.sort_by_key(|a| (a.date, a.source));
    Ok(out)
}

/// [`pending`] of one payment.
fn pending_step(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: ContractKey,
    step: &Step,
    steps: &[Step],
) -> Result<Option<AdvanceGoods>> {
    let source = ctx.document(&step.group.recorder)?;
    if first_event::recorded_by_opening(&source)
        || !in_hryvnias(ctx, key)?
        || !first_event_invoices(ctx, org, &AnyDocRef(source.id), key)?.is_empty()
    {
        return Ok(None);
    }

    let (templates, origin) = templates_for(ctx, step, steps, &source)?;
    let total: Amount = templates.iter().map(total_of_row).sum();
    if origin != TemplateSource::Base || templates.len() < 2 || step.delta() >= total {
        return Ok(None);
    }
    let open = match invoice_paid(ctx, &source)? {
        Some(base) => open_of_invoice(ctx, (org, key), (step, steps), &base, &templates)?,
        None => None,
    }
    .unwrap_or_else(|| templates.iter().map(total_of_row).collect());
    let shares = allocate(step.delta(), open.iter().map(|a| Exact::new(a.decimal())))?;

    let mut rows = Vec::new();
    for (i, ((t, open), part)) in templates.iter().zip(&open).zip(shares).enumerate() {
        rows.push(AdvanceGoodsRow {
            line: i64::try_from(i + 1).map_err(|e| Error::internal(e.to_string()))?,
            item: t.item,
            description: t.description.clone(),
            vat_rate: t.rate.clone(),
            total: total_of_row(t),
            open: *open,
            part,
        });
    }
    Ok(Some(AdvanceGoods {
        source: source.id,
        number: source.number.clone(),
        date: source.date,
        counterparty: key.counterparty,
        counterparty_name: key
            .counterparty
            .map(|id| ctx.repr(&id.to_string()))
            .transpose()?,
        contract: key.contract,
        amount: step.delta(),
        rows,
    }))
}
