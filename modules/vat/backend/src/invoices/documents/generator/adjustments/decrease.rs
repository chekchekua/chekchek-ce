//! The decreasing adjustments of a step that lowered the first-event cover of a contract: the
//! decrease is distributed over the tax invoices of the contract, and every adjustment gets its
//! rows from the document of the decrease or from the invoice it corrects.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::super::Skipped;
use super::super::lookup::{
    contract_name, daily_drafts, invoices_for_decrease, kept, sale_of, source_of, sources_of,
    total_of,
};
use super::super::rows::{
    Plan, finish_rows, finish_rows_share, plan_rows, reconcile_plans, set_sums,
};
use super::super::templates::{
    Template, invoice_templates, supply_lines_of_change, supply_templates, templates_of,
};
use super::adjustment_header;
use super::goods::{Goods, TakeBy, Unplaced, Wanted};
use crate::invoices::documents::common::open_amount_without;
use crate::invoices::documents::rows::{
    self as doc_rows, InvoicePrice, InvoiceRow, ROWS, price_times, row_amount, row_qty, unit_price,
};
use crate::invoices::documents::tax_adjustment::groups::current_lines_without;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, contract_currency};
use crate::invoices::queries::first_event::{ContractKey, EventKind, Step};
use crate::model::codes::{AdjustmentKind, AdjustmentReason, FirstEvent};
use crate::model::rates::{money, ua_date, vat_in_gross, vat_on};
use crate::model::sources::is_retail_report;

/// The decreasing adjustments of a step that lowered the first-event cover of a contract (a return,
/// a refund, a decrease of the price or of the volume after the supply), distributed over the tax
/// invoices of the contract as `vat.taxInvoice.generate` does. They are not saved. The
/// distribution is made as if the adjustments `drawn` (those already drawn up for the step) did not
/// exist, so that it is the same before and after them. `drafts` are the tax invoices of the same
/// generator run. Creating an adjustment «на підставі» a tax invoice picks the one for that
/// invoice.
pub(super) fn adjustment_drafts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: ContractKey,
    step: &Step,
    drafts: &[Id],
    drawn: &[Id],
) -> Result<(Vec<Document>, Vec<Skipped>)> {
    let decrease = Decrease {
        ctx,
        org,
        key,
        step,
        drawn,
        source: ctx.document(&step.group.recorder)?,
        reason: decrease_reason(step),
        amount: -step.delta(),
        foreign: contract_currency(ctx, key.contract)? != module_sdk_ledger::fx::UAH,
    };
    let source = decrease.source_rows()?;
    let cover = decrease.distribute(&source, drafts)?;
    let undistributed = if cover.unplaced.is_empty() {
        cover.left
    } else {
        Amount::ZERO
    };
    let mut skipped = decrease.unplaced(&cover)?;
    let mut out = Vec::new();
    for (invoice, rows) in decrease.adjustment_rows(&source, cover)? {
        out.push(decrease.adjustment(&invoice, rows)?);
    }

    if undistributed.is_positive() {
        skipped.push(Skipped {
            reason: format!(
                "Зменшення першої події на {} за {} не розподілено: немає проведених податкових накладних із незакоригованим залишком",
                money(undistributed),
                contract_name(ctx, key)?
            ),
            source_document: decrease.source.id,
            doc_id: None,
        });
    }
    Ok((out, skipped))
}

/// The «Причина коригування» of a decrease of the first event: a return of goods (103); a change of
/// the price (101) or of the volume of services (102) agreed after the supply, which «Коригування
/// реалізації» names in `attrs.adjustmentReason` of its events; otherwise a refund of an advance
/// (103). The reason codes for adjustments are the ДПС directory of conventional codes (п. 23
/// Порядку № 1307: ДПС sets the conventional codes, графа 2.1 of розділу Б of the РК): 101 «Зміна
/// ціни», 102 «Зміна кількості», 103 «Повернення товару або авансових платежів».
fn decrease_reason(step: &Step) -> AdjustmentReason {
    let returns: Vec<_> = step
        .group
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Return)
        .collect();
    if returns.is_empty() {
        return AdjustmentReason::AdvanceRefund;
    }
    for reason in [AdjustmentReason::Price, AdjustmentReason::Qty] {
        if returns
            .iter()
            .all(|e| e.adjustment_reason == Some(reason.code()))
        {
            return reason;
        }
    }
    AdjustmentReason::Return
}

