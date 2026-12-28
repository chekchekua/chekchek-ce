//! The VAT of a payment, of a refund and of a payment of a debt comes from one function of the
//! core, `module_sdk_ledger::vat::payment::resolve` (with the witness
//! `module_sdk_ledger::vat::payment::PaidVat`; there is no other way to the VAT of a payment),
//! applied to what the money is for:
//!
//! * a payment of a customer «на підставі» an invoice for payment or a sale, or naming the invoice
//!   it pays: the rates of the goods paid for (п. 187.1 «а», 193.1 ПКУ, п. 16 Порядку № 1307);
//! * a payment to a supplier «на підставі» its receipt: the rates of the goods received (п. 193.1,
//!   198.3 ПКУ; the tax credit itself is the supplier's tax invoice, п. 198.6);
//! * a refund of an advance to a customer (from a supplier): the rates of the refunded advance, in
//!   proportion (`module_sdk_ledger::vat::payment::advance_lines`; п. 192.1 ПКУ: the refund adjusts
//!   the tax invoice on the advance; 643 holds the VAT of the advances received);
//! * a payment that names no document first settles the open debt of the contract, at the rates of
//!   the debt (`engine::vat::payment::debt_lines`; 20 000,00 of a debt for goods at 20 % and 7 %
//!   gives 2 662,54, not 3 333,33). A debt that the first event never saw is settled without VAT
//!   and without a first event (services supplied before the registration as a VAT payer). The rest
//!   is an advance at the rate of the payment.
//!
//! The header (`vatRate`, `vatAmount`, the hint of the rate, [`super::recalc`]) and the posting (Дт
//! 643 Кт 641 of the advance, the VAT of the settlements, the `vat_events` movements,
//! [`super::posting`]) get the same answer.
//!
//! This applies only while the rate of the money is a rate with VAT. A rate the program forces (the
//! organization or the supplier is not a VAT payer, an export contract, a contract «без ПДВ», a
//! nonresident) or a rate without VAT stays the rate of the document. A payment of a currency
//! holder keeps the rate of the document for the debt (the debt of the settlements is in hryvnias,
//! the amount of the document in its currency).

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{Ref, TypedRow};
use module_sdk_ledger::vat::PaymentVatRate;
use module_sdk_ledger::vat::payment::{PaidSource, PaidVat, PaymentQuery, RatePart, resolve};

use super::shared::{MoneyShared, PaymentRate};
use crate::documents::common::preview_bound;
use crate::model::ops::Op;

/// What a payment or a refund pays for: the money module's view of the core's [`PaidVat`], with the
/// hint of the field «Ставка ПДВ».
pub(crate) struct PaidGoods {
    paid: PaidVat,
    side: module_sdk_ledger::settlements::Side,
}

