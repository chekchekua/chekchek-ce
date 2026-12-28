//! The tax invoices of type 15 on the excess of the taxable base over the price of the supply
//! (п. 188.1 ПКУ; Порядок № 1307 п. 15) and the rows of the adjustments to them.
//!
//! «Графи 3.1, 3.2.1, 3.2.2, 3.3, 4, 5, не заповнюються» (п. 16); the quantity of the supply, the
//! excess per unit, the volume and the VAT are (п. 16 пп. 4, 5: графи 6, 7; that графа 7 is the
//! excess per unit is unverified). Графа 2 has the goods and the words of the
//! excess ([`excess_description`]).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Link, Ref};
use module_sdk_ledger::vat::min_base::{ExcessLine, goods_excess};
use module_sdk_ledger::vat::supply::disposes_of_assets;
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::Generator;
use super::rows::{build_rows, build_rows_share};
use super::special::free_templates;
use super::templates::{Template, invoice_templates, supply_templates, templates_of};
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::{self as doc_rows, ROWS, excess_description};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::queries::first_event::SpecialEvent;
use crate::model::codes::FirstEvent;
use crate::model::reasons::ReasonType;

impl Generator<'_, '_> {
    /// The tax invoice of type 15 on the excess of the minimum base over the price of the supply
    /// (п. 188.1 ПКУ).
    pub(super) fn min_base_invoice(
        &mut self,
        source: &Document,
        list: &[SpecialEvent],
        rates: &VatRates,
    ) -> Result<()> {
        let event = &list[0];
        // For a free supply, the recipient's tax invoice at the zero price goes with the tax
        // invoice of type 15 (Порядок № 1307 п. 15). A free supply is a free transfer of goods, or
        // a sale whose lines its module marks free (a service «Безоплатно»).
        let free_lines = free_templates(self.ctx, source)?;
        if event.free || !free_lines.is_empty() {
            self.free_supply_invoice(source, event, free_lines)?;
        }

        let h = TaxInvoiceHeader::F;
        let mut doc = Document::new(TAX_INVOICE, self.org, event.moment.date);
        if let Some(cp) = event.key.counterparty {
            doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
        }
        if let Some(c) = event.key.contract {
            doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
        }
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Other);
        doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::MinBase);
        doc_rows::set(&mut doc.header, h.source_document, Link::new(source.id));
        doc.based_on = Some(source.id);
        doc.comment = format!(
            "Складено на суму {} (п. 188.1 ПКУ): {}",
            self.excess_words(source, event),
            self.ctx.repr(&source.id.to_string())?
        );
        *doc.rows_mut(ROWS) = self.excess_rows(source, list, rates)?;
        self.save(doc)
    }

    /// The words of the excess for the comment of the tax invoice. For non-current assets the base
    /// is not below the carrying (residual) value at the start of the month; for other items, not
    /// below the purchase price (п. 188.1 ПКУ).
    fn excess_words(&self, source: &Document, event: &SpecialEvent) -> &'static str {
        if disposes_of_assets(self.ctx.app(), &source.doc_type) {
            "перевищення балансової (залишкової) вартості необоротного активу над ціною постачання"
        } else if event.free {
            "ціни придбання безоплатно переданих товарів"
        } else {
            "перевищення ціни придбання над ціною постачання"
        }
    }

    /// The rows of the excess, by the rate of its events.
    fn excess_rows(
        &self,
        source: &Document,
        list: &[SpecialEvent],
        rates: &VatRates,
    ) -> Result<Vec<Row>> {
        let mut by_rate: BTreeMap<&str, Vec<&SpecialEvent>> = BTreeMap::new();
        for event in list {
            by_rate.entry(event.rate).or_default().push(event);
        }
        let goods = goods_excess(self.ctx, &source.id, source.date)?;

        let mut rows = Vec::new();
        for (rate, events) in by_rate {
            let gross: Amount = events.iter().map(|e| e.gross).sum();
            let vat: Amount = events.iter().map(|e| e.vat).sum();
            let templates = if events.iter().all(|e| e.asset.is_some()) {
                self.asset_templates(&events)?
            } else {
                let goods: Vec<&ExcessLine> = goods
                    .iter()
                    .filter(|line| VatRate::parse(rate) == Some(line.rate))
                    .collect();
                self.goods_templates(source, &goods, (rate, gross))?
            };
            rows.extend(build_rows(
                rates,
                templates.into_iter().map(of_excess).collect(),
                gross,
                vat,
                true,
            )?);
        }
        Ok(rows)
    }

    /// The assets sold below their carrying amount, one piece each.
    fn asset_templates(&self, events: &[&SpecialEvent]) -> Result<Vec<Template>> {
        let mut out = Vec::new();
        for event in events {
            if let Some(asset) = event.asset {
                let name = self.ctx.catalog_item(&asset)?.name;
                out.push(Template::of_words(name, event.rate, event.gross));
            }
        }
        Ok(out)
    }

    /// The goods and services whose excess at `rate` is `gross`: the rows of goods at their own
    /// excess, and what is left of it on the services. When the costs of the rows do not give the
    /// excess (an adjustment of the price, a cost corrected later), all the rows of the document
    /// share it by their amounts.
    fn goods_templates(
        &self,
        source: &Document,
        goods: &[&ExcessLine],
        (rate, gross): (&str, Amount),
    ) -> Result<Vec<Template>> {
        let own: Vec<Template> = templates_of(self.ctx, source, rate)?;
        let of_goods: Amount = goods.iter().map(|line| line.base + line.vat).sum();
        let services: Vec<Template> = own.iter().filter(|t| t.service).cloned().collect();
        let rest = gross - of_goods;
        if rest.is_negative() || (!rest.is_zero() && services.is_empty()) || goods.is_empty() {
            let shared = match goods.is_empty() && !services.is_empty() {
                true => services,
                false => own,
            };
            return match shared.is_empty() {
                true => self.described_supply(source, (rate, gross)),
                false => Ok(shared),
            };
        }

        let mut out = Vec::new();
        for line in goods {
            let name = self.ctx.catalog_item(&line.item)?.name;
            out.push(Template {
                item: Some(line.item),
                qty: Exact::new(line.qty.decimal()),
                ..Template::of_words(name, rate, line.base + line.vat)
            });
        }
        let weights: Vec<_> = services.iter().map(|t| t.weight.decimal()).collect();
        let shares =
            Amount::allocate(rest, &weights).map_err(|e| Error::internal(e.to_string()))?;
        for (service, share) in services.into_iter().zip(shares) {
            out.push(Template {
                weight: share.exact(),
                ..service
            });
        }
        Ok(out)
    }

    /// The supply of a document without rows of goods and services: what its module names (the
    /// assets of a sale posted before its events named them) or its title, as one row.
    fn described_supply(
        &self,
        source: &Document,
        (rate, gross): (&str, Amount),
    ) -> Result<Vec<Template>> {
        let names: Vec<String> = supply_templates(self.ctx, self.ctx.app(), source)?
            .into_iter()
            .flatten()
            .map(|t| t.description)
            .collect();
        let supply = match names.is_empty() {
            true => self.ctx.repr(&source.id.to_string())?,
            false => names.join("; "),
        };
        Ok(vec![Template::of_words(supply, rate, gross)])
    }

    /// The rows of the adjustment that takes the excess `gross` with `vat` of the goods returned by
    /// `recorder` out of `invoice`: their quantity at the excess per unit of the invoice (п. 23).
    /// When the goods do not give the sum, every row gives its share of it.
    pub(super) fn returned_excess_rows(
        &self,
        recorder: Id,
        invoice: &Document,
        (gross, vat): (Amount, Amount),
    ) -> Result<Vec<Row>> {
        let rates = VatRates::on(self.ctx, invoice.date)?;
        let rows = invoice_templates(invoice)?;
        let returned = self.returned_goods(recorder, &rows)?;
        let net: Exact = returned
            .iter()
            .filter_map(|t| t.net_price.map(|price| t.qty * price))
            .sum();
        if !returned.is_empty() && net.round(Rounding::Kopeck) == gross - vat {
            return build_rows(&rates, returned, gross, vat, true);
        }

        let total: Exact = rows.iter().map(|t| t.weight).sum();
        let share = gross
            .exact()
            .checked_div(total)
            .map(|share| share.decimal());
        build_rows_share(&rates, rows, gross, vat, share)
    }

    /// The rows of an invoice for the goods that `recorder` returned, with the quantity returned.
    fn returned_goods(&self, recorder: Id, rows: &[Template]) -> Result<Vec<Template>> {
        let mut back = templates_of(self.ctx, &self.ctx.document(&recorder)?, "20")?;
        let mut out = Vec::new();
        for row in rows {
            let Some(goods) = back
                .iter_mut()
                .find(|t| t.item.is_some() && t.item == row.item && t.qty > Exact::ZERO)
            else {
                continue;
            };
            let qty = goods.qty.min_of(row.qty);
            // A row without a quantity gives no goods back.
            let Some(weight) = (row.weight * qty).checked_div(row.qty) else {
                continue;
            };
            goods.qty -= qty;
            out.push(Template {
                qty,
                weight,
                ..row.clone()
            });
        }
        Ok(out)
    }
}

/// `template` as a row of a tax invoice of type 15: the words of графа 2 and no codes or units. Its
/// price is the excess per unit, not the price of the supply.
fn of_excess(template: Template) -> Template {
    Template {
        description: excess_description(&template.description),
        uktzed: String::new(),
        unit: None,
        net_price: None,
        free: false,
        ..template
    }
}