/// A decrease of the first event of a contract and the document it comes from.
struct Decrease<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    org: &'a Id,
    key: ContractKey,
    step: &'a Step,
    /// The adjustments already drawn up for the step.
    drawn: &'a [Id],
    source: Document,
    reason: AdjustmentReason,
    /// The decrease with VAT.
    amount: Amount,
    /// The contract is in a foreign currency.
    foreign: bool,
}

/// The tax invoices a decrease is distributed over.
struct Cover {
    invoices: Vec<InvoiceShare>,
    /// The part of the decrease that no invoice took.
    left: Amount,
    /// The decrease of the price is split over the invoices of one sale ([`Decrease::price_split`]).
    split: bool,
    /// The goods that no invoice holds.
    unplaced: Vec<Unplaced>,
}

/// A tax invoice with its amount not yet adjusted and the part of the decrease it takes, both with
/// VAT.
struct InvoiceShare {
    invoice: Document,
    open: Amount,
    taken: Amount,
    /// The rows of the decrease it takes; empty when it takes a part of the amount only.
    rows: Vec<Template>,
}

impl InvoiceShare {
    /// Takes up to `want` within the amount left; returns what was taken.
    fn take(&mut self, want: Amount) -> Amount {
        let part = want.min_of(self.open - self.taken).max_of(Amount::ZERO);
        self.taken += part;
        part
    }
}

impl Cover {
    /// Takes up to `want` from the invoices that `of` picks, in their order.
    fn take(&mut self, want: Amount, of: impl Fn(&Document) -> bool) {
        let mut want = want.min_of(self.left);
        for share in self.invoices.iter_mut().filter(|s| of(&s.invoice)) {
            if !want.is_positive() {
                break;
            }
            let part = share.take(want);
            want -= part;
            self.left -= part;
        }
    }
}

/// The rows of the source of a decrease and the rates they are counted at.
struct SourceRows {
    rates: VatRates,
    /// The rows of the document of the decrease; empty for a refund.
    own: Vec<Template>,
    /// The source is a Z-report.
    retail: bool,
}

