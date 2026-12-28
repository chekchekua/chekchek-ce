//! Retail (п. 201.4 ПКУ, п. 12, 14, 17 Порядку № 1307): one tax invoice of type 11 per day for the
//! Z-reports of the day; returns of earlier days are adjusted against the invoice of their sale
//! day.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;

use super::lookup::existing_for;
use super::rows::set_sums;
use super::{Generator, Skipped};

use crate::domain::text::quoted;
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::{self as doc_rows, InvoiceRow, ROWS};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::queries::first_event::{ContractKey, Step};
use crate::model::codes::FirstEvent;
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;
use module_sdk_ledger::typed::{AnyDocRef, Link, Ref};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::supply::{LineChange, SupplyLine};

/// A day's group of Z-reports for one tax invoice of type 11.
pub(super) type RetailKey = (ContractKey, NaiveDate, String);

impl Generator<'_, '_> {
    /// Tax invoices of type 11 for the Z-reports of a group (one day): the taxed rows and, in a
    /// separate invoice, the exempt ones (п. 17 Порядку № 1307). Sources that already have a tax
    /// invoice are skipped.
    pub(super) fn retail_invoices(
        &mut self,
        key: ContractKey,
        date: NaiveDate,
        steps: &[Step],
    ) -> Result<()> {
        let fresh = self.without_day_invoice(date, steps)?;
        if fresh.is_empty() {
            return Ok(());
        }
        let mut reports = Vec::new();
        for step in &fresh {
            reports.push(self.ctx.document(&step.group.recorder)?);
        }

        let sums = DaySums::of(&fresh);
        let (exempt, taxed): (Vec<_>, Vec<_>) = self
            .day_lines(date, &reports)?
            .into_iter()
            .partition(|l| l.line.rate == VatRate::Exempt.code());
        let parts = [
            (taxed, sums.taxed_gross, sums.taxed_vat),
            (exempt, sums.exempt_gross, Amount::ZERO),
        ];

        for (lines, gross, vat) in parts {
            if !gross.is_positive() {
                continue;
            }
            if self.skip_without_quantity(date, &reports, &lines) {
                continue;
            }
            let lines = self.merged(date, lines)?;
            // The lines of the Z-reports are the lines of their postings
            // (`module_sdk_ledger::vat::daily_invoice`), so lines that do not add up to the events
            // of the day mean an inconsistency of the program. They never become an invoice
            // (posting such an invoice is rejected, `daily_totals_mismatch`).
            let rows = day_rows(&lines, &sums.by_rate, gross, vat).ok_or_else(|| {
                Error::internal(format!(
                    "товари Z-звітів за {} не збігаються з їхніми сумами й ПДВ ({} / {}): податкову накладну за щоденними підсумками не складено",
                    ua_date(date),
                    money(gross),
                    money(vat)
                ))
            })?;
            let mut invoice = day_invoice(self.org, key, date, &reports);
            *invoice.rows_mut(ROWS) = rows;
            self.save(invoice)?;
        }
        Ok(())
    }

