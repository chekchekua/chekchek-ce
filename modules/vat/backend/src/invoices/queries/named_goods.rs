//! The goods the tax invoices of a deal name against the goods supplied.
//!
//! An advance takes the rows of the invoice for payment, and the first event of the shipments goes
//! by the sums of that invoice. So when the goods of the invoice are shipped one after another, the
//! tax invoices may agree with the supply in the sum but name other quantities (пп. «е» п. 201.1
//! ПКУ asks for the quantity of every row). Of 8 pieces and one service paid by half, the 8 pieces
//! shipped first give 4 + 1,24 pieces and a half of the service. The law does not say how the
//! advance is divided between the rows of the invoice, so this module only finds the difference
//! ([`differences`]) and the accountant decides what to correct.
//!
//! The documents compared are [`settled`] runs of the first event: from an advance to the shipment
//! that leaves nothing of it. There the tax invoices of the run are equal to its shipments, so
//! their quantities have to be equal too. While a part of the advance waits for a shipment, the
//! invoices rightly name goods not supplied yet. The runs of one invoice for payment are compared
//! together ([`Deal::together`]): the shipment after the settled advance makes the difference of
//! the first ones final, and it is the last moment to name it.

use std::collections::BTreeMap;

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::kernel::{Exact, format_date_ua};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::supply::{LineChange, supply_lines};

use super::first_event::{ContractKey, EventKind, Step};
use crate::invoices::documents::contract_currency;
use crate::invoices::documents::generator::first_event_invoices;
use crate::invoices::documents::rows::{InvoiceRow, row_qty};
use crate::invoices::documents::tax_adjustment::groups;
use crate::model::sources::is_retail_report;

/// How many items a message names; it counts the others.
const SHOWN: usize = 5;

/// The tax invoices of a run that name other quantities than it supplies.
pub(crate) struct Difference {
    /// The tax invoices of the run, by their date.
    pub invoices: Vec<Document>,
    items: Vec<ItemDifference>,
}

struct ItemDifference {
    item: Id,
    named: Exact,
    supplied: Exact,
}

/// The quantities of an item in the tax invoices and in the shipments of a run.
#[derive(Default)]
struct Quantities {
    named: Exact,
    supplied: Exact,
    /// The highest price of a unit with VAT, to tell a difference from a rounding.
    price: Exact,
    unit: Option<Id>,
}

impl Quantities {
    /// The quantities are in one unit: another one cannot be compared.
    fn same_unit(&mut self, unit: Option<Id>) -> bool {
        let same = self.unit.is_none() || unit.is_none() || self.unit == unit;
        self.unit = self.unit.or(unit);
        same
    }

    /// A row of `qty` units for `gross` with VAT.
    fn see_price(&mut self, gross: Exact, qty: Exact) {
        let price = Exact::new(gross.decimal() / qty.decimal());
        if price > self.price {
            self.price = price;
        }
    }
}

fn shipped_of(step: &Step) -> Amount {
    let events = step.group.events.iter();
    events
        .filter(|e| matches!(e.kind, EventKind::Shipment | EventKind::Return))
        .map(|e| e.gross)
        .sum()
}

/// The runs of `steps`, each to the first moment that leaves nothing of the advance: from an
/// advance to the shipment that settles it, or one shipment without an advance.
fn settled<'s>(steps: impl Iterator<Item = &'s Step>) -> Vec<Vec<&'s Step>> {
    let mut out = Vec::new();
    let mut run: Vec<&Step> = Vec::new();
    let mut advance = Amount::ZERO;
    for step in steps {
        run.push(step);
        advance += step.delta() - shipped_of(step);
        if advance.is_zero() {
            out.push(std::mem::take(&mut run));
        }
    }
    out
}

/// An advance and its shipments: one shipment without an advance names its own goods.
fn has_advance(run: &[&Step]) -> bool {
    run.len() > 1
}

/// The runs of an invoice for payment, or of a whole contract.
struct Deal<'s> {
    /// The invoice for payment: its goods are supplied by all its runs together.
    of_invoice: bool,
    runs: Vec<Vec<&'s Step>>,
}

