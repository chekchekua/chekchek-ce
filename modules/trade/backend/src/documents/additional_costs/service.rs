//! The service that the costs of a purchase pay for, and its VAT. For a nonresident's service the
//! recipient charges VAT when the service is supplied in Ukraine (п. 180.2, 208.2 ПКУ), so the kind
//! of the service sets its usual place of supply ([`ServiceKind::usually_abroad`]), which the
//! accountant may change: the subject of the contract decides. The document itself charges no VAT;
//! the tax invoice of type 14 is drawn up «на підставі» it, as on a receipt of services. The
//! customs value has no part in this: no norm of розд. V ПКУ takes the recipient's VAT off a service
//! whose price is included in it.

use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::meta::derived::DeriveScope;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::contract_services_abroad;

use super::model::{CostKind, ServiceKind};
use super::{H, kind_of, typed_or_zero};
use crate::documents::common::{
    counterparty_is_nonresident, counterparty_vat_payer, recipient_invoice_notice,
    required_counterparty,
};
use crate::rules::TradeNotice;

/// The rule that derives the place of supply of the service.
pub(super) const SUPPLY_PLACE_RULE: &str = "trade.serviceSupplyPlace";

impl ServiceKind {
    /// Whether the usual place of supply of the service of a nonresident is outside Ukraine
    /// (п. 186.2–186.4 ПКУ); `None` leaves it to the contract.
    ///
    /// * Forwarding is a service of пп. «ж» п. 186.3: the place of registration of the recipient,
    ///   Ukraine.
    /// * Carriage over Ukraine alone: the tax authority reads пп. «в» пп. 186.2.1, the place where
    ///   it is supplied ([`TradeNotice::AdditionalCostsDomesticCarriage`] names the other reading).
    /// * International carriage, insurance and brokerage abroad are named by neither п. 186.2 nor
    ///   п. 186.3: the place of registration of the supplier (п. 186.4).
    fn usually_abroad(self) -> Option<bool> {
        match self {
            ServiceKind::Forwarding | ServiceKind::DomesticCarriage => Some(false),
            ServiceKind::InternationalCarriage
            | ServiceKind::Insurance
            | ServiceKind::CustomsBrokerage => Some(true),
            ServiceKind::Other => None,
        }
    }

    /// Why the place is the usual one, shown under the field.
    fn place_hint(self) -> &'static str {
        match self {
            ServiceKind::InternationalCarriage => {
                "Перевезення за єдиним міжнародним перевізним документом (CMR, коносамент, авіанакладна): місце постачання — місце реєстрації перевізника, поза Україною (п. 186.4 ПКУ), хоч частина шляху йде Україною. ПДВ отримувача й податкової накладної типу 14 немає"
            }
            ServiceKind::DomesticCarriage => {
                "Перевезення лише територією України за окремим договором: місце фактичного постачання — Україна (пп. «в» пп. 186.2.1 ПКУ). ПДВ нараховує отримувач — податковою накладною типу 14 (п. 208.2 ПКУ)"
            }
            ServiceKind::Forwarding => {
                "Транспортно-експедиторські послуги: місце постачання — місце реєстрації отримувача, Україна (пп. «ж» п. 186.3 ПКУ). ПДВ нараховує отримувач — податковою накладною типу 14 (п. 208.2 ПКУ)"
            }
            ServiceKind::Insurance => {
                "Страхування вантажу: місце постачання — місце реєстрації страховика, поза Україною (п. 186.4 ПКУ). ПДВ отримувача й податкової накладної типу 14 немає"
            }
            ServiceKind::CustomsBrokerage => {
                "Оформлення вантажу за кордоном за окремим договором: місце постачання — місце реєстрації брокера, поза Україною (п. 186.4 ПКУ). Якщо його надає експедитор у складі своїх послуг, виберіть «Транспортно-експедиторські послуги»"
            }
            ServiceKind::Other => {
                "За ознакою договору «Місце постачання послуг — за межами України» (п. 186.2–186.4 ПКУ)"
            }
        }
    }
}

/// Whether the document is a service of a nonresident supplier.
pub(super) fn of_nonresident(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    Ok(kind_of(doc)? == CostKind::Services && counterparty_is_nonresident(ctx, doc)?)
}

/// The rule [`SUPPLY_PLACE_RULE`]: the usual place of a nonresident's service by its kind. A service
/// of a resident has none, and one of no kind follows the contract.
pub(super) fn derive_supply_place(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let (Some(org), Some(date)) = (s.org, s.date) else {
        return Ok(None);
    };
    let mut doc = Document::new(s.form, org, date);
    doc.header = s.header.clone();
    if !of_nonresident(ctx, &doc)? {
        return Ok(None);
    }
    let usual = doc
        .header
        .read(H.service_kind)?
        .and_then(ServiceKind::usually_abroad);
    let abroad = match usual {
        Some(abroad) => abroad,
        None => contract_services_abroad(ctx, &doc, H.contract.name())?,
    };
    Ok(Some(Value::Bool(abroad)))
}

