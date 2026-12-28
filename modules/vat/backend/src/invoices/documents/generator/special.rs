//! Special events: the returns of the supplies below the minimum base ([`super::excess`] draws up
//! their tax invoices of type 15, п. 188.1 ПКУ), the consolidated tax invoices of type 13 (п. 198.5 ПКУ), of type 08 (пп. «а» п. 198.5,
//! ст. 199 ПКУ) and of type 09 (пп. «б» п. 198.5, ст. 199 ПКУ).

use std::collections::BTreeMap;

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, LineRef, Link, Ref, TypedRow};
use module_sdk_ledger::vat::VatRates;

use super::lookup::{
    existing_for, special_consolidated, special_invoices_for, special_invoices_of_month,
    special_reason, total_of,
};
use super::rows::{build_rows, set_sums};
use super::templates::{Template, conditional_templates, templates_of};
use super::{Generator, Skipped, partial, used_purchases};

use crate::invoices::documents::incoming_tax_invoice::{IncomingTaxInvoiceHeader, drawn_on};
use crate::invoices::documents::rows::{
    self as doc_rows, AdjustmentRow, InvoiceQty, InvoiceRow, ROWS,
};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::compensating::UntaxedKinds;
use crate::invoices::queries::first_event::{self, SpecialEvent, SpecialKind};
use crate::model::codes::{AdjustmentKind, AdjustmentReason, FirstEvent, RowReason};
use crate::model::rates::{money, ua_date};
use crate::model::reasons::{self, ReasonType};
use crate::rules::VatRunNotice;
use module_sdk_ledger::kernel::Exact;

/// A document the liabilities come from and its events.
type Source = (Document, Vec<SpecialEvent>);

/// The sources of the consolidated tax invoices of a month by kind and type of reason.
type Consolidated = BTreeMap<(SpecialKind, ReasonType), Vec<Source>>;

impl Generator<'_, '_> {
    /// Draws up the tax invoices of type 15 for the minimum base of п. 188.1 ПКУ (one per source
    /// document) and the consolidated tax invoice of type 13 for the period's conditional supplies
    /// under п. 198.5 ПКУ (dated its last day).
    pub(super) fn special(&mut self, period: Period) -> Result<()> {
        let rates = VatRates::on(self.ctx, period.last_day())?;
        let (from, to) = (period.first_day(), period.last_day());
        let mut by_doc: BTreeMap<(SpecialKind, Id), Vec<SpecialEvent>> = BTreeMap::new();
        for e in first_event::load_special(self.ctx, &self.org, from, to)? {
            by_doc.entry((e.kind, e.recorder)).or_default().push(e);
        }

        let mut consolidated = Consolidated::new();
        // The volumes by kind the liabilities of ст. 199 were divided by in this run.
        let mut kinds: Option<UntaxedKinds> = None;
        for ((kind, recorder), list) in by_doc {
            let gross: Amount = list.iter().map(|e| e.gross).sum();
            if gross.is_negative() && kind == SpecialKind::MinBase {
                self.min_base_returns(recorder, &list)?;
                continue;
            }
            if !gross.is_positive() {
                continue;
            }
            if kind == SpecialKind::PartialUse {
                let drawn = self.partial_use(recorder, period, &list, &mut consolidated)?;
                if drawn && kinds.is_none() {
                    let recorder = AnyDocRef(recorder);
                    kinds = Some(partial::kinds_for(self.ctx, &self.org, recorder, period)?);
                }
                continue;
            }
            // A sale has its first-event invoice too, so only an invoice with the special reason
            // (type 15 or the consolidated type 13) counts here.
            let existing =
                special_invoices_of_month(self.ctx, &self.org, kind, &AnyDocRef(recorder), period)?;
            if !existing.is_empty() {
                self.already_drawn(recorder, &existing)?;
                continue;
            }
            let source = self.ctx.document(&recorder)?;
            match kind {
                SpecialKind::MinBase => self.min_base_invoice(&source, &list, &rates)?,
                SpecialKind::AssetLiquidation => self.liquidation_invoice(&source, &list)?,
                SpecialKind::Conditional
                | SpecialKind::ExemptUse
                | SpecialKind::NotObjectUse
                | SpecialKind::PartialUse => consolidated
                    .entry((kind, special_reason(kind)))
                    .or_default()
                    .push((source, list)),
            }
        }

        for ((kind, reason), sources) in consolidated {
            self.consolidated_special(period, kind, reason, &sources)?;
        }
        if let Some(kinds) = kinds {
            self.partial_kinds_note(period, &kinds);
        }
        Ok(())
    }