impl<'s> Deal<'s> {
    /// The last of the `wanted` runs of an invoice for payment with all the runs before it. The
    /// shipment that takes the rest of the advance leaves a difference that the next shipment
    /// closes or makes final, and only the runs together tell which.
    fn together(&self, wanted: &impl Fn(&[&Step]) -> bool) -> Option<Vec<&'s Step>> {
        let last = self.runs.iter().rposition(|run| wanted(run))?;
        let runs = self.runs.get(..=last)?;
        let told = self.of_invoice && runs.iter().any(|run| has_advance(run));
        told.then(|| runs.concat())
    }

    /// The runs of an advance with its shipments, each by itself.
    fn apart(&self) -> impl Iterator<Item = &Vec<&'s Step>> {
        self.runs.iter().filter(|run| has_advance(run))
    }
}

/// The deals of a contract: every invoice for payment, and the whole contract where a shipment
/// took the advance of another invoice.
fn deals_of(steps: &[Step]) -> Vec<Deal<'_>> {
    let mut by_invoice: BTreeMap<Option<Id>, Vec<&Step>> = BTreeMap::new();
    for step in steps {
        let invoice = step.group.events.iter().find_map(|e| e.invoice);
        by_invoice.entry(invoice).or_default().push(step);
    }
    let mut out: Vec<Deal<'_>> = Vec::new();
    for (invoice, of_invoice) in by_invoice {
        out.push(Deal {
            of_invoice: invoice.is_some(),
            runs: settled(of_invoice.into_iter()),
        });
    }
    if out.len() > 1 {
        let mut whole = settled(steps.iter());
        whole.retain(|run| {
            let mut judged = out.iter().flat_map(Deal::apart).flatten();
            !judged.any(|o| run.iter().any(|s| std::ptr::eq(*o, *s)))
        });
        out.push(Deal {
            of_invoice: false,
            runs: whole,
        });
    }
    out
}

/// The [`Difference`]s of a contract in the runs `wanted`. `draft` is a tax invoice as it is being
/// saved: it takes the place of its stored version.
pub(crate) fn differences(
    ctx: &dyn BoundedReads,
    org: &Id,
    key: ContractKey,
    steps: &[Step],
    draft: Option<&Document>,
    wanted: impl Fn(&[&Step]) -> bool,
) -> Result<Vec<Difference>> {
    let mut out = Vec::new();
    for deal in deals_of(steps) {
        if !deal.runs.iter().any(|run| wanted(run))
            || contract_currency(ctx, key.contract)? != module_sdk_ledger::fx::UAH
        {
            continue;
        }
        if let Some(together) = deal.together(&wanted)
            && let Some(found) = compared(ctx, (org, key), &together, draft)?
        {
            out.push(found);
            continue;
        }
        for run in deal.apart().filter(|run| wanted(run)) {
            out.extend(compared(ctx, (org, key), run, draft)?);
        }
    }
    out.retain(|found| !found.items.is_empty());
    Ok(out)
}

/// The tax invoices of `run` against its shipments, with the items that differ; `None` when the
/// documents do not tell it: a return or a change of the price among them, a row without an item or
/// a quantity, tax invoices not equal to the shipments.
fn compared(
    ctx: &dyn BoundedReads,
    (org, key): (&Id, ContractKey),
    run: &[&Step],
    draft: Option<&Document>,
) -> Result<Option<Difference>> {
    let mut items: BTreeMap<Id, Quantities> = BTreeMap::new();
    let mut invoices: Vec<Document> = Vec::new();
    let mut raised = Amount::ZERO;
    for step in run {
        let plain = step.group.events.iter().all(|e| {
            matches!(e.kind, EventKind::Shipment | EventKind::Payment) && e.adjusts.is_none()
        });
        if !plain {
            return Ok(None);
        }
        raised += step.delta();
        let source = step.group.recorder;
        if step.group.has(EventKind::Shipment) && !add_supplied(ctx, &source, &mut items)? {
            return Ok(None);
        }
        for d in first_event_invoices(ctx, org, &AnyDocRef(source), key)? {
            if !invoices.iter().any(|i| i.id == d.id) {
                invoices.push(d);
            }
        }
    }
    if let Some(draft) = draft {
        invoices.retain(|i| i.id != draft.id);
        invoices.push(draft.clone());
    }
    invoices.sort_by_key(|d| (d.date, d.seq));

    let mut named = Amount::ZERO;
    for invoice in &invoices {
        let Some(gross) = add_named(ctx, invoice, &mut items)? else {
            return Ok(None);
        };
        named += gross;
    }
    if named != raised {
        return Ok(None);
    }
    // A kopeck for the rounding of every document.
    let documents = i64::try_from(run.len()).map_err(|e| Error::internal(e.to_string()))?;
    let tolerance = Exact::from(Amount::from_scaled(documents));
    let items: Vec<ItemDifference> = items
        .into_iter()
        .filter(|(_, q)| {
            let differs = (q.named.decimal() - q.supplied.decimal()).abs();
            Exact::new(differs) * q.price > tolerance
        })
        .map(|(item, q)| ItemDifference {
            item,
            named: q.named,
            supplied: q.supplied,
        })
        .collect();
    Ok(Some(Difference { invoices, items }))
}

