//! Row templates of a generated document: the item rows of its source, of the document the
//! source was based on, of the nearest shipment, of the adjusted tax invoice.

use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::invoices::documents::rows::{InvoiceRow, ROWS};
use crate::invoices::queries::first_event::{self, EventKind, Step};

/// A row template taken from another document.
#[derive(Debug, Clone)]
pub(super) struct Template {
    pub(super) item: Option<Id>,
    pub(super) description: String,
    pub(super) uktzed: String,
    pub(super) unit: Option<Id>,
    /// Quantity (графа 6), a decimal, because a row of a tax invoice may hold a share of a supply.
    pub(super) qty: Exact,
    pub(super) rate: String,
    pub(super) weight: Exact,
    /// The item is a service (`item.kind = service`): never the export of goods (type 07).
    pub(super) service: bool,
    /// The unit price of supply without VAT from the source row (`(total − vat) / qty`), if the row
    /// states its total and VAT: a tax invoice for a share of the row keeps this price (п. 201.1
    /// «є» ПКУ).
    pub(super) net_price: Option<Exact>,
    /// The row is supplied free of charge: the tax invoice states it with its quantity at the zero
    /// price (Порядок № 1307 п. 15; [`module_sdk_ledger::vat::supply::SupplyLine::free`]).
    pub(super) free: bool,
    /// The part of the quantity that the document covers, when it differs from row to row
    /// ([`super::advance_goods`]); `None`: the common share of the document.
    pub(super) part: Option<Exact>,
    /// The day of the supply that the row corrects, when it is not the day of its document: the sale
    /// day of goods returned to a shop later ([`module_sdk_ledger::vat::supply::SupplyLine::date`]).
    pub(super) day: Option<chrono::NaiveDate>,
}

impl Template {
    /// One piece of what `description` names, with the excess or the volume `weight`.
    pub(super) fn of_words(description: String, rate: &str, weight: Amount) -> Template {
        Template {
            item: None,
            description,
            uktzed: String::new(),
            unit: None,
            qty: Exact::from(Qty::from_int(1)),
            rate: rate.to_string(),
            weight: weight.exact(),
            service: false,
            net_price: None,
            free: false,
            part: None,
            day: None,
        }
    }
}

/// Item rows of any table of a document (rows with an `item` that is a catalog item).
pub(super) fn templates_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    default_rate: &str,
) -> Result<Vec<Template>> {
    // The prices of a document under a contract in a foreign currency are in that currency, not the
    // price of supply in hryvnias that a tax invoice shows (графа 9 — у гривнях з копійками,
    // п. 201.1 «є» ПКУ, Порядок № 1307 п. 16) (unverified). So a share of its row takes the volume
    // of the part per unit (not 6 of 10 pumps at 100 USD as 246 pcs × 100,00).
    let contract = crate::invoices::documents::contract_key(doc)?.contract;
    let foreign =
        crate::invoices::documents::contract_currency(ctx, contract)? != module_sdk_ledger::fx::UAH;
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let mut out = Vec::new();
    for rows in doc.tables.values() {
        for r in rows {
            // A row that is not an object of VAT never enters a tax invoice (ст. 196, п. 201.1
            // ПКУ): its supply is no first event either.
            if crate::invoices::queries::not_object::is_not_object_row(r)? {
                continue;
            }
            let Some(item_id) = r.read(InvoiceRow::F.item)?.map(|i| i.id()) else {
                continue;
            };
            let Some(item) = ctx.catalog_item_opt(&item_id)? else {
                continue;
            };
            if item.catalog_type != "item" {
                continue;
            }
            let qty = r.get_qty("qty")?;
            // A row of an adjustment after the supply keeps the quantity before it (`qtyBefore`). A
            // change of the volume shows the change of the quantity (графа 7 of the РК); a change
            // of the price shows the quantity whose price changed (графа 10).
            let before = r.get_qty("qtyBefore")?;
            let changed = if before.is_positive() && before != qty {
                (before - qty).abs()
            } else {
                qty
            };
            // The weight and the rate of the row: one rule with the VAT of a payment for the
            // document (`module_sdk_ledger::vat::payment`).
            let rate = module_sdk_ledger::vat::payment::row_rate(r, &item, default_rate)?;
            // For a row of a document in a foreign currency with prices without VAT, the weight is
            // its amount with VAT before the VAT is rounded in the currency (see `row_weight`).
            let weight = module_sdk_ledger::vat::payment::row_weight(
                r,
                rates.percent_of(&rate).filter(|_| foreign),
            )?;
            // Only a row of a supply (not of an adjustment of one) with its total and VAT gets a
            // unit price without VAT.
            let total = r.get_amount("total")?;
            let vat = r.get_amount("vat")?;
            // The price of the document when it is one without VAT, as in the lines of a supply
            // (`engine::vat::supply::net_unit_price`); else the net per unit with all its decimals.
            let net_price =
                (!foreign && !before.is_positive() && qty.is_positive() && total.is_positive())
                    .then(|| -> Result<Exact> {
                        let price = r.get_price("price")?;
                        Ok(if !price.is_zero() && qty * price == total - vat {
                            Exact::new(price.decimal())
                        } else {
                            Exact::new((total - vat).decimal() / qty.decimal())
                        })
                    })
                    .transpose()?;
            out.push(Template {
                item: Some(item.id),
                description: item.name.clone(),
                uktzed: module_sdk_ledger::vat::supply::item_code(&item)?,
                unit: item.data.read(ItemData::F.unit)?.map(|u| u.id()),
                qty: if changed.is_positive() {
                    Exact::new(changed.decimal())
                } else {
                    Exact::ZERO
                },
                rate,
                weight: Exact::new(weight),
                service: item.data.read(ItemData::F.kind)? == Some(ItemKind::Service),
                net_price,
                free: false,
                part: None,
                day: None,
            });
        }
    }
    Ok(out)
}