    /// Adds the liabilities of ст. 199 ПКУ of a source to the consolidated tax invoices of their
    /// types. Returns `false` when they already have their tax invoices.
    fn partial_use(
        &mut self,
        recorder: Id,
        period: Period,
        list: &[SpecialEvent],
        consolidated: &mut Consolidated,
    ) -> Result<bool> {
        let source = AnyDocRef(recorder);
        let (parts, existing) = partial::missing_parts(self.ctx, &self.org, source, period, list)?;
        if parts.is_empty() {
            self.already_drawn(recorder, &existing)?;
            return Ok(false);
        }
        let source = self.ctx.document(&recorder)?;
        for (reason, events) in parts {
            consolidated
                .entry((SpecialKind::PartialUse, reason))
                .or_default()
                .push((source.clone(), events));
        }
        Ok(true)
    }

    /// «Податкову накладну … уже складено»: the source `recorder` has its tax invoices.
    fn already_drawn(&mut self, recorder: Id, existing: &[Document]) -> Result<()> {
        let numbers: Vec<String> = existing.iter().map(|d| d.number.clone()).collect();
        self.result.skipped.push(Skipped {
            reason: format!(
                "Податкову накладну {} уже складено на {}",
                numbers.join(", "),
                money(existing.iter().map(total_of).sum::<Result<Amount>>()?)
            ),
            source_document: recorder,
            doc_id: existing.first().map(|d| d.id),
        });
        Ok(())
    }

    /// The remark on the division of the liabilities of ст. 199 ПКУ between the types 08 and 09
    /// when the base does not have the volumes of the period of the share (the share entered).
    fn partial_kinds_note(&mut self, period: Period, kinds: &UntaxedKinds) {
        if !kinds.other_period || (!kinds.both() && !kinds.total().is_zero()) {
            return;
        }
        let how = if kinds.total().is_zero() {
            "неоподатковуваних операцій у базі немає, тож усю суму віднесено до типу 08 («не є об'єктом оподаткування»)".to_string()
        } else {
            format!(
                "суму поділено за обсягами в базі: звільнені — {}, не об'єкт — {}",
                money(kinds.exempt),
                money(kinds.not_object)
            )
        };
        self.result.warnings.put(Notice::new(VatRunNotice::PartialUseKindsUnknown, format!(
            "Зведені ПН за {} (ст. 199 ПКУ): частку оподатковуваних операцій введено в обліковій політиці, а обсягів неоподатковуваних операцій того року за видами програма не має; {how}. Перевірте суми ПН типу 09 (звільнені операції) і типу 08 (не об'єкт): їх ділять пропорційно обсягам кожного виду за період частки (п. 11 Порядку № 1307)",
            period.label_ua()
        )));
    }

