//! The consolidated tax invoice of the buyer «на себе» of a payable written off (the option
//! `vat.payableWriteOffLiability` = `SELF_INVOICE`, the default: ЗІР 101.24 № 43482,
//! `vat_return::queries::declaration::write_off`; booked by the calculator `vat.line15`, Дт 949
//! Кт 641) and of a refund of a prepayment past the term:
//! the supplier refunds the prepayment, its tax invoice on the advance is older than 1095
//! days and no adjustment to it can be registered (п. 192.1 абз. 2 ПКУ); under the policy option
//! `vat.refundPastAdjustmentTerm` = `SELF_INVOICE` (the default) the buyer charges the liabilities
//! by the mechanism of п. 198.5 ПКУ on the VAT the credit of the advance held in the part refunded
//! and registers his own tax invoice (ЗІР 101.15 № 41571, an auxiliary source; line 4.1 of the
//! return — Порядок № 21 розд. V п. 3 пп. 5).
//!
//! **The tax invoice.** One per month, dated its last day (п. 198.5 ПКУ: «не пізніше останнього дня
//! звітного (податкового) періоду»; Порядок № 1307 п. 11: the consolidated tax invoice, the
//! conditional ІПН of the buyer). It has type 13 (Порядок № 1307 п. 8: «13 - Складена у зв'язку з
//! використанням виробничих або невиробничих засобів, інших товарів/послуг не в господарській
//! діяльності»; this is the type the professional press names, as the closed list gives no closer
//! one: **(unverified)**) and the consolidated code 1 (п. 198.5). Графа 2 of every row holds the
//! date and the number of the supplier's tax invoice on the advance and, for type 13, the
//! nomenclature of its goods (Порядок № 1307 п. 16 пп. 1); the row holds the tax base and the VAT
//! of the part, by the rates and the rows of that invoice. The refund books the liability (the
//! calculator `vat.line15`, Дт 644 Кт 641 on the last day of the month); the invoice books nothing.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Link, TypedRow};
use module_sdk_ledger::vat::VatRates;

use super::lookup::{existing_for, kept, reason_of};
use super::rows::build_rows_share;
use super::templates::invoice_templates;
use super::{Generator, Skipped};

use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::incoming_tax_invoice::{IncomingTaxInvoiceHeader, drawn_on};
use crate::invoices::documents::rows::{self as doc_rows, InvoiceRow, ROWS};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::model::codes::{Consolidated, FirstEvent};
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;
use crate::vat_return::queries::declaration::line15::{self, SelfInvoiced};