    /// The steps whose Z-report has no tax invoice for the day `date` yet; the others are told as
    /// skipped.
    fn without_day_invoice<'s>(
        &mut self,
        date: NaiveDate,
        steps: &'s [Step],
    ) -> Result<Vec<&'s Step>> {
        let mut fresh: Vec<&Step> = Vec::new();
        for step in steps {
            let report = step.group.recorder;
            // A Z-report of a shift that crosses the end of a day books the checks of each day on
            // that day (п. 187.1 «б» ПКУ). It has a tax invoice for each day of its checks, so a
            // tax invoice for another day of the same report does not cover this one. A tax invoice
            // dated before the report is the invoice of such an earlier day.
            let report_date = self.ctx.document(&report)?.date;
            let existing: Vec<Document> =
                existing_for(self.ctx, &self.org, TAX_INVOICE, &AnyDocRef(report))?
                    .into_iter()
                    .filter(|d| d.date == date || (date >= report_date && d.date >= report_date))
                    .collect();
            if existing.is_empty() {
                fresh.push(step);
                continue;
            }

            let numbers: Vec<String> = existing.iter().map(|d| d.number.clone()).collect();
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Z-звіт уже включено до податкової накладної за щоденними підсумками {}",
                    numbers.join(", ")
                ),
                source_document: report,
                doc_id: existing.first().map(|d| d.id),
            });
        }
        Ok(fresh)
    }

    /// The lines of the day as the Z-reports give them: the goods at the price of the check less
    /// the same-day returns, with the quantity, the price without VAT and the VAT that the posting
    /// booked (`module_sdk_ledger::vat::daily_invoice`).
    fn day_lines(&self, date: NaiveDate, reports: &[Document]) -> Result<Vec<ReportLine>> {
        let mut lines = Vec::new();
        for report in reports {
            for line in super::templates::supply_lines_of(self.ctx, report)? {
                // saturate: a line without its own date takes the date of its document
                if line.change == LineChange::Supply && line.date.unwrap_or(report.date) == date {
                    lines.push(ReportLine {
                        report: report.id,
                        line,
                    });
                }
            }
        }
        Ok(lines)
    }

    /// The same goods at the same price in several Z-reports make one line.
    fn merged(&self, date: NaiveDate, lines: Vec<ReportLine>) -> Result<Vec<SupplyLine>> {
        let rates = module_sdk_ledger::vat::VatRates::on(self.ctx, date)?;
        let mut merged = merge_same_goods(lines.into_iter().map(|l| l.line).collect());
        // Distributes the VAT of each rate over the merged rows again: the VATs of the same goods
        // from several Z-reports, each within a kopeck of its amount, may add up to more than a
        // kopeck off the VAT of the merged row, and the tax invoice would then recompute that row.
        day_line_vats(&rates, &mut merged);
        Ok(merged)
    }

    /// Whether the invoice of the day cannot be drawn up because a Z-report does not tell the
    /// quantity of its goods. An invoice on the daily totals states the quantity and the price like
    /// any other (Порядок № 1307 п. 14 last paragraph, п. 16 пп. 4, 5), and nothing but the Z-report
    /// knows them, so the run names the Z-report and its rows instead of leaving графа 6 blank.
    fn skip_without_quantity(
        &mut self,
        date: NaiveDate,
        reports: &[Document],
        lines: &[ReportLine],
    ) -> bool {
        let mut skipped = false;
        for report in reports {
            let rows: Vec<String> = lines
                .iter()
                .filter(|l| l.report == report.id && !l.line.qty.is_positive())
                .map(|l| {
                    format!(
                        "рядок {} на {} — без кількості",
                        quoted(&l.line.description),
                        money(l.line.weight.round(Rounding::Kopeck))
                    )
                })
                .collect();
            let missing = if !rows.is_empty() {
                rows.join("; ")
            } else if lines.is_empty() {
                "немає рядків товарів".to_string()
            } else {
                continue;
            };
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Податкову накладну за щоденними підсумками {} не складено. Z-звіт {}: {missing}. Кількість і ціна в накладній обов'язкові (п. 16 Порядку № 1307, графи 6, 7): впишіть кількість у Z-звіт і сформуйте накладну ще раз",
                    ua_date(date),
                    report.number
                ),
                source_document: report.id,
                doc_id: None,
            });
            skipped = true;
        }
        skipped
    }
}

/// A line of the day with the Z-report that gives it.
struct ReportLine {
    report: Id,
    line: SupplyLine,
}

/// The increase of the first event of a day: its exempt and its taxed part, the taxed part by rate
/// (the sales less the same-day returns of each rate).
struct DaySums {
    exempt_gross: Amount,
    taxed_gross: Amount,
    taxed_vat: Amount,
    /// The rate, the amount with VAT, the VAT.
    by_rate: Vec<(&'static str, Amount, Amount)>,
}

impl DaySums {
    fn of(steps: &[&Step]) -> DaySums {
        let exempt_code = VatRate::Exempt.code();
        let mut sums = DaySums {
            exempt_gross: Amount::ZERO,
            taxed_gross: Amount::ZERO,
            taxed_vat: Amount::ZERO,
            by_rate: Vec::new(),
        };
        for step in steps {
            let (exempt, taxed): (Vec<_>, Vec<_>) = step
                .delta_by_rate()
                .into_iter()
                .partition(|(rate, _, _)| *rate == exempt_code);
            let exempt_gross: Amount = exempt.iter().map(|(_, gross, _)| *gross).sum();
            sums.exempt_gross += exempt_gross;
            sums.taxed_gross += step.delta() - exempt_gross;
            sums.taxed_vat += step.delta_vat();

            for (rate, gross, vat) in taxed {
                match sums.by_rate.iter_mut().find(|(r, _, _)| *r == rate) {
                    Some(of_rate) => {
                        of_rate.1 += gross;
                        of_rate.2 += vat;
                    }
                    None => sums.by_rate.push((rate, gross, vat)),
                }
            }
        }
        sums
    }
}

/// Merges the lines of the same goods at the same price without VAT.
fn merge_same_goods(lines: Vec<SupplyLine>) -> Vec<SupplyLine> {
    let mut merged: Vec<SupplyLine> = Vec::new();
    for l in lines {
        let same = merged.iter_mut().find(|m| {
            m.item == l.item
                && m.description == l.description
                && m.code == l.code
                && m.rate == l.rate
                && m.net_price == l.net_price
                && m.net_price.is_some()
        });
        match same {
            Some(m) => {
                m.qty += l.qty;
                m.weight += l.weight;
                m.vat = m.vat.zip(l.vat).map(|(a, b)| a + b);
            }
            None => merged.push(l),
        }
    }
    merged
}

/// The tax invoice of type 11 of the day `date` for the Z-reports `reports`, without rows.
fn day_invoice(org: Id, key: ContractKey, date: NaiveDate, reports: &[Document]) -> Document {
    let h = TaxInvoiceHeader::F;
    let mut doc = Document::new(TAX_INVOICE, org, date);
    if let Some(cp) = key.counterparty {
        doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
    }
    if let Some(c) = key.contract {
        doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
    }
    doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Shipment);
    doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::DailyTotals);
    if let Some(first) = reports.first() {
        doc_rows::set(&mut doc.header, h.source_document, Link::new(first.id));
    }
    doc_rows::set(
        &mut doc.header,
        h.source_documents,
        reports.iter().map(|d| Link::new(d.id)).collect(),
    );

    // Makes the invoice «на підставі» a Z-report of the day. For the checks of an earlier day in a
    // Z-report of a night shift, the invoice is not «на підставі» that report, which is dated later
    // than its first event of that day (a base document is bound to its date); the invoice keeps
    // only the source documents.
    doc.based_on = reports.iter().find(|d| d.date <= date).map(|d| d.id);
    let numbers: Vec<&str> = reports.iter().map(|d| d.number.as_str()).collect();
    doc.comment = format!(
        "Складено за щоденними підсумками операцій {} (п. 201.4 ПКУ): {}",
        ua_date(date),
        numbers.join(", ")
    );
    doc
}