/// A row template for a supply line that its primary document gives
/// (`module_sdk_ledger::vat::supply`).
pub(super) fn template_of_line(line: module_sdk_ledger::vat::supply::SupplyLine) -> Template {
    Template {
        item: line.item,
        description: line.description,
        uktzed: line.code,
        unit: line.unit,
        qty: Exact::new(line.qty.decimal()),
        rate: line.rate,
        weight: Exact::new(line.weight.decimal()),
        service: line.service,
        net_price: line.net_price.map(|p| Exact::new(p.decimal())),
        free: line.free,
        part: None,
        day: line.date,
    }
}

/// Row templates for the supply lines of `doc`: the lines that its own module gives through the
/// core's port (`module_sdk_ledger::vat::supply::SupplyLines`). So a sale of a fixed asset is the
/// asset of its card, not «the nearest shipment». `None` if the type gives no lines (not a document
/// of a supply by the seller: an invoice for payment, the opening balances).
pub(super) fn supply_templates(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    app: &module_sdk_ledger::App,
    doc: &Document,
) -> Result<Option<Vec<Template>>> {
    module_sdk_ledger::vat::supply::supply_lines(app, ctx, doc)
        .map(|lines| Ok(lines?.into_iter().map(template_of_line).collect()))
        .transpose()
}

/// Row templates for the lines of `doc` that change the quantity of an earlier supply: the goods
/// returned to a shop after the day of their sale, among the supplies of a Z-report. Each has the
/// day of its sale.
pub(super) fn supply_lines_of_change(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    app: &module_sdk_ledger::App,
    doc: &Document,
) -> Result<Vec<Template>> {
    use module_sdk_ledger::vat::supply::{LineChange, supply_lines};

    let lines = supply_lines(app, ctx, doc).transpose()?;
    Ok(lines
        .into_iter()
        .flatten()
        .filter(|line| line.change == LineChange::Quantity)
        .map(template_of_line)
        .collect())
}

/// The supply lines of `doc` that its module gives (`module_sdk_ledger::vat::supply::SupplyLines`);
/// none for a type that gives none.
pub(super) fn supply_lines_of(
    ctx: &ReadCtx<'_>,
    doc: &Document,
) -> Result<Vec<module_sdk_ledger::vat::supply::SupplyLine>> {
    match module_sdk_ledger::vat::supply::supply_lines(ctx.app(), ctx, doc) {
        Some(lines) => lines,
        None => Ok(Vec::new()),
    }
}

/// Rows of the consolidated type 13 tax invoice for one source of conditional supplies: the goods
/// of its tables, or the goods that its module names as the conditional supply
/// (`module_sdk_ledger::vat::conditional::supply_rows`: for a waybill, the fuel above the norm, not
/// its refuels).
pub(super) fn conditional_templates(ctx: &ReadCtx<'_>, source: &Document) -> Result<Vec<Template>> {
    let Some(rows) = module_sdk_ledger::vat::conditional::supply_rows(ctx.app(), ctx, source)
    else {
        return templates_of(ctx, source, "20");
    };
    let mut only = source.clone();
    only.tables.clear();
    only.tables.insert("goods".into(), rows?);
    templates_of(ctx, &only, "20")
}

