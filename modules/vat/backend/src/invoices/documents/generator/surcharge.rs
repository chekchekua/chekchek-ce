//! An increase of the price of goods already supplied that takes the buyer's payment received after
//! the supply and before its day (the surcharge of 25.11, the additional agreement of 10.12). The payment was an advance
//! on its date and has its own tax invoice (п. 187.1 «а» ПКУ). The agreement makes it a part of the
//! price of the supply, so two adjustments are dated with the increase (п. 192.1 ПКУ; Порядок
//! № 1307 п. 21, 23): one raises the tax invoice of the supply by the whole growth and is registered
//! by the seller; the other takes the money out of the tax invoice on it and is registered by the
//! buyer. The liabilities fall only after that registration (пп. 192.1.1 ПКУ).
//!
//! The parts of the advance come from the split the entries of the increase read
//! ([`IncreaseParts`]), so the adjustments and the entry Дт 643 «Зменшення, що чекає реєстрації РК»
//! Кт 643 «ПДВ авансу» agree to the kopeck.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};
use module_sdk_ledger::vat::advance_lots::{
    self, Change, IncreaseParts, PRICE_INCREASE_TWO_ADJUSTMENTS, Taken,
};
use module_sdk_ledger::vat::{Kind643, VatRate, VatRates, balance_kind};

use super::Generator;
use super::adjustments::{Growth, adjustment_header};
use super::lookup::{existing_for, existing_of_deal, kept, reason_of};
use super::rate_change::{TakenParts, invoice_on_advance, removed_rows};

use crate::invoices::documents::rows::ROWS;
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::first_event::{ContractKey, Step};
use crate::model::codes::{AdjustmentKind, AdjustmentReason};
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;
use crate::rules::VatRunNotice;

impl Generator<'_, '_> {
    /// The two adjustments of an increase of the price that takes money received after the supply
    /// and before its day. `false` if the step is not such an increase, the rule does not act on its date yet, or the
    /// entries of the increase close the VAT of the money at once (the report of an agent).
    pub(super) fn surcharge(&mut self, key: ContractKey, step: &Step) -> Result<bool> {
        let Some(sale) = step.group.events.iter().find_map(|e| e.adjusts) else {
            return Ok(false);
        };
        let date = step.group.moment.date;
        if !acts_on(self.ctx, &self.org, &PRICE_INCREASE_TWO_ADJUSTMENTS, date)? {
            return Ok(false);
        }
        let rates = VatRates::on(self.ctx, date)?;
        let source = self.ctx.document(&step.group.recorder)?;
        let supplied = self.ctx.document(&sale)?.moment();
        let parts = parts_of(self.ctx, (key, step, supplied), &source, &rates)?;
        if parts.before.is_empty() || pending_vat(self.ctx, &source)? < parts.before_vat() {
            return Ok(false);
        }
        let before = parts.before;

        match self.invoice_of_supply(key, sale)? {
            Some(invoice) => {
                let growth = growth_of(step, &before, &rates)?;
                self.increase_of(key, step, &invoice, &growth)?;
            }
            None => {
                let what = self.ctx.read().repr(&source.id.to_string())?;
                self.result.warnings.put(Notice::new(
                    VatRunNotice::IncreaseInvoiceMissing,
                    format!(
                        "«{what}» збільшує ціну поставки, на яку немає податкової накладної: розрахунок коригування на збільшення не складено — спершу складіть ПН на поставку (п. 187.1, 192.1 ПКУ)"
                    ),
                ));
            }
        }

        let mut payments: Vec<Id> = Vec::new();
        for t in &before {
            if !payments.contains(&t.recorder) {
                payments.push(t.recorder);
            }
        }
        for payment in payments {
            let parts: Vec<&Taken> = before.iter().filter(|t| t.recorder == payment).collect();
            self.surcharge_decrease(key, step, payment, parts, &rates)?;
        }
        Ok(true)
    }

    /// The tax invoice that bears the supply of `sale`: its own, or the one on the advance the sale
    /// took when it was prepaid in full.
    fn invoice_of_supply(&self, key: ContractKey, sale: Id) -> Result<Option<Document>> {
        let own = kept(
            existing_of_deal(self.ctx, &self.org, TAX_INVOICE, &AnyDocRef(sale), key)?,
            |d| Ok(reason_of(d)? != Some(ReasonType::MinBase)),
        )?;
        if let Some(own) = own.into_iter().next() {
            return Ok(Some(own));
        }
        let sale = self.ctx.document(&sale)?;
        let rates = VatRates::on(self.ctx, sale.date)?;
        for lot in lots_before(self.ctx, key, &sale, &rates)?.lots() {
            if let Some(invoice) =
                invoice_on_advance(self.ctx, &self.org, AnyDocRef(lot.recorder), key)?
            {
                return Ok(Some(invoice));
            }
        }
        Ok(None)
    }