/// The states of the fields of the service: its place of supply matters only for a nonresident, its
/// card for a nonresident (the code of the form № 9-ЗЕЗ) and for a supplier who is a VAT payer (the
/// row of its tax invoice), and the rate of the VAT is the supplier's own, so a nonresident has none.
pub(super) fn states(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<(String, FieldState)>> {
    let place = H.supply_place_abroad.name().to_string();
    if !of_nonresident(ctx, doc)? {
        let mut states = vec![(place, FieldState::hidden())];
        if doc.header.blank_at(H.service_item) && counterparty_vat_payer(ctx, doc)? != Some(true) {
            states.push((H.service_item.name().to_string(), FieldState::hidden()));
        }
        return Ok(states);
    }
    let hint = match doc.header.read(H.service_kind)? {
        Some(kind) => kind,
        None => ServiceKind::Other,
    }
    .place_hint();
    Ok(vec![
        (place, FieldState::default().with_hint(hint)),
        (
            H.vat_rate.name().to_string(),
            FieldState::read_only().with_hint(
                "Нерезидент ПДВ у рахунку не виділяє. Якщо місце постачання послуги — Україна, ПДВ нараховує отримувач податковою накладною типу 14 (п. 208.2 ПКУ)",
            ),
        ),
    ])
}

/// The warnings about the VAT of the service while the document is edited: the missing rate of a
/// supplier who is a VAT payer, and what the kind of a nonresident's service leaves to the
/// accountant.
pub(super) fn vat_notices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    let amount = typed_or_zero(doc.header.read_number(H.amount)?);
    if kind_of(doc)? != CostKind::Services
        || !amount.is_positive()
        || !ctx.is_vat_payer(&doc.org, doc.date)?
    {
        return Ok(None);
    }
    if of_nonresident(ctx, doc)? {
        return recipient_vat_notice(doc);
    }
    if !doc.header.blank_at(H.vat_rate) || counterparty_vat_payer(ctx, doc)? != Some(true) {
        return Ok(None);
    }

    let supplier = required_counterparty(&doc.header, "Постачальник")?.id();
    Ok(Some(Notice::on(
        TradeNotice::AdditionalCostsNoVatRate,
        H.vat_rate.error(format!(
            "{} — платник ПДВ, а ставки ПДВ не вказано: борг і податковий кредит буде проведено без ПДВ. Вкажіть ставку з податкової накладної постачальника; для звільненої від ПДВ послуги (страхування) — «Без ПДВ (звільнено)»",
            ctx.repr(&supplier.to_string())?
        )),
    )))
}

/// What the accountant decides about the recipient's VAT on a nonresident's service supplied in
/// Ukraine: the base of an invoice of a forwarder, the reading of a carriage over Ukraine.
fn recipient_vat_notice(doc: &Document) -> Result<Option<Notice>> {
    if doc.header.read(H.supply_place_abroad)? != Some(false) {
        return Ok(None);
    }
    Ok(match doc.header.read(H.service_kind)? {
        Some(ServiceKind::Forwarding) => Some(Notice::on(
            TradeNotice::AdditionalCostsForwardingBase,
            H.service_kind.error(
                "База ПДВ отримувача — уся сума документа (п. 190.2 ПКУ). Якщо рахунок експедитора окремо називає перевезення, яке виконав перевізник, і є його документи, введіть перевезення окремим документом з видом «Міжнародне перевезення вантажу», а в цьому залиште винагороду експедитора",
            ),
        )),
        Some(ServiceKind::DomesticCarriage) => Some(Notice::on(
            TradeNotice::AdditionalCostsDomesticCarriage,
            H.supply_place_abroad.error(
                "Податкові органи відносять перевезення територією України до послуг, місце постачання яких — місце фактичного надання (пп. «в» пп. 186.2.1 ПКУ), тож ПДВ нараховує отримувач. За іншим прочитанням це місце реєстрації перевізника (п. 186.4 ПКУ); якщо ви його дотримуєтеся, поставте позначку «Місце постачання послуги — за межами України»",
            ),
        )),
        _ => None,
    })
}

/// The reminder of the posting to draw up a tax invoice of type 14 on a nonresident's service
/// supplied in Ukraine, as on a receipt of services.
pub(super) fn recipient_invoice(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Notice>> {
    if kind_of(doc)? != CostKind::Services {
        return Ok(None);
    }
    recipient_invoice_notice(ctx, doc, H.amount.name())
}