    /// The type 05 tax invoice for a fixed asset liquidated by the payer's decision (п. 189.9 ПКУ;
    /// Порядок № 1307 п. 8 — «05 — Складена на суму перевищення … / … при ліквідації основних
    /// засобів за самостійним рішенням платника податку», п. 12: the conditional ІПН 400000000000
    /// in the buyer fields, «Не підлягає наданню отримувачу»). It has one row: the asset, with the
    /// base and the VAT of the event (the ordinary price, not below the carrying amount). It is
    /// dated with the liquidation. The disposal booked the liability (Дт 976 Кт 641), so the
    /// invoice books nothing (its source is the event's document).
    fn liquidation_invoice(&mut self, source: &Document, list: &[SpecialEvent]) -> Result<()> {
        let h = TaxInvoiceHeader::F;
        // The asset the event names (`attrs.asset` of «Вибуття необоротних активів»).
        let mut asset = None;
        for m in self.ctx.recorder_movements(&source.id)? {
            if m.register == module_sdk_ledger::vat::VAT_EVENTS
                && let Some(id) = m
                    .attrs_as::<module_sdk_ledger::vat::attrs::VatEventAttrs>()?
                    .asset
            {
                asset = Some(id.to_string());
                break;
            }
        }
        let name = match asset {
            Some(id) => self.ctx.repr(&id)?,
            None => "Основний засіб".to_string(),
        };
        let mut rows = Vec::new();
        for e in list {
            let mut row = Row::new();
            doc_rows::set_taken(
                &mut row,
                InvoiceRow::F.description,
                format!("Ліквідація основного засобу «{name}» за рішенням платника (п. 189.9 ПКУ)"),
            );
            set_sums(&mut row, e.rate, e.gross - e.vat, e.vat);
            rows.push(row);
        }
        let mut doc = Document::new(TAX_INVOICE, self.org, list[0].moment.date);
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Other);
        doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::AssetLiquidation);
        doc_rows::set(&mut doc.header, h.source_document, Link::new(source.id));
        doc.based_on = Some(source.id);
        doc.comment = format!(
            "Ліквідація основних засобів за рішенням платника (п. 189.9 ПКУ): {}",
            self.ctx.repr(&source.id.to_string())?
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }

    /// The tax invoice of a free supply to its recipient (Порядок № 1307 п. 15: «складаються дві
    /// податкові накладні», one to the recipient at the actual price, zero, and one of type 15 on
    /// the base of п. 188.1 ПКУ; ЗІР 101.16 № 40195). It has the goods of the source with their
    /// quantities, with zero price, volume and VAT, and type 02 if the recipient is not a VAT payer
    /// on the date (Порядок № 1307 п. 8). It is not drawn up twice for one source.
    pub(super) fn free_supply_invoice(
        &mut self,
        source: &Document,
        event: &SpecialEvent,
        free_lines: Vec<Template>,
    ) -> Result<()> {
        let already = !super::lookup::kept(
            super::lookup::existing_for(self.ctx, &self.org, TAX_INVOICE, &AnyDocRef(source.id))?,
            |d| Ok(super::lookup::reason_of(d)? != Some(ReasonType::MinBase)),
        )?
        .is_empty();
        if already {
            return Ok(());
        }
        let Some(recipient) = event.key.counterparty else {
            return Ok(());
        };
        let templates = if free_lines.is_empty() {
            templates_of(self.ctx, source, event.rate)?
        } else {
            free_lines
        };
        let Some(doc) = free_supply_draft(
            self.ctx,
            source,
            (recipient, event.key.contract),
            event.moment.date,
            templates,
        )?
        else {
            return Ok(());
        };
        self.save(doc)
    }

    /// The consolidated tax invoice of a month on the last day (Порядок № 1307, п. 11): type 13,
    /// code 1 for the conditional supplies of п. 198.5 ПКУ; type 08, code 1 for the purchases used
    /// in supplies that are not an object (пп. «а» п. 198.5 ПКУ); type 09, code 1 for the goods and
    /// the non-current assets used in exempt supplies (пп. «б» п. 198.5 ПКУ); types 08 and 09,
    /// code 2 for the partial use of ст. 199 ПКУ ([`super::partial`]).
    pub(super) fn consolidated_special(
        &mut self,
        period: Period,
        kind: SpecialKind,
        reason: ReasonType,
        conditional: &[Source],
    ) -> Result<()> {
        if conditional.is_empty() {
            return Ok(());
        }
        let rates = VatRates::on(self.ctx, period.last_day())?;
        // Графа 2 of every row is the date and number of the invoices that the liabilities are
        // charged on; type 13 also keeps the description of the goods (Порядок № 1307 п. 16 пп. 1).
        let by_invoices = reasons::by_invoices(Some(special_consolidated(kind)), Some(reason));
        let mut rows = Vec::new();
        let mut unknown: Vec<Id> = Vec::new();
        for (source, events) in conditional {
            // For non-current assets (the documents of «Необоротні активи»), there is a row per
            // asset, and графа 2 lists the tax invoices of its purchase.
            if events.iter().all(|e| e.asset.is_some()) {
                for e in events.iter().filter(|e| e.gross.is_positive()) {
                    rows.push(self.asset_row(period, kind, by_invoices, source, e)?);
                }
                continue;
            }
            let mut of_source = self.source_rows(&rates, kind, source, events)?;
            self.name_invoices(period, by_invoices, source, &mut of_source, &mut unknown)?;
            rows.extend(of_source);
        }
        self.unknown_invoices_note(period, &unknown)?;

        let h = TaxInvoiceHeader::F;
        let mut doc = Document::new(TAX_INVOICE, self.org, period.last_day());
        doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Other);
        doc_rows::set_taken(&mut doc.header, h.reason_type, reason);
        doc_rows::set(&mut doc.header, h.consolidated, special_consolidated(kind));
        doc_rows::set(
            &mut doc.header,
            h.source_document,
            Link::new(conditional[0].0.id),
        );
        doc_rows::set(
            &mut doc.header,
            h.source_documents,
            conditional.iter().map(|(d, _)| Link::new(d.id)).collect(),
        );
        let names: Vec<String> = conditional.iter().map(|(d, _)| d.number.clone()).collect();
        let norm = match kind {
            SpecialKind::PartialUse if reason == ReasonType::ExemptSupplies => {
                "ст. 199 ПКУ, звільнені операції"
            }
            SpecialKind::PartialUse => "ст. 199 ПКУ",
            SpecialKind::NotObjectUse => "пп. «а» п. 198.5 ПКУ",
            SpecialKind::Conditional | SpecialKind::MinBase => "п. 198.5 ПКУ",
            SpecialKind::ExemptUse => "пп. «б» п. 198.5 ПКУ",
            SpecialKind::AssetLiquidation => "п. 189.9 ПКУ",
        };
        doc.comment = format!(
            "Зведена ПН за {} ({norm}): {}",
            period.label_ua(),
            names.join(", ")
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }

    /// Writes the invoices the liabilities are charged on to графа 2 of the rows of a source: those
    /// of the units its goods came with ([`used_purchases`]), or the one the source itself names.
    /// The goods without any go to `unknown` (the source itself when its goods are not known).
    fn name_invoices(
        &self,
        period: Period,
        by_invoices: bool,
        source: &Document,
        rows: &mut [Row],
        unknown: &mut Vec<Id>,
    ) -> Result<()> {
        let goods = used_purchases::goods_of(self.ctx, source)?;
        let own = self.charged_invoice(source)?;
        let f = InvoiceRow::F;
        for row in rows {
            // A row for the whole source (a rate that none of its rows has) is of all its goods; one
            // of goods that did not come from the stock (a shop at sale prices) names what it can.
            let items: Vec<Id> = match row.read(f.item)? {
                Some(item) => vec![item.id()],
                None if goods.is_empty() => vec![source.id],
                None => goods.iter().copied().collect(),
            };
            let mut refs: Vec<String> = own.iter().cloned().collect();
            for item in &items {
                let of_item = used_purchases::references(self.ctx, source, item, period)?;
                if of_item.is_empty() && own.is_none() && !unknown.contains(item) {
                    unknown.push(*item);
                }
                for r in of_item {
                    if !refs.contains(&r) {
                        refs.push(r);
                    }
                }
            }
            if refs.is_empty() {
                continue;
            }
            let mut words = refs.join(", ");
            if !by_invoices {
                words = format!("{words}; {}", row.read_or_default(f.description)?);
            }
            doc_rows::set_taken(row, f.description, words);
        }
        Ok(())
    }

    /// The warning about the goods whose purchase invoices the program does not know
    /// ([`Self::name_invoices`]).
    fn unknown_invoices_note(&mut self, period: Period, items: &[Id]) -> Result<()> {
        let (mut bought, mut made) = (Vec::new(), Vec::new());
        for item in items {
            let name = format!("«{}»", self.ctx.repr(&item.to_string())?);
            if used_purchases::is_product(self.ctx, item)? {
                made.push(name);
            } else {
                bought.push(name);
            }
        }
        let mut what = Vec::new();
        if !bought.is_empty() {
            what.push(format!(
                "вхідної ПН на {} у програмі немає — допишіть її дату й номер; якщо товар куплено без ПДВ або до реєстрації платником ПДВ, зобов'язань за п. 198.5 ПКУ за ним немає: виправте документ, що їх нарахував, і приберіть рядок",
                bought.join(", ")
            ));
        }
        if !made.is_empty() {
            what.push(format!(
                "для власної продукції {} допишіть дати й номери ПН на матеріали й послуги, куплені з ПДВ, що ввійшли в неї (роз'яснення ДПС: ЗІР 101.16 № 42361)",
                made.join(", ")
            ));
        }
        if what.is_empty() {
            return Ok(());
        }
        self.result.warnings.put(Notice::new(
            VatRunNotice::SpecialAcquisitionUnknown,
            format!(
                "Зведена ПН за {}: у графі 2 — опис товару без дати й номера податкової накладної, за якою його придбано (п. 16 Порядку № 1307): {}",
                period.label_ua(),
                what.join("; ")
            ),
        ));
        Ok(())
    }

    /// The date and the number of the invoice the liabilities of a source are charged on.
    fn charged_invoice(&self, source: &Document) -> Result<Option<String>> {
        match invoice_reference(source)? {
            Some(reference) => Ok(Some(reference)),
            None => advance_credit_reference(&self.ctx.read(), source),
        }
    }

    /// The rows of a source of conditional supplies. The events are written by VAT rate, so every
    /// rate gets the rows of its items with exactly its own base and VAT, and the VAT of the
    /// invoice equals the liabilities of the source (п. 198.5, 201.1 ПКУ).
    fn source_rows(
        &self,
        rates: &VatRates,
        kind: SpecialKind,
        source: &Document,
        events: &[SpecialEvent],
    ) -> Result<Vec<Row>> {
        let templates = conditional_templates(self.ctx, source)?;
        let mut codes: Vec<&str> = Vec::new();
        let used = templates.iter().map(|t| t.rate.as_str());
        for rate in used.chain(events.iter().map(|e| e.rate)) {
            if !codes.contains(&rate) {
                codes.push(rate);
            }
        }

        let mut rows = Vec::new();
        for rate in codes {
            let of_rate = events.iter().filter(|e| e.rate == rate);
            let gross: Amount = of_rate.clone().map(|e| e.gross).sum();
            let vat: Amount = of_rate.map(|e| e.vat).sum();
            if !gross.is_positive() {
                continue;
            }
            let own: Vec<Template> = templates
                .iter()
                .filter(|t| t.rate == rate)
                .cloned()
                .collect();
            if own.is_empty() {
                let name = self.ctx.repr(&source.id.to_string())?;
                let words = format!("{}: {name}", special_what(kind));
                let mut row = Row::new();
                doc_rows::set_taken(&mut row, InvoiceRow::F.description, words);
                set_sums(&mut row, rate, gross - vat, vat);
                rows.push(row);
            } else {
                rows.extend(build_rows(rates, own, gross, vat, true)?);
            }
        }
        Ok(rows)
    }

    /// The row of the consolidated tax invoice of the п. 198.5 ПКУ liabilities for one non-current
    /// asset (`event.asset`) of `source`: its base and VAT. Its графа 2 (Порядок № 1307 п. 16 пп. 1
    /// абз. 5) holds «дати складання та порядкові номери податкових накладних, складених на такого
    /// платника податку при постачанні йому … необоротних активів» ([`Self::acquisition_refs`]);
    /// for type 13, «також … опис (номенклатура)», the asset follows them. An asset whose purchase
    /// invoice is unknown keeps its description, and the run warns.
    fn asset_row(
        &mut self,
        period: Period,
        kind: SpecialKind,
        by_invoices: bool,
        source: &Document,
        event: &SpecialEvent,
    ) -> Result<Row> {
        let name = match event.asset {
            Some(asset) => self.ctx.repr(&asset.to_string())?,
            None => String::new(),
        };
        let refs = self.acquisition_refs(event)?;
        let description = if refs.is_empty() {
            self.result.warnings.put(Notice::new(VatRunNotice::SpecialAcquisitionUnknown, format!(
                "Зведена ПН за {}: у графі 2 рядка «{name}» — опис об'єкта, а не дата й номер податкової накладної, за якою його придбано (п. 16 Порядку № 1307): у програмі немає вхідної ПН, зареєстрованої на підставі надходження об'єкта. Вкажіть «ПН придбання» в рядку документа «{}» або впишіть їх у графу 2 вручну",
                period.label_ua(),
                self.ctx.repr(&source.id.to_string())?
            )));
            format!("{}: {name}", special_what(kind))
        } else if by_invoices {
            refs.join(", ")
        } else {
            format!("{}; {name}", refs.join(", "))
        };
        let mut row = Row::new();
        doc_rows::set_taken(&mut row, InvoiceRow::F.description, description);
        set_sums(&mut row, event.rate, event.gross - event.vat, event.vat);
        Ok(row)
    }

    /// The «дата № номер» of the tax invoices for the purchase of the `event` asset: the text typed
    /// in the row of the source (`acquisitionInvoice`), else the posted supplier's tax invoices
    /// entered на підставі its receipts ([`invoice_reference`]), each once.
    fn acquisition_refs(&self, event: &SpecialEvent) -> Result<Vec<String>> {
        if let Some(manual) = &event.acquisition_invoice {
            return Ok(vec![manual.clone()]);
        }
        let mut refs: Vec<String> = Vec::new();
        for receipt in &event.receipts {
            for d in self.ctx.documents_based_on(receipt)? {
                if d.doc_type != crate::invoices::documents::INCOMING
                    || d.status != DocStatus::Posted
                    || d.deletion_mark
                    || crate::invoices::documents::incoming_tax_invoice::awaits(&d)?
                {
                    continue;
                }
                if let Some(r) = invoice_reference(&d)?
                    && !refs.contains(&r)
                {
                    refs.push(r);
                }
            }
        }
        Ok(refs)
    }

    /// The returns of goods sold below the minimum base in one document (the reversed `min_base`
    /// events): an adjustment for each sale that the reversals name (`attrs.sale`: a transfer on
    /// commission or a sale), each decreasing the type 15 tax invoice of that sale by what the
    /// posting reversed for it. A return of the units of two transfers decreases the type 15 tax
    /// invoice of each (Порядок № 1307 п. 15: the excess is shown for every supply; п. 21 абз. 4:
    /// an adjustment names the tax invoice it changes). One adjustment of the whole return to the
    /// invoice of the first transfer would exceed that invoice and leave the second undecreased.
    /// The split is the one the posting wrote (its movements), not one computed separately.
    pub(super) fn min_base_returns(&mut self, recorder: Id, list: &[SpecialEvent]) -> Result<()> {
        let mut by_sale: std::collections::BTreeMap<Id, Vec<SpecialEvent>> = Default::default();
        for e in list {
            // A reversal names its sale (`consignment`, `trade`); one without a sale leaves nothing
            // to adjust.
            if let Some(sale) = e.sale {
                by_sale.entry(sale).or_default().push(e.clone());
            }
        }
        for (sale, events) in by_sale {
            let gross: Amount = events.iter().map(|e| e.gross).sum();
            let vat: Amount = events.iter().map(|e| e.vat).sum();
            if gross.is_negative() {
                if events.iter().any(|e| e.free) {
                    self.free_supply_return(recorder, AnyDocRef(sale), &events)?;
                }
                self.min_base_return(recorder, AnyDocRef(sale), &events, -gross, -vat)?;
            }
        }
        Ok(())
    }

    /// A return of goods that `sale` supplied free of charge: an adjustment of the recipient's tax
    /// invoice at the zero price. It takes the returned quantity out of the rows of the invoice,
    /// their sums stay zero (reason 204). It does not change the compensation, so the supplier
    /// registers it (п. 192.1 ПКУ; Порядок № 1307 п. 26).
    fn free_supply_return(
        &mut self,
        recorder: Id,
        sale: AnyDocRef,
        list: &[SpecialEvent],
    ) -> Result<()> {
        let invoices = super::lookup::kept(
            existing_for(self.ctx, &self.org, TAX_INVOICE, &sale)?,
            |d| Ok(super::lookup::reason_of(d)? != Some(ReasonType::MinBase)),
        )?;
        let Some(invoice) = invoices.into_iter().next() else {
            self.result.skipped.push(Skipped {
                reason: "Повернено безоплатно передані товари, але податкової накладної з нульовою ціною за передачею немає: сформуйте спершу ПН за період передачі".into(),
                source_document: recorder,
                doc_id: None,
            });
            return Ok(());
        };
        if self.adjusts(AnyDocRef(recorder), invoice.id)?.is_some() {
            return Ok(());
        }
        let rows = self.returned_free_rows(recorder, &invoice)?;
        if rows.is_empty() {
            return Ok(());
        }
        let mut doc = self.return_draft(recorder, &invoice, list, AdjustmentKind::NoChange);
        doc.comment = format!(
            "Сформовано за документом {} (повернення безоплатно переданих товарів, ПН {} від {}; сума компенсації не змінюється, реєструє постачальник, п. 192.1 ПКУ)",
            self.ctx.repr(&recorder.to_string())?,
            invoice.number,
            ua_date(invoice.date)
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }

    /// The rows of the adjustment of a zero-price invoice: the goods of `recorder` against the
    /// current rows of the invoice, in their order.
    fn returned_free_rows(&self, recorder: Id, invoice: &Document) -> Result<Vec<Row>> {
        use crate::invoices::documents::tax_adjustment::groups;
        let f = InvoiceRow::F;
        let source = self.ctx.document(&recorder)?;
        let mut back = templates_of(self.ctx, &source, "20")?;
        let (lines, _) = groups::current_lines(self.ctx, invoice, None)?;
        let mut rows = Vec::new();
        for line in lines {
            let Some(item) = line.read(f.item)? else {
                continue;
            };
            let held = line.read_or_default(f.qty)?.value();
            let Some(t) = back
                .iter_mut()
                .find(|t| t.item == Some(item.id()) && !t.qty.is_zero())
            else {
                continue;
            };
            let take = t.qty.decimal().min(held);
            t.qty = Exact::new(t.qty.decimal() - take);
            let mut row = line.clone();
            let number = row.get_i64(groups::LINE)?;
            row.shift_remove(groups::LINE);
            doc_rows::set(&mut row, f.qty, InvoiceQty::of(take));
            doc_rows::set(
                &mut row,
                AdjustmentRow::F.reason_code,
                RowReason::FreeSupply,
            );
            if let Some(number) = LineRef::new(number) {
                doc_rows::set(&mut row, AdjustmentRow::F.invoice_line, number);
            }
            rows.push(row);
        }
        Ok(rows)
    }

    /// The adjustment of `invoice` that the run has already drawn up for `recorder`.
    fn adjusts(&self, recorder: AnyDocRef, invoice: Id) -> Result<Option<Document>> {
        let done = super::lookup::kept(
            existing_for(self.ctx, &self.org, TAX_ADJUSTMENT, &recorder)?,
            |d| {
                Ok(d.header
                    .read(TaxAdjustmentHeader::F.tax_invoice)?
                    .map(|r| r.id())
                    == Some(invoice))
            },
        )?;
        Ok(done.into_iter().next())
    }

    /// An adjustment of `invoice` for the return `recorder`, without its rows.
    fn return_draft(
        &self,
        recorder: Id,
        invoice: &Document,
        list: &[SpecialEvent],
        kind: AdjustmentKind,
    ) -> Document {
        let key = list[0].key;
        let h = TaxAdjustmentHeader::F;
        let mut doc = Document::new(TAX_ADJUSTMENT, self.org, list[0].moment.date);
        doc_rows::set(&mut doc.header, h.tax_invoice, Link::new(invoice.id));
        doc_rows::set(&mut doc.header, h.kind, kind);
        doc_rows::set(&mut doc.header, h.reason, AdjustmentReason::Return);
        if let Some(cp) = key.counterparty {
            doc_rows::set(&mut doc.header, h.counterparty, Ref::new(cp));
        }
        if let Some(c) = key.contract {
            doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
        }
        doc_rows::set(&mut doc.header, h.source_document, Link::new(recorder));
        doc.based_on = Some(invoice.id);
        doc
    }

    /// A return of goods sold below the minimum base by the sale `sale` (a reversed `min_base`
    /// event): an adjustment that decreases the type 15 tax invoice of the sale by the returned
    /// share, reason 103 ([`return_reason`]). The payer is the recipient of that invoice, so the supplier registers it
    /// (п. 26 Порядку № 1307, «(перевірити)»).
    fn min_base_return(
        &mut self,
        recorder: Id,
        sale: AnyDocRef,
        list: &[SpecialEvent],
        gross: Amount,
        vat: Amount,
    ) -> Result<()> {
        let Some(invoice) = special_invoices_for(self.ctx, &self.org, SpecialKind::MinBase, &sale)?
            .into_iter()
            .next()
        else {
            self.result.skipped.push(Skipped {
                reason: "Повернення зменшує мінімальну базу, але податкової накладної типу 15 за реалізацією немає: сформуйте спершу ПН за період реалізації".into(),
                source_document: recorder,
                doc_id: None,
            });
            return Ok(());
        };
        if let Some(first) = self.adjusts(AnyDocRef(recorder), invoice.id)? {
            self.result.skipped.push(Skipped {
                reason: format!(
                    "Розрахунок коригування {} до ПН типу 15 уже складено",
                    first.number
                ),
                source_document: recorder,
                doc_id: Some(first.id),
            });
            return Ok(());
        }
        let mut rows = self.returned_excess_rows(recorder, &invoice, (gross, vat))?;
        for r in rows.iter_mut() {
            doc_rows::set(
                r,
                AdjustmentRow::F.reason_code,
                return_reason(&invoice, list)?,
            );
        }
        let mut doc = self.return_draft(recorder, &invoice, list, AdjustmentKind::Decrease);
        doc.comment = format!(
            "Сформовано за документом {} (повернення: зменшення мінімальної бази ПН {} від {}, п. 188.1, 192.1 ПКУ)",
            self.ctx.repr(&recorder.to_string())?,
            invoice.number,
            ua_date(invoice.date)
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }
}

/// The reason code of the adjustment of a type 15 tax invoice for a return: 204 for goods supplied
/// free of charge (203 if that invoice is consolidated), 103 for goods that were sold. The position
/// of the ДПС, not a norm: ЗІР 101.15 № 37807, № 37249.
fn return_reason(invoice: &Document, list: &[SpecialEvent]) -> Result<RowReason> {
    if !list.iter().any(|e| e.free) {
        return Ok(RowReason::Return);
    }
    let consolidated = invoice.header.read(TaxInvoiceHeader::F.consolidated)?;
    Ok(match consolidated {
        Some(_) => RowReason::Consolidated2014,
        None => RowReason::FreeSupply,
    })
}

/// The words of a row of a consolidated tax invoice without its goods (the description of the
/// source).
fn special_what(kind: SpecialKind) -> &'static str {
    match kind {
        SpecialKind::PartialUse => "ПЗ за п. 199.1 ПКУ",
        SpecialKind::NotObjectUse => "ПЗ за пп. «а» п. 198.5 ПКУ",
        // A base below the purchase price is its own tax invoice of type 15, never consolidated.
        SpecialKind::Conditional | SpecialKind::MinBase => "Умовне постачання за п. 198.5 ПКУ",
        SpecialKind::ExemptUse => "ПЗ за пп. «б» п. 198.5 ПКУ (звільнене постачання)",
        // This is its own tax invoice of type 05, never consolidated.
        SpecialKind::AssetLiquidation => "Ліквідація основних засобів (п. 189.9 ПКУ)",
    }
}