    /// The decreasing adjustment of the tax invoice on `payment`, whose `parts` the increase took.
    fn surcharge_decrease(
        &mut self,
        key: ContractKey,
        step: &Step,
        payment: Id,
        parts: Vec<&Taken>,
        rates: &VatRates,
    ) -> Result<()> {
        let source = step.group.recorder;
        let read = self.ctx.read();
        let Some(invoice) = invoice_on_advance(&read, &self.org, AnyDocRef(payment), key)? else {
            let gross: Amount = parts.iter().map(|t| t.gross).sum();
            let why = format!(
                "«{}» зараховує доплату «{}» на {}, а податкової накладної на неї в програмі немає: розрахунок коригування на зменшення не складено — складіть ПН на доплату (п. 187.1 ПКУ) і сформуйте ще раз або складіть розрахунок вручну",
                read.repr(&source.to_string())?,
                read.repr(&payment.to_string())?,
                money(gross)
            );
            self.result
                .warnings
                .put(Notice::new(VatRunNotice::SurchargeInvoiceMissing, why));
            return Ok(());
        };
        let done = existing_for(&read, &self.org, TAX_ADJUSTMENT, &AnyDocRef(source))?;
        for d in &done {
            let of = d.header.read(TaxAdjustmentHeader::F.tax_invoice)?;
            if of.map(|r| r.id()) == Some(invoice.id) {
                return Ok(());
            }
        }

        // The code 103 takes the money out of the invoice (unverified: Порядок № 1307 names no code
        // for money that became the price of an earlier supply).
        let taken = TakenParts {
            change: Change::Regime,
            parts,
        };
        let rows = match removed_rows(&read, rates, &invoice, &taken)? {
            Ok((rows, _)) => rows,
            Err(why) => {
                self.result
                    .warnings
                    .put(Notice::new(VatRunNotice::RateChangeAdjustmentNotDrawn, why));
                return Ok(());
            }
        };
        let mut doc = Document::new(TAX_ADJUSTMENT, self.org, step.group.moment.date);
        adjustment_header(
            &mut doc,
            &invoice,
            AdjustmentKind::Decrease,
            AdjustmentReason::AdvanceRefund,
            key,
            source,
        );
        doc.based_on = Some(invoice.id);
        doc.comment = format!(
            "Сформовано за документом {}: доплату за ПН {} від {} зараховано у збільшення ціни поставки; зобов'язання зменшуються після реєстрації покупцем (пп. 192.1.1 ПКУ)",
            read.repr(&source.to_string())?,
            invoice.number,
            ua_date(invoice.date)
        );
        *doc.rows_mut(ROWS) = rows;
        self.save(doc)
    }
}

/// The open advance of the contract `key` before `doc`, as the entries of `doc` read it.
fn lots_before(
    ctx: &dyn PostingReads,
    key: ContractKey,
    doc: &Document,
    rates: &VatRates,
) -> Result<advance_lots::Lots> {
    let (Some(counterparty), Some(contract)) = (key.counterparty, key.contract) else {
        return Ok(advance_lots::Lots::default());
    };
    let invoice = module_sdk_ledger::settlements::invoice_key(ctx, doc, Ref::new(counterparty))?;
    advance_lots::replay(
        ctx,
        &doc.org,
        module_sdk_ledger::vat::OUT,
        (&counterparty, &contract, invoice),
        MomentBound::Before(doc.moment()),
        rates,
    )
}

/// What the increase `source` of `step`, in the price of the supply made at `supplied`, took of the
/// advance.
fn parts_of(
    ctx: &dyn PostingReads,
    (key, step, supplied): (ContractKey, &Step, Moment),
    source: &Document,
    rates: &VatRates,
) -> Result<IncreaseParts> {
    let mut lots = lots_before(ctx, key, source, rates)?;
    let lines = advance_lots::supply_lines(step.group.events.iter().map(|e| (e.rate, e.gross)))?;
    let open: Amount = lots.lots().iter().map(|l| l.gross).sum();
    let grown: Amount = lines.iter().map(|l| l.1).sum();
    let taken = lots.take_for_supply(&lines, open.min_of(grown))?;
    IncreaseParts::split(ctx, taken, supplied, source.date)
}

/// The VAT the entries of `source` leave waiting for the registration of an adjustment.
pub(super) fn pending_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &Document,
) -> Result<Amount> {
    let waiting = Some(balance_kind::kind_id(ctx, Kind643::PendingAdjustment)?);
    let advance = Some(balance_kind::kind_id(ctx, Kind643::Advance)?);
    Ok(ctx
        .recorder_entries(&source.id)?
        .iter()
        .filter(|e| e.entry.dr_sub[2] == waiting && e.entry.cr_sub[2] == advance)
        .map(|e| e.entry.amount)
        .sum())
}

/// The growth the increasing adjustment shows: the one the first event sees and the parts the
/// other adjustments take out of the tax invoices on the money.
fn growth_of(step: &Step, before: &[Taken], rates: &VatRates) -> Result<Growth> {
    let events = &step.group.events;
    let whole: Amount = events.iter().map(|e| e.gross).sum();
    let gross = step.delta().max_of(Amount::ZERO) + before.iter().map(|t| t.gross).sum::<Amount>();
    let vat = if gross == whole {
        events.iter().map(|e| e.vat).sum()
    } else {
        let mut vat = step.delta_vat();
        for t in before {
            vat += t.vat_at_supply_rate(rates)?;
        }
        vat
    };
    let rate = events
        .iter()
        .find(|e| VatRate::parse(e.rate).is_some())
        .map(|e| e.rate);
    Ok(Growth { gross, vat, rate })
}
