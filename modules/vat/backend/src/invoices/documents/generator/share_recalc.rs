//! The adjustments of the annual recalculation of the share of ст. 199 ПКУ (п. 199.4, 199.5;
//! `crate::vat_return::share_recalc`): one adjustment to every consolidated tax invoice of type 08
//! or 09 code 2 of a posted recalculation of the period, dated with the recalculation; a decrease
//! and an increase of the same invoice (rows of different rates with differently applied shares)
//! are two adjustments. The rows change the volume of the rows of the invoice: the rows of every
//! purchase (графа 2 — the date and the number of its tax invoice, Порядок № 1307 п. 16 пп. 1) by
//! the change of that purchase (п. 199.4, 199.5 ПКУ — the liabilities of п. 199.1 charged on each
//! purchase), else distributed by the rows of the rate, without a quantity and a price — the rows
//! of the consolidated invoice have none («РК до зведеної ПН … заповнювати як саму зведену ПН …
//! лише обсяг і ПДВ з одиницею «грн»»), with the reason code 202 «Коригування зведеної податкової
//! накладної, складеної відповідно до пункту 199.1 статті 199 ПКУ» (the directory of the
//! conventional codes of the reasons of adjustment of ДПС, Порядок № 1307 п. 23 — the directory
//! read in the text of «Дебет-Кредит» 24.09.2021, перевірити на tax.gov.ua).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Link, TypedRow};
use module_sdk_ledger::vat::VatRates;

use super::lookup::kept;
use super::rows::{build_rows, set_sums};
use super::templates::{Template, invoice_templates};
use super::{Generator, Skipped};

use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::rows::{self as doc_rows, AdjustmentRow, InvoiceRow, ROWS};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_adjustment::groups::by_invoices;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::model::codes::{AdjustmentKind, AdjustmentReason, RowReason};
use crate::model::rates::ua_date;
use crate::vat_return::share_recalc::{self, RECALC_ROWS, ShareRecalcHeader, ShareRecalcRow};

/// The change of a consolidated tax invoice at one rate: the volume and the VAT (absolute values),
/// and the same for each of its purchases (`(document of the credit, base, vat)`; if empty, the
/// change is distributed by the rows).
struct RateChange {
    rate: String,
    base: Amount,
    vat: Amount,
    purchases: Vec<(Id, Amount, Amount)>,
}

/// The changes of a consolidated tax invoice that go one way: one adjustment.
struct InvoiceChange {
    invoice: Id,
    increase: bool,
    by_rate: Vec<RateChange>,
}

impl InvoiceChange {
    /// The adjustment of `done` to the same invoice that goes the same way.
    fn drawn_in<'d>(&self, done: &'d [Document]) -> Result<Option<&'d Document>> {
        let h = TaxAdjustmentHeader::F;
        let same = kept(done.iter(), |d| {
            let invoice = d.header.read(h.tax_invoice)?.map(|r| r.id());
            Ok(invoice == Some(self.invoice)
                && d.header.read(h.kind)? == Some(kind_of(self.increase)))
        })?;
        Ok(same.into_iter().next())
    }
}

fn kind_of(increase: bool) -> AdjustmentKind {
    if increase {
        AdjustmentKind::Increase
    } else {
        AdjustmentKind::Decrease
    }
}

/// The changes of the consolidated tax invoices in the rows of a recalculation, in the order of its
/// rows.
fn changes_of(ctx: &ReadCtx<'_>, recalc: &Document) -> Result<Vec<InvoiceChange>> {
    let plan = share_recalc::plan_of(ctx, recalc)?;
    let mut changes: Vec<InvoiceChange> = Vec::new();
    for r in recalc.rows(RECALC_ROWS.name()) {
        let Some(invoice) = r.get_id("taxInvoice")? else {
            continue;
        };
        let (base, vat) = (r.get_amount("baseDelta")?, r.get_amount("vatDelta")?);
        if vat.is_zero() && base.is_zero() {
            continue;
        }
        let increase = vat.is_positive() || (vat.is_zero() && base.is_positive());
        let rate = r.text_at(ShareRecalcRow::F.vat_rate)?;
        let change = RateChange {
            purchases: purchases_of(&plan, invoice, &rate, base, vat, increase),
            rate,
            base: base.abs(),
            vat: vat.abs(),
        };
        let known = changes
            .iter_mut()
            .find(|c| c.invoice == invoice && c.increase == increase);
        match known {
            Some(c) => c.by_rate.push(change),
            None => changes.push(InvoiceChange {
                invoice,
                increase,
                by_rate: vec![change],
            }),
        }
    }
    Ok(changes)
}