/// The «дата № номер» of the tax invoice that a compensating liability is charged on, for графа 2
/// of the consolidated tax invoice of п. 11 (Порядок № 1307 п. 16 пп. 1: «дати складання та
/// порядкові номери податкових накладних, складених на такого платника податку»). That is the date
/// of drawing up and the number of the supplier's invoice of a registration, or the date and the
/// sequential number of the payer's own type 14 invoice (п. 208.2 ПКУ). `None` for a source without
/// an invoice: the row keeps its description.
pub(super) fn invoice_reference(source: &Document) -> Result<Option<String>> {
    let (date, number) = if source.doc_type == crate::invoices::documents::INCOMING {
        let h = IncomingTaxInvoiceHeader::F;
        let number = source
            .header
            .read_or_default(h.supplier_number)?
            .trim()
            .to_string();
        (drawn_on(source)?, number)
    } else if source.doc_type == TAX_INVOICE {
        let number = crate::invoices::documents::numbering::serial_of(source)
            .map(|n| n.to_string())
            // saturate: no number: none named
            .unwrap_or_default();
        (source.date, number)
    } else {
        return Ok(None);
    };
    if number.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!("{} № {number}", ua_date(date))))
}

/// The text of графа 2 for the п. 198.5 ПКУ liabilities on the credit of an advance whose right to
/// the goods was assigned (Порядок № 1307 п. 16 пп. 1 — «дати складання та порядкові номери
/// податкових накладних»): the supplier's tax invoices for that advance, posted, drawn up no later
/// than the source, and of the contract for which the source debited 644 (Дт 644 «постачальник» Кт
/// 641), in the form «05.11.2026 № 41». `None` if the source booked no such entry or the program
/// has no such invoice (the row keeps its description).
fn advance_credit_reference(ctx: &ReadCtx<'_>, source: &Document) -> Result<Option<String>> {
    let entries = ctx.gl_entries(&module_sdk_ledger::gl::EntryQuery {
        org: Some(source.org),
        recorder: Some(source.id),
        dr: Some(module_sdk_ledger::acc::TAX_CREDIT.code().to_string()),
        cr: Some(module_sdk_ledger::acc::TAXES.code().to_string()),
        ..Default::default()
    })?;
    let Some(e) = entries.first() else {
        return Ok(None);
    };
    let [Some(counterparty), contract, _] = e.entry.dr_sub.clone() else {
        return Ok(None);
    };
    let h = IncomingTaxInvoiceHeader::F;
    // The subconto of the entry are the ids as stored: the keys compare them as stored.
    use module_sdk_ledger::typed::{KeyCond, KeyFilter};
    let mut keys = vec![KeyFilter::named(
        h.counterparty.name(),
        KeyCond::Eq(json!(counterparty)),
    )];
    if let Some(c) = contract {
        keys.push(KeyFilter::named(h.contract.name(), KeyCond::Eq(json!(c))));
    }
    let mut invoices: Vec<(chrono::NaiveDate, Document)> = Vec::new();
    for d in ctx.all_documents(&DocFilter {
        org: Some(source.org),
        types: Some(vec![crate::invoices::documents::INCOMING.into()]),
        include_deleted: Some(false),
        where_: keys,
        ..Default::default()
    })? {
        if !d.is_posted() || crate::invoices::documents::incoming_tax_invoice::awaits(&d)? {
            continue;
        }
        let drawn = match d.header.read(h.supplier_date)? {
            Some(date) => date,
            None => d.date,
        };
        if drawn <= source.date {
            invoices.push((drawn, d));
        }
    }
    invoices.sort_by_key(|(drawn, _)| *drawn);
    let mut refs = Vec::new();
    for (_, d) in &invoices {
        if let Some(r) = invoice_reference(d)? {
            refs.push(r);
        }
    }
    Ok((!refs.is_empty()).then(|| refs.join(", ")))
}