/// Distributes the VAT of every rate over the lines of a day with
/// `module_sdk_ledger::vat::daily_invoice::line_vats`, the rule for the lines of one Z-report,
/// keeping the VAT of the rate that the Z-reports booked. A rate whose lines do not all state their
/// VAT is left as it is ([`day_rows`] then rejects the lines).
fn day_line_vats(rates: &module_sdk_ledger::vat::VatRates, lines: &mut [SupplyLine]) {
    let mut codes: Vec<String> = lines.iter().map(|l| l.rate.clone()).collect();
    codes.sort();
    codes.dedup();
    for code in codes {
        let Some(rate) = VatRate::parse(&code) else {
            continue;
        };
        let idx: Vec<usize> = (0..lines.len())
            .filter(|&i| lines[i].rate == code)
            .collect();
        let Some(vat) = idx.iter().map(|&i| lines[i].vat).sum::<Option<Amount>>() else {
            continue;
        };
        let grosses: Vec<Amount> = idx
            .iter()
            .map(|&i| lines[i].weight.round(Rounding::Kopeck))
            .collect();
        let vats = module_sdk_ledger::vat::daily_invoice::line_vats(rates, rate, &grosses, vat);
        for (i, v) in idx.into_iter().zip(vats) {
            lines[i].vat = Some(v);
        }
    }
}

/// Builds the rows of a day's tax invoice straight from the lines of its Z-reports (п. 201.4 ПКУ;
/// Порядок № 1307 п. 14, 16): every line with its quantity, its price without VAT, its amount and
/// its VAT, provided the lines state their VAT and add up to the events of the day for every rate.
/// Returns `None` otherwise.
fn day_rows(
    lines: &[SupplyLine],
    by_rate: &[(&'static str, Amount, Amount)],
    gross: Amount,
    vat: Amount,
) -> Option<Vec<Row>> {
    let sums = |rate: Option<&str>| -> Option<(Amount, Amount)> {
        let mut g = Amount::ZERO;
        let mut v = Amount::ZERO;
        for l in lines.iter().filter(|l| rate.is_none_or(|r| l.rate == r)) {
            g += l.weight.round(Rounding::Kopeck);
            v += l.vat?;
        }
        Some((g, v))
    };
    if sums(None)? != (gross, vat) {
        return None;
    }
    for (rate, g, v) in by_rate {
        if lines.iter().any(|l| l.rate == *rate) && sums(Some(rate))? != (*g, *v) {
            return None;
        }
    }
    let f = InvoiceRow::F;
    let mut rows = Vec::new();
    for l in lines {
        let line_vat = l.vat?;
        let mut row = Row::new();
        if let Some(i) = l.item {
            doc_rows::set(&mut row, f.item, Ref::new(i));
        }
        doc_rows::set_taken(&mut row, f.description, l.description.clone());
        doc_rows::set_taken(&mut row, f.uktzed, l.code.clone());
        if let Some(u) = l.unit {
            doc_rows::set_taken(&mut row, f.unit, Ref::new(u));
        }
        if l.qty.is_positive() {
            doc_rows::set(&mut row, f.qty, doc_rows::InvoiceQty::of_qty(l.qty));
            // The price in графа 7 is the one that gives the volume of the line (графа 10 is never
            // changed to match the product): 5 000 шт на 83 333,33 gives 16,666666, not 20,00 / 1,2
            // = 16,6667.
            let qty = doc_rows::InvoiceQty::of_qty(l.qty);
            let net = l.weight.round(Rounding::Kopeck) - line_vat;
            if let Some(p) =
                doc_rows::unit_price(net, qty, l.net_price.map(doc_rows::InvoicePrice::of_price))
            {
                doc_rows::set(&mut row, f.price, p);
            }
        }
        set_sums(
            &mut row,
            &l.rate,
            l.weight.round(Rounding::Kopeck) - line_vat,
            line_vat,
        );
        rows.push(row);
    }
    Some(rows)
}