impl Decrease<'_> {
    fn distribute(&self, source: &SourceRows, drafts: &[Id]) -> Result<Cover> {
        let mut drafts = drafts.to_vec();
        // The returns of an earlier day (retail, `attrs.saleDate`).
        let mut by_day: BTreeMap<NaiveDate, Amount> = BTreeMap::new();
        for e in &self.step.group.events {
            if let (EventKind::Return, Some(day)) = (e.kind, e.sale_date) {
                drafts.extend(daily_drafts(self.ctx, self.org, day)?);
                *by_day.entry(day).or_default() += e.gross.abs();
            }
        }
        let mut cover = Cover {
            invoices: Vec::new(),
            left: self.amount,
            split: false,
            unplaced: Vec::new(),
        };
        let date = self.step.group.moment.date;
        for invoice in
            invoices_for_decrease(self.ctx, self.org, self.key, &self.source, date, &drafts)?
        {
            let open = open_amount_without(self.ctx, &invoice, self.drawn)?.max_of(Amount::ZERO);
            cover.invoices.push(InvoiceShare {
                invoice,
                open,
                taken: Amount::ZERO,
                rows: Vec::new(),
            });
        }

        if source.retail {
            self.own_store_first(&by_day, &mut cover)?;
        }

        // A price change of a sale partly covered by an advance (provisional): every tax invoice of
        // the sale, the advance one and the remainder one, has its rows at the old price, so each
        // is adjusted by its share (п. 192.1 ПКУ; п. 23 Порядку № 1307 — коригується рядок ПН,
        // показники якого змінилися).
        if self.reason == AdjustmentReason::Price {
            self.price_split(&mut cover)?;
        }
        if !cover.split && !source.own.is_empty() && !cover.invoices.is_empty() {
            self.take_goods(source, &by_day, &mut cover)?;
            return Ok(cover);
        }
        // A return of an earlier day goes to the invoice of that day.
        for (day, returned) in by_day {
            cover.take(returned, |invoice| invoice.date == day);
        }
        if !cover.split {
            cover.take(self.amount, |_| true);
        }
        Ok(cover)
    }

    /// Puts the invoices of the store that took the goods back before those of the other stores: a
    /// day of a chain may have an invoice for every store or Z-report, and all of them may state the
    /// goods.
    fn own_store_first(
        &self,
        by_day: &BTreeMap<NaiveDate, Amount>,
        cover: &mut Cover,
    ) -> Result<()> {
        // The field is of the module of the Z-report: its values are compared, not read.
        let store = self.source.header.get("store");
        let of_day = |s: &InvoiceShare| by_day.contains_key(&s.invoice.date);
        if store.is_none_or(Value::is_null)
            || cover.invoices.iter().filter(|s| of_day(s)).count() < 2
        {
            return Ok(());
        }
        let (mut own, mut other) = (Vec::new(), Vec::new());
        for share in std::mem::take(&mut cover.invoices) {
            let mut same = false;
            if of_day(&share) {
                for report in sources_of(&share.invoice)? {
                    let report = self.ctx.document_opt(&report)?;
                    same |= match report {
                        Some(report) => report.header.get("store") == store,
                        None => false,
                    };
                }
            }
            if same {
                own.push(share)
            } else {
                other.push(share)
            }
        }
        own.append(&mut other);
        cover.invoices = own;
        Ok(())
    }

    /// Gives every row of the decrease to the tax invoices that hold its goods, in the order of
    /// [`invoices_for_decrease`], those of the day of the sale first. Goods returned to a shop are
    /// taken from the invoices of the day of their sale only: an invoice on the daily totals states
    /// the supplies of its day (п. 201.4 ПКУ).
    fn take_goods(
        &self,
        source: &SourceRows,
        by_day: &BTreeMap<NaiveDate, Amount>,
        cover: &mut Cover,
    ) -> Result<()> {
        let weights: Vec<_> = source.own.iter().map(|t| t.weight.decimal()).collect();
        let shares =
            Amount::allocate(self.amount, &weights).map_err(|e| Error::internal(e.to_string()))?;
        let share = if self.is_whole() || self.returned() < self.amount {
            Exact::from(Qty::from_int(1))
        } else {
            Exact::new(self.amount.decimal() / self.returned().decimal())
        };
        let by = if self.reason == AdjustmentReason::Price {
            TakeBy::Price
        } else if self.foreign {
            TakeBy::Quantity
        } else {
            TakeBy::Goods
        };
        // The rows of an invoice are read only when a row of the decrease comes to it.
        let mut held: Vec<Option<Goods>> = cover.invoices.iter().map(|_| None).collect();

        for (template, gross) in source.own.iter().zip(shares) {
            let mut wanted = Wanted::new(template.clone(), gross, share, by);
            let of_day = |day: NaiveDate| match wanted.day() {
                Some(sold) => sold == day,
                None => by_day.contains_key(&day),
            };
            let (first, rest): (Vec<usize>, Vec<usize>) =
                (0..held.len()).partition(|&i| of_day(cover.invoices[i].invoice.date));
            let rest = if source.retail { Vec::new() } else { rest };
            for i in first.into_iter().chain(rest) {
                let of_invoice = &mut cover.invoices[i];
                let open = of_invoice.open - of_invoice.taken;
                if wanted.is_done() || !open.is_positive() {
                    continue;
                }
                let goods = match held[i].take() {
                    Some(goods) => goods,
                    None => Goods::of(self.ctx, &of_invoice.invoice, self.drawn)?,
                };
                let rows = wanted.take(held[i].insert(goods), open);
                for row in rows {
                    let taken = row.weight.round(Rounding::Kopeck);
                    of_invoice.taken += taken;
                    cover.left -= taken;
                    of_invoice.rows.push(row);
                }
            }
            cover.unplaced.extend(wanted.left());
        }
        if cover.unplaced.is_empty() {
            // Under a contract in a foreign currency, what is left is the change of the rate.
            cover.left = Amount::ZERO;
        }
        // A row free of charge is stated with the other rows of its document.
        if let Some(first) = cover.invoices.iter_mut().find(|i| !i.rows.is_empty()) {
            let free = source.own.iter().filter(|t| t.free);
            first.rows.extend(free.cloned());
        }
        Ok(())
    }

    /// Names the goods of the decrease that no tax invoice holds.
    fn unplaced(&self, cover: &Cover) -> Result<Vec<Skipped>> {
        let mut out = Vec::new();
        for Unplaced { template, gross } in &cover.unplaced {
            let rate = match VatRate::parse(&template.rate) {
                Some(rate) => rate.label().to_string(),
                None => template.rate.clone(),
            };
            let day = match template.day {
                Some(day) => format!(" за день продажу {}", ua_date(day)),
                None => String::new(),
            };
            out.push(Skipped {
                reason: format!(
                    "Розрахунок коригування на «{}» (ПДВ: {rate}) на {} не складено: серед податкових накладних за {}{day} немає такої, у якій є цей товар чи послуга з тією самою ставкою і лишилося що зменшувати. РК складають до тієї ПН, показники якої коригують (п. 192.1 ПКУ, п. 21–23 Порядку № 1307): складіть і проведіть ПН на це постачання або виправте її рядки, потім сформуйте РК ще раз",
                    template.description,
                    money(*gross),
                    contract_name(self.ctx, self.key)?
                ),
                source_document: self.source.id,
                doc_id: None,
            });
        }
        Ok(out)
    }

    /// Splits a price decrease of a sale over the tax invoices of that sale. The invoices issued for
    /// the sale itself (the remainder above the advance) take the share of the sale they cover,
    /// `D × R / G` (`R` is their totals, `G` the sale with VAT). The advance invoices of the contract
    /// (first event: payment) dated no later than the sale take the rest, each within its open amount.
    /// Example: an advance of 48 000,00 (ПН № 1), a supply of 96 000,00, ПН № 2 for the remaining
    /// 48 000,00; the price goes 40,00 → 38,00, a decrease of 4 800,00 → 2 400,00 (2 000,00 / 400,00)
    /// for each ПН. Takes nothing if the sale has no advance part (or is in a foreign currency); the
    /// usual order then applies.
    fn price_split(&self, cover: &mut Cover) -> Result<()> {
        let Some(sale) = sale_of(&self.source)? else {
            return Ok(());
        };
        let mut of_sale: Vec<Id> = Vec::new();
        let mut related = Amount::ZERO;
        for InvoiceShare { invoice, .. } in &cover.invoices {
            if source_of(invoice)? == Some(sale) || invoice.based_on == Some(sale) {
                of_sale.push(invoice.id);
                related += total_of(invoice)?;
            }
        }
        let Some(sale) = self.ctx.document_opt(&sale)? else {
            return Ok(());
        };
        let label = self
            .ctx
            .app()
            .doc_field_label(&sale.doc_type, None, "currency");
        let currency = sale.header.text_of("currency", &label)?;
        if !(currency.is_empty() || currency == module_sdk_ledger::info::UAH) {
            return Ok(());
        }

        // Takes the sale with VAT. The part above the sale's own invoices was covered by the
        // advance invoices of the contract dated no later than the sale.
        let gross = module_sdk_ledger::vat::supply::SupplyTotalsView::of(&sale)?.total;
        let mut advances: Vec<Id> = Vec::new();
        let mut advance_open = Amount::ZERO;
        for InvoiceShare { invoice, open, .. } in &cover.invoices {
            if !of_sale.contains(&invoice.id)
                && invoice.header.read(TaxInvoiceHeader::F.first_event)?
                    == Some(FirstEvent::Payment)
                && invoice.date <= sale.date
            {
                advances.push(invoice.id);
                advance_open += *open;
            }
        }
        if !related.is_positive() || !advance_open.is_positive() || gross <= related {
            return Ok(());
        }
        let to_sale = Amount::new(self.amount.decimal() * related.decimal() / gross.decimal());
        cover.split = true;
        cover.take(to_sale, |invoice| of_sale.contains(&invoice.id));
        cover.take(self.amount - to_sale, |invoice| {
            advances.contains(&invoice.id)
        });
        Ok(())
    }

    /// The rows of the adjustment of every tax invoice that takes a part of the decrease. The VAT
    /// of the decrease is reconciled over the rows of all adjustments together.
    fn adjustment_rows(
        &self,
        source: &SourceRows,
        cover: Cover,
    ) -> Result<Vec<(Document, Vec<Row>)>> {
        let split = cover.split;
        let by_goods = cover.invoices.iter().any(|s| !s.rows.is_empty());
        let mut chunks: Vec<(Document, Amount)> = Vec::new();
        let mut goods: Vec<Vec<Template>> = Vec::new();
        for s in cover.invoices {
            if s.taken.is_positive() {
                chunks.push((s.invoice, s.taken));
                goods.push(s.rows);
            }
        }
        let mut plans: Vec<Plan> = Vec::new();
        let mut shares: Vec<Option<Exact>> = Vec::new();
        for ((invoice, chunk), goods) in chunks.iter().zip(goods) {
            let (templates, share) = if split {
                self.split_templates(source, invoice, *chunk)?
            } else if by_goods {
                (goods, None)
            } else {
                (self.templates_for(source, invoice)?, None)
            };
            shares.push(share);
            plans.push(plan_rows(&source.rates, templates, *chunk)?);
        }
        let covered: Amount = chunks.iter().map(|(_, chunk)| *chunk).sum();
        let vat = self.vat_of(source, &plans, covered);
        reconcile_plans(&source.rates, &mut plans, vat);

        // A return of goods shows the change of the quantity and the price (графи 7–8 of the РК,
        // Порядок № 1307); a change of the price shows the change of the price and the quantity
        // (графи 9–10). Quantities are kept when the rows are the source's own and the document
        // lowers the first event by its whole amount.
        let keep_qty =
            self.reason != AdjustmentReason::AdvanceRefund && by_goods && self.is_whole();
        let mut out = Vec::new();
        for (((invoice, _), plan), share) in chunks.into_iter().zip(plans).zip(shares) {
            let mut rows = if split {
                finish_rows_share(plan, share.map(Exact::decimal))
            } else {
                finish_rows(plan, keep_qty)
            };
            self.match_invoice_rows(source, &invoice, &mut rows)?;
            out.push((invoice, rows));
        }
        Ok(out)
    }

    /// The source rows of a decrease carry no unit codes into the adjustment, because a changed
    /// sale names the units that stayed, not those that went. The accountant states the codes of
    /// the adjusted units, otherwise the adjustment warns.
    fn source_rows(&self) -> Result<SourceRows> {
        let rates = VatRates::on(self.ctx, self.step.group.moment.date)?;
        let standard = rates.standard()?;
        let app = self.ctx.app();
        let retail = is_retail_report(app, &self.source.doc_type);
        let own = if retail {
            // The goods returned on the day of their sale are in the invoice of that day.
            supply_lines_of_change(self.ctx, app, &self.source)?
        } else {
            // Takes the lines that the source's module gives: for a price change, only the rows
            // that changed, each by its change.
            match supply_templates(self.ctx, app, &self.source)? {
                Some(lines) => lines,
                None => templates_of(self.ctx, &self.source, standard.code())?,
            }
        };
        Ok(SourceRows { rates, own, retail })
    }

    /// The rows of an adjustment of a split, with the share of the source rows' quantity that it
    /// covers. An invoice without the goods of the source (an advance invoice with a generic row)
    /// is adjusted by its own rows.
    fn split_templates(
        &self,
        source: &SourceRows,
        invoice: &Document,
        chunk: Amount,
    ) -> Result<(Vec<Template>, Option<Exact>)> {
        let current = current_templates(self.ctx, invoice, self.drawn)?;
        let own_fits = source
            .own
            .iter()
            .any(|t| t.item.is_some() && current.iter().any(|c| c.item == t.item));
        Ok(if own_fits {
            let share = Exact::new(chunk.decimal() / self.amount.decimal());
            (source.own.clone(), Some(share))
        } else {
            (current, None)
        })
    }

    /// The rows of an adjustment that takes a part of the amount: the rows of the source, else those
    /// of the invoice.
    fn templates_for(&self, source: &SourceRows, invoice: &Document) -> Result<Vec<Template>> {
        if source.own.is_empty() {
            current_templates(self.ctx, invoice, self.drawn)
        } else {
            Ok(source.own.clone())
        }
    }

    /// The VAT of the part of the decrease that the invoices cover.
    fn vat_of(&self, source: &SourceRows, plans: &[Plan], covered: Amount) -> Amount {
        // A refund of an advance carries no rates, so the decrease takes the rows and rates of the
        // invoices it corrects (п. 192.1 ПКУ), with VAT computed from the gross of each rate. So does
        // a part of the decrease.
        if (source.own.is_empty() && !source.retail) || covered != self.amount {
            let mut by_rate: BTreeMap<&str, Amount> = BTreeMap::new();
            for plan in plans {
                for (t, share) in plan.templates.iter().zip(&plan.shares) {
                    *by_rate.entry(t.rate.as_str()).or_default() += *share;
                }
            }
            return by_rate
                .into_iter()
                .map(|(rate, gross)| vat_in_gross(&source.rates, gross, rate))
                .sum();
        }
        self.step.delta_vat()
    }

    /// The step lowers the first event by the whole document. Goods returned at a higher rate than
    /// they were supplied at would take the shipments below zero, and the cover stops there: the
    /// whole quantity is returned all the same.
    fn is_whole(&self) -> bool {
        self.returned() == self.amount || (self.foreign && self.step.shipments.is_negative())
    }

    /// The goods returned by the step, with VAT.
    fn returned(&self) -> Amount {
        let events = self.step.group.events.iter();
        -events
            .filter(|e| e.kind == EventKind::Return)
            .map(|e| e.gross)
            .sum::<Amount>()
    }

    /// Matches the rows to those of the tax invoice being adjusted (п. 23 Порядку № 1307): a price
    /// change takes the quantity of its row; a return takes the price of its row, and the exchange
    /// rate of the return date changes only the revenue.
    fn match_invoice_rows(
        &self,
        source: &SourceRows,
        invoice: &Document,
        rows: &mut [Row],
    ) -> Result<()> {
        match self.reason {
            AdjustmentReason::Price => {
                let lines = current_lines_without(self.ctx, invoice, self.drawn)?;
                quantities_of_invoice(&lines, &source.own, rows)
            }
            // Under a contract in a foreign currency, the tax invoice states the hryvnias at the
            // rate of its first event and the return those at the rate of the return date, so the
            // rows take the price of the tax invoice. With a hryvnia contract, the price of the tax
            // invoice row is the price of the sale itself (exact, up to 12 decimals).
            AdjustmentReason::Return | AdjustmentReason::Qty => {
                if !source.own.is_empty() && self.foreign {
                    let lines = current_lines_without(self.ctx, invoice, self.drawn)?;
                    at_invoice_prices(&lines, &source.rates, rows)?;
                }
                Ok(())
            }
            // A refund of an advance and the corrections keep the rows the share gave.
            AdjustmentReason::AdvanceRefund
            | AdjustmentReason::Nomenclature
            | AdjustmentReason::Error
            | AdjustmentReason::HeaderError
            | AdjustmentReason::ExportBeforeDeclaration
            | AdjustmentReason::ExportToDeclaration
            | AdjustmentReason::ExportZeroRate
            | AdjustmentReason::Other => Ok(()),
        }
    }

    fn adjustment(&self, invoice: &Document, rows: Vec<Row>) -> Result<Document> {
        let source = self.source.id;
        let mut doc = Document::new(TAX_ADJUSTMENT, *self.org, self.step.group.moment.date);
        adjustment_header(
            &mut doc,
            invoice,
            AdjustmentKind::Decrease,
            self.reason,
            self.key,
            source,
        );
        doc.based_on = Some(invoice.id);
        doc.comment = format!(
            "Сформовано за документом {} (ПН {} від {})",
            self.ctx.repr(&source.to_string())?,
            invoice.number,
            ua_date(invoice.date)
        );
        *doc.rows_mut(ROWS) = rows;
        Ok(doc)
    }
}