/// Adds the lines of the shipment `source`; `false` when they do not tell the quantities.
fn add_supplied(
    ctx: &dyn BoundedReads,
    source: &Id,
    items: &mut BTreeMap<Id, Quantities>,
) -> Result<bool> {
    let document = ctx.document(source)?;
    if is_retail_report(ctx.app(), &document.doc_type) {
        return Ok(false);
    }
    let Some(lines) = supply_lines(ctx.app(), ctx, &document) else {
        return Ok(false);
    };
    for line in lines? {
        // A supply that is not an object of VAT has no tax invoice (ст. 196 ПКУ).
        if VatRate::parse(&line.rate) == Some(VatRate::NotObject) {
            continue;
        }
        let qty = Exact::from(line.qty);
        let Some(item) = line.item.filter(|_| qty > Exact::ZERO) else {
            return Ok(false);
        };
        let of_item = items.entry(item).or_default();
        if line.change != LineChange::Supply || !of_item.same_unit(line.unit) {
            return Ok(false);
        }
        of_item.supplied += qty;
        of_item.see_price(line.weight, qty);
    }
    Ok(true)
}

/// Adds the rows of a tax invoice after its adjustments: its amount with VAT; `None` when they do
/// not tell the quantities.
fn add_named(
    ctx: &dyn BoundedReads,
    invoice: &Document,
    items: &mut BTreeMap<Id, Quantities>,
) -> Result<Option<Amount>> {
    let r = InvoiceRow::F;
    let mut total = Amount::ZERO;
    for row in groups::current_lines(ctx, invoice, None)?.0 {
        let gross = groups::row_amount(&row)? + groups::row_vat(&row)?;
        total += gross;
        let qty = Exact::new(row_qty(&row)?.value());
        if gross.is_zero() && qty == Exact::ZERO {
            continue;
        }
        let Some(item) = row.read(r.item)?.filter(|_| qty > Exact::ZERO) else {
            return Ok(None);
        };
        let of_item = items.entry(item.id()).or_default();
        if !of_item.same_unit(row.read(r.unit)?.map(|u| u.id())) {
            return Ok(None);
        }
        of_item.named += qty;
        of_item.see_price(Exact::from(gross), qty);
    }
    Ok(Some(total))
}

impl Difference {
    /// «Податкові накладні ПН-000001 від …, … разом називають не ті кількості, що поставлено: …».
    pub(crate) fn message(&self, ctx: &dyn BoundedReads) -> Result<String> {
        let mut invoices = Vec::new();
        for d in &self.invoices {
            invoices.push(format!("{} від {}", d.number, format_date_ua(d.date)));
        }
        let mut items = Vec::new();
        for i in self.items.iter().take(SHOWN) {
            items.push(format!(
                "«{}» — у накладних {}, поставлено {}",
                ctx.repr(&i.item.to_string())?,
                quantity(i.named),
                quantity(i.supplied)
            ));
        }
        let others = self.items.len() - items.len();
        if others > 0 {
            items.push(format!("ще позицій: {others}"));
        }
        Ok(format!(
            "Податкові накладні {} разом називають не ті кількості, що поставлено, хоча суми однакові: {}. Так буває, коли аванс сплачено за кілька позицій, а відвантажено їх не в тій пропорції, яку назвала накладна на аванс. Звірте кількість кожної позиції з рахунком на оплату й документами постачання до реєстрації накладних (пп. «е» п. 201.1 ПКУ)",
            invoices.join(", "),
            items.join("; ")
        ))
    }
}

/// A quantity as a tax invoice shows it, with a decimal comma.
fn quantity(qty: Exact) -> String {
    qty.decimal().normalize().to_string().replace('.', ",")
}