/// The lines of `source` that its module reports as supplied free of charge (`SupplyLine::free`, a
/// service of a sale marked «Безоплатно»).
pub(super) fn free_templates(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<Vec<Template>> {
    Ok(
        match super::templates::supply_templates(ctx, ctx.app(), source)? {
            Some(lines) => lines.into_iter().filter(|t| t.free).collect(),
            None => Vec::new(),
        },
    )
}

/// The recipient's tax invoice for a free supply, at the zero price (Порядок № 1307 п. 15: one tax
/// invoice «на суму, розраховану виходячи з фактичної ціни постачання», which is zero, and the
/// other of type 15 on the excess; ЗІР 101.16 № 40195 — допоміжне). It has the goods or services of
/// `templates` with their quantities, with zero price, volume and VAT, and type 02 if the recipient
/// is not a VAT payer on the date (Порядок № 1307 п. 8). `None` if there are no rows.
pub(crate) fn free_supply_draft(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
    (recipient, contract): (Id, Option<Id>),
    date: chrono::NaiveDate,
    templates: Vec<Template>,
) -> Result<Option<Document>> {
    let h = TaxInvoiceHeader::F;
    let payer = module_sdk_ledger::vat::counterparty_vat_payer_on(
        &ctx.catalog_item_of(
            <module_sdk_ledger::kinds::Counterparty as module_sdk_ledger::typed::Kind>::CODE,
            &recipient,
        )?
        .data,
        date,
    )?;
    let rows: Vec<Row> = templates.iter().map(super::rows::free_row).collect();
    if rows.is_empty() {
        return Ok(None);
    }
    let mut doc = Document::new(TAX_INVOICE, source.org, date);
    doc_rows::set(&mut doc.header, h.counterparty, Ref::new(recipient));
    if let Some(c) = contract {
        doc_rows::set(&mut doc.header, h.contract, Ref::new(c));
    }
    doc_rows::set(&mut doc.header, h.first_event, FirstEvent::Shipment);
    if !payer {
        doc_rows::set_taken(&mut doc.header, h.reason_type, ReasonType::NonPayer);
    }
    doc_rows::set(&mut doc.header, h.source_document, Link::new(source.id));
    doc.based_on = Some(source.id);
    doc.comment = format!(
        "Безоплатне постачання за нульовою ціною (Порядок № 1307 п. 15): {}",
        ctx.repr(&source.id.to_string())?
    );
    *doc.rows_mut(ROWS) = rows;
    Ok(Some(doc))
}

/// [`free_templates`] for «на підставі»: the lines of `source` supplied free of charge.
pub(crate) fn free_lines_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<Vec<Template>> {
    free_templates(ctx, source)
}