/// Row templates of a tax invoice in its current state: its rows after the correction groups of its
/// adjustments (п. 23 Порядку № 1307: a later adjustment corrects the new rows).
fn current_templates(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
    without: &[Id],
) -> Result<Vec<Template>> {
    let lines = current_lines_without(ctx, invoice, without)?;
    let mut now = invoice.clone();
    *now.rows_mut(ROWS) = lines;
    invoice_templates(&now)
}

/// A change of the price corrects the price of the row of the tax invoice at its quantity
/// (графи 9–10 of the РК, п. 23 Порядку № 1307: the row being corrected with «−» and the new row
/// at the new price, the same quantity): the quantity of a row of an adjustment of a split
///  is the quantity of the current row of its invoice, not the share of the quantity of
/// the sale rounded again (333,335 in the РК against 333,3333 in the ПН). The
/// price is the change of the unit price the document of the change states (`own` — its rows), when
/// the new price gives the new volume of the row of the invoice: 0,125 кг × (218,37 − 18,34) =
/// 25,00, though 0,125 × 18,34 = 2,29 and the volumes differ by 27,30 − 25,00 = 2,30. Else the
/// price that gives the amount of the row to the kopeck;
/// otherwise the row keeps what the share gave.
///
/// `lines` are the current rows of the invoice.
fn quantities_of_invoice(lines: &[Row], own: &[Template], rows: &mut [Row]) -> Result<()> {
    for row in rows.iter_mut() {
        let f = InvoiceRow::F;
        let Some(item) = row.read(f.item)? else {
            continue;
        };
        let Some(line) = kept(lines.iter(), |l| Ok(l.read(f.item)? == Some(item)))?
            .into_iter()
            .next()
        else {
            continue;
        };
        let qty = row_qty(line)?;
        let amount = row_amount(row)?;
        let mut stated = own
            .iter()
            .filter(|t| t.item == Some(item.id()))
            .map(|t| t.net_price.map(|p| InvoicePrice::of(p.decimal())));
        // Two rows of the goods of the document of the change — which of them this one is of is not
        // known.
        let stated = match (stated.next().flatten(), stated.next()) {
            (Some(change), None) if change.is_positive() => Some(change),
            _ => None,
        };
        let of_row = row.read(f.price)?.filter(|p| p.is_positive());
        let hint = stated.or(of_row);
        // The decrease of the price from the current row of the invoice to the new one.
        let agreed = match (line.read(f.price)?, line.read(f.amount)?, stated) {
            (Some(before), Some(volume), Some(change)) => {
                let after = before.value() - change.value();
                (before.value() > change.value()
                    && Amount::new(after * qty.value()) == volume.amount() - amount)
                    .then_some(change)
            }
            _ => None,
        };
        if let Some(price) = agreed.or_else(|| unit_price(amount, qty, hint)) {
            doc_rows::set(row, f.qty, qty);
            doc_rows::set(row, f.price, price);
        }
    }
    Ok(())
}