/// The change of each purchase in a recalculation row (`row` of the invoice `invoice` at `rate`,
/// with signed `base` and `vat`) as the recalculation computes it now, when the changes add up to
/// the row and all go the way of the adjustment; otherwise none.
fn purchases_of(
    plan: &share_recalc::Plan,
    invoice: Id,
    rate: &str,
    base: Amount,
    vat: Amount,
    increase: bool,
) -> Vec<(Id, Amount, Amount)> {
    let Some(row) = plan
        .rows
        .iter()
        .find(|r| r.tax_invoice == invoice && r.rate == rate)
    else {
        return Vec::new();
    };
    let same_way = |a: Amount| a.is_zero() || a.is_positive() == increase;
    if row.base_delta() != base
        || row.vat_delta() != vat
        || !row
            .purchases
            .iter()
            .all(|p| same_way(p.base_delta) && same_way(p.vat_delta))
    {
        return Vec::new();
    }
    row.purchases
        .iter()
        .filter(|p| !(p.base_delta.is_zero() && p.vat_delta.is_zero()))
        .map(|p| (p.credit_document, p.base_delta.abs(), p.vat_delta.abs()))
        .collect()
}

impl Generator<'_, '_> {
    /// Puts the change of each purchase (`(document of the credit, base, vat)`) on the rows of the
    /// consolidated tax invoice `own` for that purchase's tax invoice (графа 2 — «дата № номер»,
    /// [`super::special::invoice_reference`]), in the order of the invoice rows. `None` if there
    /// are no purchases, or if the rows of one of them are not found (edited) or are shared with
    /// another.
    fn rows_by_purchase(
        &self,
        rates: &VatRates,
        own: &[Template],
        purchases: &[(Id, Amount, Amount)],
    ) -> Result<Option<Vec<Row>>> {
        if purchases.is_empty() {
            return Ok(None);
        }
        let mut taken = vec![false; own.len()];
        let mut blocks: Vec<(usize, Vec<Row>)> = Vec::new();
        for (doc, base, vat) in purchases {
            let source = self.ctx.document(doc)?;
            let Some(reference) = super::special::invoice_reference(&source)? else {
                return Ok(None);
            };
            let lines: Vec<usize> = (0..own.len())
                .filter(|&i| own[i].description == reference)
                .collect();
            let Some(&first) = lines.first() else {
                return Ok(None);
            };
            if lines.iter().any(|&i| taken[i]) {
                return Ok(None);
            }
            for &i in &lines {
                taken[i] = true;
            }
            let templates = lines.iter().map(|&i| own[i].clone()).collect();
            blocks.push((
                first,
                build_rows(rates, templates, *base + *vat, *vat, false)?,
            ));
        }
        blocks.sort_by_key(|(first, _)| *first);
        Ok(Some(
            blocks.into_iter().flat_map(|(_, rows)| rows).collect(),
        ))
    }