impl PaidGoods {
    /// What the money document `doc` of the operation `op` with `counterparty` under `contract`
    /// pays for (`module_sdk_ledger::vat::payment::resolve`; a draft not saved yet is read through
    /// its day, as in its settlement preview). `None` if it pays for none of that, and then the
    /// rate of the document applies.
    pub(crate) fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        op: Op,
        counterparty: Ref<Counterparty>,
        contract: Option<Ref<Contract>>,
    ) -> Result<Option<PaidGoods>> {
        // A payment or a refund of a customer or of a supplier.
        let Some(side) = op.side() else {
            return Ok(None);
        };
        // The rate of the part above what the money pays for: that of the advance, not of the debt
        // the header shows.
        let rate = PaymentRate::advance_code(doc)?;
        let paid = resolve(
            ctx,
            &PaymentQuery {
                payment: doc,
                side,
                counterparty: counterparty.id(),
                contract: contract.map(|c| c.id()),
                refund: op.is_refund(),
                before: preview_bound(doc),
                rate,
                foreign_holder: doc.header.read(super::model::MoneyTail::F.foreign_holder)?
                    == Some(true),
            },
        )?;
        // The debt of the settlements is in hryvnias: a currency holder keeps its rate (`resolve`
        // answers `None` for its debt).
        let Some(paid) = paid else {
            return Ok(None);
        };
        // The accountant names the rate of the supplier's document when the cards of the items say
        // another one.
        let paid = match chosen_rate(doc)? {
            Some(rate) if paid.lines_rate().as_deref() != Some(rate) => paid.at_supplier_rate(rate),
            Some(_) | None => paid,
        };
        Ok(Some(PaidGoods { paid, side }))
    }

    /// Whether the rate is only suggested by the cards of the items (`PaidVat::is_by_cards`): the
    /// accountant may change it.
    pub(crate) fn is_suggested(&self) -> bool {
        self.paid.is_by_cards()
    }

    /// The amount `amount` split by the rates of the lines.
    pub(crate) fn parts(&self, amount: Amount) -> Vec<RatePart> {
        self.paid.parts(amount)
    }

    /// The parts of `amount` that are a first event (the `vat_events` movements).
    pub(crate) fn first_event_parts(&self, amount: Amount) -> Vec<RatePart> {
        self.paid.first_event_parts(amount)
    }

    /// The VAT of the amount `amount`.
    pub(crate) fn vat(&self, amount: Amount) -> Amount {
        self.paid.vat(amount)
    }

    /// The VAT of `amount` that the books know (`PaidVat::booked_vat`).
    pub(crate) fn booked_vat(&self, amount: Amount) -> Amount {
        self.paid.booked_vat(amount)
    }

    /// The VAT of the advance part `part` of a payment `total`.
    pub(crate) fn advance_vat(&self, total: Amount, part: Amount) -> Amount {
        self.paid.advance_vat(total, part)
    }

    /// Whether the money settles the open debt of the contract first ([`PaidSource::Debt`]): the
    /// part above the debt is an advance at «Ставка ПДВ авансу».
    pub(crate) fn settles_debt(&self) -> bool {
        self.paid.source() == PaidSource::Debt
    }

    /// The part of `amount` above the debt — the advance, with its rate and VAT.
    pub(crate) fn above_debt(&self, amount: Amount) -> Option<RatePart> {
        self.paid.above_debt(amount)
    }

    /// The hint of «Ставка ПДВ авансу» for the advance `part`: it gives the amount, the rate and
    /// the VAT of the advance and says that the basic rate is the default and that the rate of the
    /// debt does not carry over to the advance.
    pub(crate) fn advance_hint(&self, part: &RatePart) -> Result<String> {
        let standard = self.rates().standard()?.code();
        let default = if part.rate == standard {
            format!(
                " {} — основна ставка, програма ставить її типово (п. 194.1 ПКУ).",
                rate_label(standard)
            )
        } else {
            String::new()
        };
        Ok(format!(
            "Понад борг {} — аванс за ставкою {} (ПДВ {}).{default} Ставка боргу на аванс не переходить: якщо передоплата за товари з іншою ставкою — змініть ставку або вкажіть рахунок на оплату (п. 187.1, 193.1 ПКУ)",
            module_sdk_ledger::format::money(part.gross),
            rate_label(&part.rate),
            module_sdk_ledger::format::money(part.vat),
        ))
    }

    /// The rate the header shows for the amount `amount`.
    pub(crate) fn rate(&self, amount: Amount) -> Result<String> {
        self.paid.rate(amount)
    }

    /// Whether `amount` bears more than one rate.
    pub(crate) fn mixed(&self, amount: Amount) -> bool {
        self.paid.mixed(amount)
    }

    /// The rates of VAT on the date of the money document.
    pub(crate) fn rates(&self) -> &module_sdk_ledger::vat::VatRates {
        self.paid.rates()
    }

    /// The hint of the field «Ставка ПДВ»: where the rate comes from. With several rates, it gives
    /// the part and the VAT for every rate of the amount `amount`.
    pub(crate) fn hint(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        amount: Amount,
    ) -> Result<String> {
        if self.is_suggested() {
            return Ok(format!(
                "Організація не є платником ПДВ, тож у документі-підставі ПДВ не виділено. Ставку ПДВ у ціні постачальника взято з карток товарів (основна, якщо в картці її немає){}. Якщо в документі постачальника інша — змініть: її буде названо в призначенні платежу (п. 193.1 ПКУ)",
                self.each_rate(amount)
            ));
        }
        let (single, several) = match self.paid.source() {
            PaidSource::Goods(base) => {
                let name = ctx.repr(&base.to_string())?;
                (
                    format!(
                        "Ставку ПДВ взято з документа «{name}»: ПДВ оплати — за ставкою товарів, за які заплачено (п. 187.1, 193.1 ПКУ)"
                    ),
                    format!(
                        "Товари документа «{name}» мають кілька ставок: ПДВ оплати — за кожною ставкою (п. 193.1 ПКУ, п. 16 Порядку № 1307)"
                    ),
                )
            }
            // Forced rates never get here (`recalc::paid_goods`): the same text for safety.
            PaidSource::Untaxed => (
                "Оплата без ПДВ: організація не є платником ПДВ або договір без ПДВ, експортний чи з нерезидентом (ст. 180, 197, пп. 195.1.1, п. 187.1 ПКУ)".to_string(),
                "Оплата без ПДВ: організація не є платником ПДВ або договір без ПДВ, експортний чи з нерезидентом (ст. 180, 197, пп. 195.1.1, п. 187.1 ПКУ)".to_string(),
            ),
            PaidSource::Advance => (
                "Ставку ПДВ взято з авансу за договором: ПДВ повернення — за ставкою авансу, який повертають (п. 192.1, 193.1 ПКУ)".to_string(),
                "Аванс за договором має кілька ставок: ПДВ повернення — пропорційно за кожною ставкою авансу (п. 192.1, 193.1 ПКУ)".to_string(),
            ),
            PaidSource::Debt => (
                format!(
                    "Оплата гасить борг за договором: ПДВ оплати — ПДВ боргу, за ставкою {} (п. 187.1, 193.1 ПКУ); сума понад борг — аванс за ставкою поля «Ставка ПДВ авансу»",
                    match self.side {
                        Side::Customer => "відвантажених товарів і послуг",
                        Side::Supplier => "отриманих товарів і послуг",
                    }
                ),
                // The parts follow after «: » ([`Self::hint`]), so this is a separate sentence, not
                // the end of the sentence about the advance.
                "Оплата гасить борг за договором: ПДВ оплати — за кожною ставкою боргу, сума понад борг — аванс за ставкою поля «Ставка ПДВ авансу» (п. 187.1, 193.1 ПКУ). За ставками".to_string(),
            ),
        };
        if !self.mixed(amount) {
            return Ok(single);
        }
        Ok(format!("{several}{}", self.each_rate(amount)))
    }

    /// «: 20 % — 120,00 грн (ПДВ 20,00 грн); 7 % — …» for `amount` of several rates; blank for one.
    fn each_rate(&self, amount: Amount) -> String {
        if !self.mixed(amount) {
            return String::new();
        }
        let parts: Vec<String> = self
            .parts(amount)
            .iter()
            .map(|p| {
                format!(
                    "{} — {} (ПДВ {})",
                    rate_label(&p.rate),
                    module_sdk_ledger::format::money(p.gross),
                    module_sdk_ledger::format::money(p.vat)
                )
            })
            .collect();
        format!(": {}", parts.join("; "))
    }
}

/// The rate that the header keeps, typed or taken, if it is a rate of a seller who is a VAT payer.
fn chosen_rate(doc: &Document) -> Result<Option<&'static str>> {
    if !derived::is_kept(&doc.header, MoneyShared::F.vat_rate.name()) {
        return Ok(None);
    }
    Ok(PaymentRate::of_doc(doc)?
        .and_then(PaymentRate::one)
        .filter(|rate| *rate != PaymentVatRate::NonPayer)
        .map(PaymentVatRate::code))
}

/// The label of a rate code in a hint («20 %», «Звільнено» …).
fn rate_label(code: &str) -> String {
    module_sdk_ledger::vat::PAYMENT_VAT_RATES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, l)| l.replace('%', " %"))
        .unwrap_or_else(|| code.to_string())
}