/// A return corrects the tax invoice rows at their price (п. 23 Порядку № 1307: the tax invoice row
/// with «−» in every column, and the new row). The returned quantity is taken at the price of the
/// tax invoice row for the same goods; its amount is `quantity × price`, and the VAT is computed
/// from the amount at the rate (e.g. 200 кг × 316,8672 = 63 373,44 for an export invoiced at the
/// rate of the customs declaration, not at the 317,5315 given by the rate of the return date). A
/// row with goods that the tax invoice does not have keeps what the share gave.
///
/// `lines` are the current rows of the invoice.
fn at_invoice_prices(lines: &[Row], rates: &VatRates, rows: &mut [Row]) -> Result<()> {
    let f = InvoiceRow::F;
    for row in rows.iter_mut() {
        let (Some(item), Some(qty)) = (row.read(f.item)?, row.read(f.qty)?) else {
            continue;
        };
        let mut found = None;
        for l in lines {
            if l.read(f.item)? == Some(item) {
                found = Some(l);
                break;
            }
        }
        let Some(line) = found else {
            continue;
        };
        // If the tax invoice row has no price or rate, the row keeps what the share gave.
        let (Some(price), Some(rate)) = (
            line.read(f.price)?.filter(|p| p.is_positive()),
            line.read(f.vat_rate)?,
        ) else {
            continue;
        };
        let rate = rate.code().to_string();
        let amount = price_times(price, qty);
        let vat = vat_on(rates, amount, &rate);
        doc_rows::set(row, f.price, price);
        set_sums(row, &rate, amount, vat);
    }
    Ok(())
}