impl Generator<'_, '_> {
    /// The consolidated tax invoice of type 13 «на себе» of the refunds of a prepayment past the
    /// term and of the payables written off of `period` ([`line15::self_invoice_parts`]). A refund
    /// that already has one is skipped with a reason.
    pub(super) fn refund_self_invoice(&mut self, period: Period) -> Result<()> {
        let parts = line15::self_invoice_parts(self.ctx, &self.org, period)?;
        if parts.is_empty() {
            return Ok(());
        }
        let rates = VatRates::on(self.ctx, period.last_day())?;
        let mut rows = Vec::new();
        let mut sources: Vec<Id> = Vec::new();
        let mut refunds: Vec<String> = Vec::new();
        let mut write_offs: Vec<String> = Vec::new();
        for (_, part) in parts {
            if self.self_invoice_drawn(&part)? {
                continue;
            }
            let Some(invoice) = self.ctx.document_opt(&part.registration)? else {
                continue;
            };
            let supplier_invoice = SupplierInvoice::of(&invoice)?;
            rows.extend(self.rows_of_part(&rates, &invoice, &supplier_invoice, &part)?);
            if !sources.contains(&part.recorder) {
                sources.push(part.recorder);
            }
            let list = if part.written_off {
                &mut write_offs
            } else {
                &mut refunds
            };
            list.push(format!(
                "ПН № {} від {} — база {}, ПДВ {}",
                supplier_invoice.number,
                supplier_invoice.date,
                money(part.base),
                money(part.vat)
            ));
        }
        let Some(first) = sources.first().copied() else {
            return Ok(());
        };

        let h = TaxInvoiceHeader::F;
        let mut doc = Document::new(TAX_INVOICE, self.org, period.last_day());
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Other);
        doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::NonBusinessUse);
        doc_rows::set(&mut doc.header, h.consolidated, Consolidated::NonBusiness);
        doc_rows::set(&mut doc.header, h.source_document, Link::new(first));
        let all = sources.into_iter().map(Link::new).collect();
        doc_rows::set(&mut doc.header, h.source_documents, all);
        doc.comment = comment_of(period, &refunds, &write_offs);
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }

    /// Whether the refund or the write-off already has its tax invoice; the run then names it.
    fn self_invoice_drawn(&mut self, part: &SelfInvoiced) -> Result<bool> {
        let source = AnyDocRef(part.recorder);
        let existing = kept(
            existing_for(self.ctx, &self.org, TAX_INVOICE, &source)?,
            |d| Ok(reason_of(d)? == Some(ReasonType::NonBusinessUse)),
        )?;
        let Some(first) = existing.first() else {
            return Ok(false);
        };
        self.result.skipped.push(Skipped {
            reason: format!(
                "Зведену ПН «на себе» за {} (п. 198.5 ПКУ) уже складено: {}",
                if part.written_off {
                    "списанням кредиторської заборгованості"
                } else {
                    "поверненням передоплати"
                },
                first.number
            ),
            source_document: part.recorder,
            doc_id: Some(first.id),
        });
        Ok(true)
    }

    /// The rows of the part of the supplier's tax invoice that is refunded or written off.
    fn rows_of_part(
        &self,
        rates: &VatRates,
        invoice: &Document,
        supplier_invoice: &SupplierInvoice,
        part: &SelfInvoiced,
    ) -> Result<Vec<Row>> {
        let templates = invoice_templates(invoice)?;
        // The part refunded or written off is the credit of the registration, and its sums come
        // only from its rows: a registration without rows has no credit to refund, so its rows are
        // always there — графа 2 of type 13 names the nomenclature of the supplier (Порядок № 1307
        // п. 16 пп. 1 абз. 5), a row without it would not do.
        let names: Vec<String> = templates.iter().map(|t| t.description.clone()).collect();
        // The part of the goods of the supplier's tax invoice the refund takes back (the write-off
        // leaves unpaid): the price of its row, the quantity of the part — base / price (Порядок №
        // 1307 п. 16, графи 6, 7, `share_qty_price`): 50 × 100,00, повернуто 0,4 — 20 × 100,00 = 2
        // 000,00.
        let gross = part.base + part.vat;
        let whole = templates.iter().fold(Exact::ZERO, |s, t| s + t.weight);
        let share = Exact::from(gross)
            .checked_div(whole)
            .filter(|s| whole > Exact::ZERO && *s > Exact::ZERO)
            .map(Exact::decimal);
        let mut rows = build_rows_share(rates, templates, gross, part.vat, share)?;

        // Порядок № 1307 п. 16 пп. 1: «дати складання та порядкові номери податкових накладних,
        // складених на такого платника податку при постачанні йому товарів/послуг … у податкових
        // накладних … у яких … зазначено тип причини 13, у цій графі також зазначається опис
        // (номенклатура) товарів / послуг постачальника (продавця)»
        let reference = format!("{} № {}", supplier_invoice.date, supplier_invoice.number);
        for (row, name) in rows.iter_mut().zip(names) {
            let name = match row.read(InvoiceRow::F.item)? {
                Some(item) if name.trim().is_empty() => self.ctx.repr(&item.id().to_string())?,
                Some(_) | None => name,
            };
            let description = if name.trim().is_empty() {
                reference.clone()
            } else {
                format!("{reference}: {}", name.trim())
            };
            doc_rows::set_taken(row, InvoiceRow::F.description, description);
        }
        Ok(rows)
    }
}

/// The number and the date of the supplier's tax invoice, as the texts name them.
struct SupplierInvoice {
    number: String,
    date: String,
}

impl SupplierInvoice {
    fn of(invoice: &Document) -> Result<Self> {
        // Required by a posted registration (`validate`).
        let number = invoice
            .header
            .read_req(IncomingTaxInvoiceHeader::F.supplier_number)?;
        Ok(SupplierInvoice {
            number: number.trim().to_string(),
            date: ua_date(drawn_on(invoice)?),
        })
    }
}

fn comment_of(period: Period, refunds: &[String], write_offs: &[String]) -> String {
    let mut reasons = Vec::new();
    if !refunds.is_empty() {
        reasons.push(format!(
            "повернення передоплати за ПН, складеною понад 1095 днів тому — зобов'язання за механізмом п. 198.5 ПКУ (ЗІР 101.15 № 41571): {}",
            refunds.join("; ")
        ));
    }
    if !write_offs.is_empty() {
        reasons.push(format!(
            "списання кредиторської заборгованості, ПДВ з якої був у податковому кредиті — зобов'язання за механізмом п. 198.5 ПКУ (ЗІР 101.24 № 43482): {}",
            write_offs.join("; ")
        ));
    }
    format!(
        "Зведена ПН «на себе» за {}: {}",
        period.label_ua(),
        reasons.join("; ")
    )
}