    pub(super) fn share_recalculation(&mut self, period: Period) -> Result<()> {
        let rates = VatRates::on(&self.ctx.read(), period.last_day())?;
        let (from, to) = (period.first_day(), period.last_day());
        for recalc in share_recalc::posted_in(&self.ctx.read(), &self.org, from, to)? {
            let source = AnyDocRef(recalc.id);
            let done = share_recalc::adjustments_of(&self.ctx.read(), &self.org, &source)?;
            for change in changes_of(&self.ctx.read(), &recalc)? {
                if let Some(drawn) = change.drawn_in(&done)? {
                    self.result.skipped.push(Skipped {
                        reason: format!(
                            "Розрахунок коригування {} до зведеної ПН за перерахунком частки уже складено",
                            drawn.number
                        ),
                        source_document: recalc.id,
                        doc_id: Some(drawn.id),
                    });
                    continue;
                }
                let invoice = self.ctx.document(&change.invoice)?;
                let rows = self.recalculated_rows(&rates, &invoice, &change.by_rate)?;
                let doc = self.recalculation_draft(&recalc, &invoice, change.increase, rows)?;
                self.save(doc)?;
            }
        }
        Ok(())
    }

    /// The rows of the adjustment to `invoice`.
    fn recalculated_rows(
        &self,
        rates: &VatRates,
        invoice: &Document,
        by_rate: &[RateChange],
    ) -> Result<Vec<Row>> {
        let templates = invoice_templates(invoice)?;
        let mut rows = Vec::new();
        for c in by_rate {
            let own: Vec<Template> = templates
                .iter()
                .filter(|t| t.rate == c.rate)
                .cloned()
                .collect();
            if own.is_empty() {
                let words = "ПЗ за п. 199.1 ПКУ: перерахунок частки (п. 199.4 ПКУ)".to_string();
                let mut row = Row::new();
                doc_rows::set_taken(&mut row, InvoiceRow::F.description, words);
                set_sums(&mut row, &c.rate, c.base, c.vat);
                rows.push(row);
            } else if let Some(by_purchase) = self.rows_by_purchase(rates, &own, &c.purchases)? {
                rows.extend(by_purchase);
            } else {
                // The recalculation changes the base of the rows: every row is a group of п. 23
                // Порядку № 1307, that is, the row of the invoice with «−» and the new row with the
                // new volume and VAT.
                rows.extend(build_rows(rates, own, c.base + c.vat, c.vat, false)?);
            }
        }

        // Like the rows of the consolidated invoice, these have no quantity and no price.
        let without_quantity = by_invoices(invoice)?;
        for r in &mut rows {
            if without_quantity {
                r.unset(InvoiceRow::F.qty);
                r.unset(InvoiceRow::F.price);
            }
            doc_rows::set(r, AdjustmentRow::F.reason_code, RowReason::Consolidated1991);
        }
        Ok(rows)
    }

    fn recalculation_draft(
        &self,
        recalc: &Document,
        invoice: &Document,
        increase: bool,
        rows: Vec<Row>,
    ) -> Result<Document> {
        let h = TaxAdjustmentHeader::F;
        let mut doc = Document::new(TAX_ADJUSTMENT, self.org, recalc.date);
        doc_rows::set(&mut doc.header, h.tax_invoice, Link::new(invoice.id));
        doc_rows::set(&mut doc.header, h.kind, kind_of(increase));
        doc_rows::set(&mut doc.header, h.reason, AdjustmentReason::Other);
        if let Some(cp) = invoice.header.read(TaxInvoiceHeader::F.counterparty)? {
            doc_rows::set(&mut doc.header, h.counterparty, cp);
        }
        doc_rows::set(&mut doc.header, h.source_document, Link::new(recalc.id));
        doc.based_on = Some(invoice.id);
        let share = recalc.header.text_at(ShareRecalcHeader::F.actual_share)?;
        doc.comment = format!(
            "Перерахунок частки використання за п. 199.4 ПКУ за {} рік ({} від {}): {} ПЗ зведеної ПН {} від {}; частка оподатковуваних операцій {} %",
            chrono::Datelike::year(&recalc.date),
            recalc.number,
            ua_date(recalc.date),
            if increase {
                "збільшення"
            } else {
                "зменшення"
            },
            invoice.number,
            ua_date(invoice.date),
            share.replace('.', ",")
        );
        *doc.rows_mut(ROWS) = rows;
        Ok(doc)
    }
}