/// Rows of a tax invoice / adjustment row table (vat, total and price are recomputed on save).
pub(super) fn invoice_templates(doc: &Document) -> Result<Vec<Template>> {
    let f = InvoiceRow::F;
    let mut out = Vec::new();
    for r in doc.rows(ROWS) {
        out.push(Template {
            item: r.read(f.item)?.map(|i| i.id()),
            description: r.read_or_default(f.description)?,
            uktzed: r.read_or_default(f.uktzed)?,
            unit: r.read(f.unit)?.map(|u| u.id()),
            qty: Exact::new(crate::invoices::documents::rows::row_qty(r)?.value()),
            rate: r
                .read(f.vat_rate)?
                .map(|v| v.code().to_string())
                // saturate: a row without a rate has no code of the rate
                .unwrap_or_default(),
            weight: Exact::new(
                r.read(f.total)?
                    // saturate: a blank total of a row is zero, as the form shows it
                    .map_or(Amount::ZERO, |t| t.amount())
                    .decimal(),
            ),
            service: false,
            // The price without VAT of the row (графа 7): a share of the row keeps it (the tax
            // invoice «на себе» of a part of the advance refunded).
            net_price: r.read(f.price)?.map(|p| Exact::new(p.value())),
            free: false,
            part: None,
            day: None,
        });
    }
    Ok(out)
}

/// Where the row templates of a tax invoice come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemplateSource {
    /// The rows of the document of the first event itself (a shipment).
    Own,
    /// The rows of the document the payment is based on (the invoice for payment): the goods,
    /// the quantity and the price the advance pays for.
    Base,
    /// The rows of the nearest shipment of the contract at the rate of the step, or none.
    Other,
}

/// Row templates for a tax invoice of a step.
pub(super) fn templates_for(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    step: &Step,
    steps: &[Step],
    source: &Document,
) -> Result<(Vec<Template>, TemplateSource)> {
    let rate = step
        .delta_by_rate()
        .first()
        .map(|(r, _, _)| r.to_string())
        .unwrap_or_else(|| "20".to_string());
    // The money of returned goods credited as an advance pays for the supplies to come, not for the
    // returned goods: the rows of the nearest shipment, as for any advance.
    let offset = step.group.has(EventKind::Offset);
    let own = if offset {
        Vec::new()
    } else {
        match supply_templates(ctx, ctx.app(), source)? {
            Some(lines) => lines,
            None => templates_of(ctx, source, &rate)?,
        }
    };
    if !own.is_empty() {
        return Ok((own, TemplateSource::Own));
    }
    // Takes the goods of the base document only if it is an invoice for payment or a sale of a
    // customer, whose buyer is the party of the document entered on it. Another base (the advance
    // report a receipt was entered on) only filled in the document and describes no supply to its
    // counterparty (`module_sdk_ledger::vat::payment::paid_goods`: the invoice that the payment
    // names, or its base; the posting of the payment takes the rates of the advance from the same
    // document).
    let payer = match module_sdk_ledger::document::party::deal_party_id(ctx.app(), source)? {
        Some(p) => Some(p),
        None => source.header.get_id("corrSub1")?,
    };
    if !offset
        && let Some(payer) = payer
        && let Some(base_doc) = module_sdk_ledger::vat::payment::paid_goods(
            ctx,
            source,
            module_sdk_ledger::settlements::Side::Customer,
            &payer,
        )?
    {
        let t = templates_of(ctx, &base_doc, &rate)?;
        if !t.is_empty() {
            return Ok((t, TemplateSource::Base));
        }
    }
    Ok((
        shipped_at_rates(ctx, step, steps, &rate)?,
        TemplateSource::Other,
    ))
}

/// The rows of the nearest shipment of the contract that has goods at the rates of `step`: of the
/// next ones, otherwise of the previous ones (not of the opening balances). The rate of an advance
/// is the one that its payment charged (п. 187.1, 193.1 ПКУ), and the shipment only names the goods,
/// so its rows at other rates are left out. An advance at several rates has no such rows.
fn shipped_at_rates(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    step: &Step,
    steps: &[Step],
    default_rate: &str,
) -> Result<Vec<Template>> {
    let rates = step.delta_by_rate();
    if rates.len() > 1 {
        return Ok(Vec::new());
    }
    let shipments: Vec<&Step> = steps
        .iter()
        .filter(|s| s.group.has(EventKind::Shipment) && s.group.recorder != step.group.recorder)
        .collect();
    let later = shipments
        .iter()
        .filter(|s| s.group.moment > step.group.moment);
    let earlier = shipments
        .iter()
        .rev()
        .filter(|s| s.group.moment < step.group.moment);
    for s in later.chain(earlier) {
        // The opening balances are the history of the first event, not a shipment with goods: their
        // tables hold the stock of the whole organization (a buyer's advance must not turn into the
        // sugar and the oil of the opening stock, in proportion to it).
        let Some(doc) = ctx
            .document_opt(&s.group.recorder)?
            .filter(|d| !first_event::recorded_by_opening(d))
        else {
            continue;
        };
        let mut rows = match supply_templates(ctx, ctx.app(), &doc)? {
            Some(lines) => lines,
            None => templates_of(ctx, &doc, default_rate)?,
        };
        rows.retain(|t| t.rate == default_rate);
        if !rows.is_empty() {
            return Ok(rows);
        }
    }
    Ok(Vec::new())
}
