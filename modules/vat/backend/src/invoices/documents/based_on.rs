//! Decides whether a VAT document can now be entered «на підставі» a source document
//! (`DocumentType::based_on_check`, `doc.basedOnOption.list`, `doc.new`) and gives the texts that
//! tell the user what to do instead.
//!
//! The rules follow from who draws up a tax invoice:
//! * the **seller** draws up and registers the tax invoice of a supply (ПКУ п. 201.1, 201.10); the
//!   buyer only registers the received one in its books (`vat.incoming_tax_invoice`) and gets the
//!   tax credit by it (п. 198.6);
//! * the **recipient** draws it up only for services of a nonresident supplied in Ukraine
//!   (п. 186.3, 208.2 ПКУ; Порядок № 1307, п. 8 — тип причини 14);
//! * imported goods have no tax invoice: VAT is paid at customs, and the customs declaration is the
//!   basis of the tax credit (п. 187.8, 198.2 ПКУ (unverified));
//! * the tax invoice of a sale follows the first event (п. 187.1 ПКУ), which only posted sales and
//!   customer payments write; for exported goods the first event is the date of the customs
//!   declaration, and a prepayment of a nonresident is not one (п. 187.1, пп. 195.1.1 ПКУ).

use module_sdk_ledger::cash::HolderKind;
use module_sdk_ledger::core_catalogs::{
    ContractData, ContractVatMode, CounterpartyKind, Item, ItemData, ItemKind,
};
use module_sdk_ledger::document::{BasedOnCheck, party};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::PartySide;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{AnyDocRef, Kind, Ref, TypedRow};
use module_sdk_ledger::vat::contractor::nonresident_services;

use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::tax_invoice::contractor_act::{CONTRACTOR_ACT, NOT_NONRESIDENT};
use crate::model::reasons::ReasonType;

use crate::domain::text::quoted;
use crate::invoices::documents::{
    INCOMING, TAX_INVOICE, deal_key, generator, incoming_tax_invoice, reverse_charge_refusal,
};
use crate::invoices::queries::first_event::{ContractKey, is_export};
use crate::invoices::queries::not_object;
use crate::model::reasons;
use crate::model::sources::{
    PURCHASE, customs_import_type, is_first_event_source, is_payment, is_purchase,
    is_reverse_charge_source, is_service_on_goods,
};

/// Menu label of a tax invoice of type 14 «на підставі» a purchase of services from a
/// nonresident or a payment to it.
pub const REVERSE_CHARGE_LABEL: &str = "ПН отримувача послуг нерезидента (тип 14)";

fn repr(ctx: &dyn module_sdk_ledger::BoundedReads, id: &Id) -> Result<String> {
    ctx.repr(&id.to_string())
}

/// Text of an organization that is not a VAT payer.
fn org_not_payer(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    what: &str,
) -> Result<Option<String>> {
    let item = ctx.catalog_item_of("organization", &src.org)?;
    Ok((!ctx.is_vat_payer(&src.org, src.date)?).then(|| {
        format!(
            "Організація {} не є платником ПДВ: {what} не складаються і не реєструються (п. 201.1 ПКУ)",
            quoted(&item.name)
        )
    }))
}

/// Whether a document has services: a row (in any table) with an item of kind «Послуга», or the
/// document itself is a service for the goods of its rows (`Cap::ServicesOnGoods`).
pub fn has_service_rows(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    has_service_rows_of(ctx, doc)
}

/// [`has_service_rows`] over any reads (the fill of a tax invoice).
fn has_service_rows_of(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(is_service_on_goods(ctx.app(), &doc.doc_type)
        || item_rows_match(ctx, doc, |kind| kind == Some(ItemKind::Service))?)
}

/// The VAT mode of a contract card (`None` if blank; a malformed stored mode is an error that names
/// the field).
fn vat_mode(contract: &CatalogItem) -> Result<Option<ContractVatMode>> {
    contract.data.read(ContractData::F.vat_mode)
}

/// Whether a counterparty card is a nonresident (a malformed stored kind is an error naming the
/// field).
fn is_nonresident(cp: &CatalogItem) -> Result<bool> {
    CounterpartyKind::nonresident(cp)
}

/// Whether a document has a row (in any table) with an item that is not a service.
pub fn has_goods_rows(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    item_rows_match(ctx, doc, |kind| kind != Some(ItemKind::Service))
}

fn item_rows_match(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    pred: impl Fn(Option<ItemKind>) -> bool,
) -> Result<bool> {
    for rows in doc.tables.values() {
        for r in rows {
            let Some(item_id) = r.get_id("item")? else {
                continue;
            };
            if let Some(item) = ctx.catalog_item_opt(&item_id)?
                && item.catalog_type == Item::CODE
                && pred(item.data.read(ItemData::F.kind)?)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// What the books show a nonresident supplies under a contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Supplied {
    /// A posted purchase with a service row or a tax invoice of type 14.
    Services,
    /// Posted purchases without a taxed service: of goods, or of services supplied outside Ukraine.
    Goods,
    /// No posted purchase yet.
    Nothing,
}

/// A payment to a nonresident counts as a prepayment for services when its contract already has a
/// posted purchase with a service row or a tax invoice of type 14. Without that sign the payment is
/// treated as one for goods, whose VAT is paid on import (п. 187.8 ПКУ (unverified)): a tax invoice
/// of type 14 on it would create fictitious liabilities.
///
/// Reads by the settlement key (the counterparty and the contract): the documents that moved those
/// settlements (its purchases and its payments) and the tax invoices made for them
/// (`sourceDocument`, the index of the links).
pub(crate) fn supplied_by(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    counterparty: &Ref<Counterparty>,
    contract: &Ref<Contract>,
) -> Result<Supplied> {
    let is_type_14 = |d: &Document| {
        d.header.get("contract") == Some(&json!(contract.to_string()))
            && d.header.get("reasonType") == Some(&json!(reasons::NONRESIDENT_SERVICES))
    };
    // Looks up, by the key of `vat.invoices`, a posted tax invoice of type 14 of the contract
    // entered by hand without a source (as text B2 advises for a prepayment).
    let keyed = generator::posted_of_contract(
        ctx,
        org,
        ContractKey {
            counterparty: Some(counterparty.id()),
            contract: Some(contract.id()),
        },
        TAX_INVOICE,
    )?;
    if keyed.iter().any(is_type_14) {
        return Ok(Supplied::Services);
    }
    let key = RegKey::of(counterparty).eq("contract", contract);
    let mut recorders: Vec<Id> = Vec::new();
    for m in ctx.key_movements(
        module_sdk_ledger::settlements::REGISTER,
        org,
        &key,
        None,
        None,
    )? {
        if !recorders.contains(&m.recorder_id) {
            recorders.push(m.recorder_id);
        }
    }
    for id in &recorders {
        let reverse_charge = generator::existing_for(ctx, org, TAX_INVOICE, &AnyDocRef(*id))?
            .iter()
            .any(is_type_14);
        if reverse_charge {
            return Ok(Supplied::Services);
        }
    }
    let purchases = ctx.app().documents_with(PURCHASE);
    let mut supplied = Supplied::Nothing;
    for id in &recorders {
        let Some(doc) = ctx.document_opt(id)? else {
            continue;
        };
        if !purchases.contains(&doc.doc_type) || !doc.is_posted() || doc.deletion_mark {
            continue;
        }
        if has_service_rows(ctx, &doc)? && !not_object::names_place_abroad(&doc)? {
            return Ok(Supplied::Services);
        }
        supplied = Supplied::Goods;
    }
    Ok(supplied)
}

/// A refusal for an import offers the customs declaration instead (when its type is registered).
fn with_customs(ctx: &dyn module_sdk_ledger::BoundedReads, check: BasedOnCheck) -> BasedOnCheck {
    match customs_import_type(ctx.app()) {
        Some(t) => check.with_alternative(t),
        None => check,
    }
}

/// Text A1: a purchase from a resident VAT payer.
fn text_a1(cp: &str) -> String {
    let cp = quoted(cp);
    format!(
        "Податкову накладну на це надходження складає постачальник {cp} і реєструє її в ЄРПН (п. 201.1, 201.10 ПКУ). Ваш податковий кредит — за його ПН: створіть «Вхідну податкову накладну» на підставі цього документа. Самостійно ПН на купівлю складає лише отримувач послуг нерезидента (тип причини 14, п. 208.2 ПКУ)."
    )
}

/// An addition to text A1 for when the supplier's tax invoice for this receipt is already in the
/// books (a «Вхідна податкова накладна» based on it, not marked for deletion): the accountant
/// should open it rather than register the same tax invoice twice (a supplier's tax invoice gives
/// the tax credit once, п. 198.6 ПКУ). A second one on the same receipt is rejected
/// ([`registered_incoming_refusal`]); a further tax invoice of the supplier is registered on its
/// own.
fn registered_incoming(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<Option<String>> {
    let existing = entered_for(ctx, src, INCOMING)?;
    if existing.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "За цим надходженням уже є {}: відкрийте {}. Якщо постачальник склав ще одну податкову накладну, зареєструйте її окремо: ПДВ → Вхідні податкові накладні → Створити.",
        names_of(ctx, &existing)?,
        if existing.len() == 1 { "її" } else { "їх" }
    )))
}

/// Documents of `doc_type` already entered for `src` and not marked for deletion: those «на
/// підставі» it (`basedOn`) and those that name it as the document of their first event
/// (`sourceDocument` / `sourceDocuments`, e.g. made by `vat.taxInvoice.generate`). Tax invoices of
/// type 15 (minimum base, п. 188.1 ПКУ) are not part of the first event of a sale, so they are left
/// out, as in the generator.
fn entered_for(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    doc_type: &str,
) -> Result<Vec<Document>> {
    let mut out: Vec<Document> = ctx
        .documents_based_on(&src.id)?
        .into_iter()
        .filter(|d| d.doc_type == doc_type && !d.deletion_mark)
        .collect();
    for d in generator::existing_for(ctx, &src.org, doc_type, &AnyDocRef(src.id))? {
        if !out.iter().any(|o| o.id == d.id) {
            out.push(d);
        }
    }
    let mut out = generator::kept(out, |d| {
        Ok(d.header.read(TaxInvoiceHeader::F.reason_type)? != Some(ReasonType::MinBase))
    })?;
    out.sort_by_key(|d| (d.date, d.seq));
    Ok(out)
}

/// Names of `docs` for a text: «Вхідна податкова накладна ВПН-000025 від …».
fn names_of(ctx: &dyn module_sdk_ledger::BoundedReads, docs: &[Document]) -> Result<String> {
    let mut names = Vec::new();
    for d in docs {
        names.push(format!("«{}»", repr(ctx, &d.id)?));
    }
    Ok(names.join(", "))
}

/// Rejects a second tax invoice for a sale or a customer payment: there is one tax invoice per
/// first event (п. 187.1, 201.1 ПКУ). A second one would double the tax liabilities; the amounts of
/// an issued one are changed by an adjustment calculation (п. 192.1 ПКУ). The same rule as the
/// generator's (`generator::invoice_draft`), reported before `doc.new`.
fn issued_tax_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<Option<String>> {
    let existing = entered_for(ctx, src, TAX_INVOICE)?;
    // The exempt rows of a mixed sale get a separate tax invoice (п. 17 Порядку № 1307).
    if existing.is_empty() || generator::exempt_part_pending(ctx, src)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "На підставі «{}» уже складено податкову накладну {}: відкрийте її. Друга ПН на ту саму першу подію подвоїла б податкові зобов'язання (п. 187.1, 201.1 ПКУ). Щоб змінити суми, складіть розрахунок коригування до наявної ПН (п. 192.1 ПКУ).",
        repr(ctx, &src.id)?,
        names_of(ctx, &existing)?
    )))
}

/// Rejects a second registration of the supplier's tax invoice for the same receipt: a supplier's
/// tax invoice gives the tax credit once (п. 198.6 ПКУ). A tax invoice that the supplier drew up in
/// addition is registered on its own (ПДВ → Вхідні податкові накладні → Створити), not on the basis
/// of the same receipt.
fn registered_incoming_refusal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<Option<String>> {
    // Registrations already made for the purchase use up its first event, so only what is left is
    // registered «на підставі». A supply may have several tax invoices of the supplier (п. 201.7
    // ПКУ), together within its first event.
    if let Some(text) = incoming_tax_invoice::purchase_fill_refusal(ctx, src, None)? {
        return Ok(Some(text));
    }
    if incoming_tax_invoice::purchase_remainder(
        ctx,
        src,
        incoming_tax_invoice::entered_of(ctx, src)?,
    )?
    .is_some()
    {
        return Ok(None);
    }
    let existing = entered_for(ctx, src, INCOMING)?;
    if existing.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!(
        "За надходженням «{}» уже зареєстровано вхідну податкову накладну {}: відкрийте її. Повторна реєстрація тієї самої ПН постачальника подвоїла б податковий кредит (п. 198.6 ПКУ). Якщо постачальник склав на цю поставку ще одну ПН, зареєструйте її окремо: ПДВ → Вхідні податкові накладні → Створити.",
        repr(ctx, &src.id)?,
        names_of(ctx, &existing)?
    )))
}

/// Text A2: a payment to a resident VAT payer.
fn text_a2(cp: &str) -> String {
    let cp = quoted(cp);
    format!(
        "ПН на передоплату складає постачальник {cp} на дату отримання коштів (п. 187.1, 201.1 ПКУ). Коли вона з'явиться в ЄРПН, створіть «Вхідну податкову накладну» на підставі цієї оплати. Самостійно ПН на оплату складає лише отримувач послуг нерезидента (тип 14)."
    )
}

/// Text A3: the supplier is not a VAT payer.
fn text_a3(cp: &str) -> String {
    let cp = quoted(cp);
    format!(
        "Постачальник {cp} не є платником ПДВ: податкових накладних за цим документом немає, і податкового кредиту не виникає (п. 198.6 ПКУ)."
    )
}

/// Text A4: money given back to a buyer.
fn text_refund(doc: &str) -> String {
    format!(
        "Документ «{doc}» повертає кошти покупцеві: нової податкової накладної на нього не складають. Якщо на отриману передоплату складено ПН, до неї складають розрахунок коригування (п. 192.1 ПКУ): ПДВ → Сформувати ПН за період."
    )
}

/// Text B: a purchase from a nonresident with goods only.
fn text_b(doc: &str) -> String {
    format!(
        "У документі «{doc}» лише товари. ПДВ при імпорті товарів сплачується на митниці, кредит дає митна декларація, а не ПН: створіть «Митна декларація (імпорт)» на підставі цього документа. ПН типу 14 складають лише на послуги нерезидента, місце постачання яких — Україна (п. 186.3, 208.2 ПКУ)."
    )
}

/// Text B2: a payment to a nonresident without a sign of services.
fn text_b2(doc: &str, contract: Option<&str>) -> String {
    let head = match contract {
        Some(c) => format!(
            "За договором «{c}» немає проведених надходжень послуг нерезидента і ПН типу 14."
        ),
        None => format!("Оплата «{doc}» без договору: не видно, що вона за послуги нерезидента."),
    };
    format!(
        "{head} Передоплата за товари не дає податкових зобов'язань: ПДВ сплачується при ввезенні товарів, за митною декларацією. Якщо це аванс за послуги, складіть ПН типу 14 вручну (ПДВ → Податкові накладні → Створити: тип причини 14, перша подія «Оплата (передоплата)», п. 208.2 ПКУ) або спершу проведіть акт послуг і створіть ПН на його підставі."
    )
}

/// Text C1: the sale or payment is not posted yet.
pub fn text_c1(doc: &str) -> String {
    format!(
        "Документ «{doc}» ще не проведено: ПН складається за першою подією, яку пишуть лише проведені реалізації та оплати покупців. Проведіть документ (Ctrl+Enter) і створіть ПН знову."
    )
}

/// Text C2: a posted payment under an export contract (or from a nonresident).
fn text_c2(doc: &str, contract: Option<&str>) -> String {
    let head = match contract {
        Some(c) => format!("Оплата «{doc}» за експортним договором «{c}» не є першою подією"),
        None => format!("Оплата «{doc}» від нерезидента не є першою подією"),
    };
    format!(
        "{head}: ПЗ при експорті товарів виникають на дату митної декларації (п. 187.1 ПКУ). ПН типу 07 складіть на підставі реалізації, вказавши в ній номер і дату МД."
    )
}

/// The contract of a base of any type.
fn contract_of(src: &Document) -> Result<Option<Id>> {
    src.header.get_id("contract")
}

/// Text C3: names the concrete cause why a posted document has no first event.
pub fn text_c3(ctx: &dyn module_sdk_ledger::BoundedReads, src: &Document) -> Result<String> {
    let name = repr(ctx, &src.id)?;
    let contract = contract_of(src)?;
    let contract_item = match contract {
        Some(c) => ctx.catalog_item_opt(&c)?,
        None => None,
    };
    let without_vat = match &contract_item {
        Some(c) => vat_mode(c)? == Some(ContractVatMode::None),
        None => false,
    };
    let cause = if let Some(c) = contract_item.as_ref().filter(|_| without_vat) {
        format!("договір «{}» укладено без ПДВ", c.name)
    } else if is_payment(ctx.app(), &src.doc_type)
        && !module_sdk_ledger::cash::is_customer_payment(src)?
    {
        "це не оплата від покупця, а інша операція з коштами".to_string()
    } else {
        "у документі немає операцій з ПДВ (ставка «Звільнено від ПДВ» чи «Без ПДВ — продавець не є платником ПДВ» або нульові суми ПДВ)"
            .to_string()
    };
    Ok(format!(
        "Документ «{name}» проведено, але першої події з ПДВ він не створює: {cause}. Податкова накладна на нього не складається (п. 187.1, 201.1 ПКУ)."
    ))
}

/// A money document whose operation gives its parties only roles outside a supply of goods or
/// services (a participant paid dividends, the Treasury, an employee, an accountable person, a
/// lender, a borrower, the bank of a deposit) is never a source of a tax invoice: the first event
/// of п. 187.1 ПКУ and the tax credit of п. 198.2 ПКУ arise from a payment for goods or services
/// (an advance of a supplier or a buyer). The item is left out of «Ввести на підставі» (no
/// «Податкова накладна» on a payment of dividends), with the reason given for `doc.new`. A payment
/// to a supplier or from a buyer, a lease (the lessor and the lessee supply the use of property)
/// and «Інша операція» (no role) keep the checks of the module.
fn outside_supplies(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<Option<String>> {
    if !is_payment(ctx.app(), &src.doc_type) {
        return Ok(None);
    }
    let roles = party::header_roles(ctx, src)?;
    let supply = |r: &&module_sdk_ledger::meta::PartyRole| {
        r.side.is_some()
            || [
                module_sdk_ledger::meta::PartyRole::LESSOR.code,
                module_sdk_ledger::meta::PartyRole::LESSEE.code,
            ]
            .contains(&r.code)
    };
    if roles.is_empty() && no_party(ctx, src)? {
        return Ok(Some(format!(
            "Документ «{}» — не оплата товарів чи послуг: сторони в ньому немає, податкова накладна на нього не складається (п. 187.1, 201.1 ПКУ).",
            repr(ctx, &src.id)?
        )));
    }
    if roles.is_empty() || roles.iter().any(supply) {
        return Ok(None);
    }
    let names = roles
        .iter()
        .map(|r| format!("«{}»", r.label))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(format!(
        "Документ «{}» — не оплата товарів чи послуг (сторона: {names}): податкова накладна на нього не складається (п. 187.1, 198.2, 201.1 ПКУ).",
        repr(ctx, &src.id)?
    )))
}

/// Whether the money moves between the holders of the organization (cash taken from the bank, a
/// transfer, a bank fee): neither a deal party nor the analytics of a corresponding account name
/// anybody.
fn no_party(ctx: &dyn module_sdk_ledger::BoundedReads, src: &Document) -> Result<bool> {
    Ok(party::deal_party_id(ctx.app(), src)?.is_none() && src.header.is_blank("corrSub1"))
}

/// Whether a money document pays a buyer: its party is on the side of the customers.
fn refunds_buyer(ctx: &dyn module_sdk_ledger::BoundedReads, src: &Document) -> Result<bool> {
    let roles = party::header_roles(ctx, src)?;
    let buyer = |r: &&module_sdk_ledger::meta::PartyRole| r.side == Some(PartySide::Customer);
    Ok(is_payment(ctx.app(), &src.doc_type) && roles.iter().any(buyer))
}

/// `TaxInvoice::based_on_check`.
pub fn tax_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<BasedOnCheck> {
    if let Some(text) = outside_supplies(ctx, src)? {
        return Ok(BasedOnCheck::not_applicable(text));
    }
    if let Some(text) = org_not_payer(ctx, src, "податкові накладні")? {
        return Ok(BasedOnCheck::unavailable(text));
    }
    if ctx.app().document_has(&src.doc_type, CONTRACTOR_ACT) {
        return of_contractor(ctx, src);
    }
    let contract = contract_of(src)?;
    let source = Source {
        doc: src,
        name: repr(ctx, &src.id)?,
        contract,
        contract_name: match contract {
            Some(c) => Some(repr(ctx, &c)?),
            None => None,
        },
    };
    if is_reverse_charge_source(ctx.app(), &src.doc_type) {
        return source.of_supplier(ctx);
    }
    if is_first_event_source(ctx.app(), &src.doc_type) {
        if let Some(text) = source.no_first_event(ctx)? {
            return Ok(BasedOnCheck::unavailable(text));
        }
        if !src.is_posted() {
            return Ok(BasedOnCheck::available()
                .needs_post()
                .reason(text_c1(&source.name)));
        }
    }
    Ok(BasedOnCheck::available())
}

/// An act of a natural person: only the services of a nonresident have a tax invoice of the
/// recipient, so the item is left out of the menu for the act of a resident.
fn of_contractor(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    act: &Document,
) -> Result<BasedOnCheck> {
    if nonresident_services(ctx, act)?.is_none() {
        return Ok(BasedOnCheck::not_applicable(NOT_NONRESIDENT));
    }
    let check = match reverse_charge_refusal(ctx, act)? {
        Some(text) => BasedOnCheck::unavailable(text),
        None => BasedOnCheck::available(),
    };
    Ok(check.label(REVERSE_CHARGE_LABEL))
}

/// The document a tax invoice is asked «на підставі», with the names its refusals say.
struct Source<'a> {
    doc: &'a Document,
    name: String,
    contract: Option<Id>,
    contract_name: Option<String>,
}

impl Source<'_> {
    /// A purchase or a payment to a supplier: only the recipient of the services of a nonresident
    /// draws up a tax invoice on it. Money given back to a buyer has no tax invoice either: it
    /// lowers the liabilities by an adjustment of the one drawn up on the prepayment.
    fn of_supplier(&self, ctx: &dyn module_sdk_ledger::BoundedReads) -> Result<BasedOnCheck> {
        let (src, name) = (self.doc, &self.name);
        if refunds_buyer(ctx, src)? {
            return Ok(BasedOnCheck::unavailable(text_refund(name)));
        }
        let Some(cp_id) = party::deal_party_id(ctx.app(), src)? else {
            return Ok(BasedOnCheck::unavailable(format!(
                "У документі «{name}» не вказано постачальника. Самостійно ПН на купівлю чи оплату складає лише отримувач послуг нерезидента (тип причини 14, п. 208.2 ПКУ)."
            )));
        };
        let cp = ctx.catalog_item_of(Counterparty::CODE, &cp_id)?;
        if is_nonresident(&cp)? {
            return self.of_nonresident(ctx, &cp);
        }
        if !module_sdk_ledger::vat::counterparty_vat_payer_on(&cp.data, src.date)? {
            return Ok(BasedOnCheck::unavailable(text_a3(&cp.name)));
        }
        if !is_purchase(ctx.app(), &src.doc_type) {
            return Ok(BasedOnCheck::unavailable(text_a2(&cp.name)).with_alternative(INCOMING));
        }
        let mut text = text_a1(&cp.name);
        if let Some(note) = registered_incoming(ctx, src)? {
            text.push(' ');
            text.push_str(&note);
        }
        Ok(BasedOnCheck::unavailable(text).with_alternative(INCOMING))
    }

    /// Goods come first: an import has no tax invoice, whatever the contract says about the place
    /// of supply of services (text B, пп. «в» п. 185.1, п. 187.8 ПКУ). Only then come services
    /// supplied outside Ukraine, which are not an object of VAT and get no type 14 (пп. «б» п.
    /// 185.1, п. 186.3, 208.2 ПКУ), as in `incoming_invoice`.
    fn of_nonresident(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        supplier: &CatalogItem,
    ) -> Result<BasedOnCheck> {
        let (src, name) = (self.doc, &self.name);
        if is_purchase(ctx.app(), &src.doc_type) {
            if !has_service_rows(ctx, src)? {
                let no_invoice = BasedOnCheck::unavailable(text_b(name));
                return Ok(with_customs(ctx, no_invoice));
            }
        } else {
            let services = match self.contract {
                Some(c) => {
                    supplied_by(ctx, &src.org, &Ref::new(supplier.id), &Ref::new(c))?
                        == Supplied::Services
                }
                None => false,
            };
            if !services {
                let text = text_b2(name, self.contract_name.as_deref());
                return Ok(BasedOnCheck::unavailable(text));
            }
        }
        if not_object::supplied_abroad(ctx, src)? {
            let text = not_object::no_reverse_charge_text(ctx, src)?;
            return Ok(BasedOnCheck::unavailable(text));
        }
        // One tax invoice of type 14 per first event (п. 187.1, 208.2 ПКУ).
        if src.is_posted()
            && let Some(text) = reverse_charge_refusal(ctx, src)?
        {
            return Ok(BasedOnCheck::unavailable(text).label(REVERSE_CHARGE_LABEL));
        }
        Ok(BasedOnCheck::available().label(REVERSE_CHARGE_LABEL))
    }

    /// Why a sale or a payment of a buyer gets no tax invoice (or no second one).
    fn no_first_event(&self, ctx: &dyn module_sdk_ledger::BoundedReads) -> Result<Option<String>> {
        let src = self.doc;
        // A supply that is not an object of VAT has no tax invoice (ст. 196, п. 201.1 ПКУ). A
        // payment under a contract «місце постачання за межами України» is not a first event
        // either: for its services because they are not an object, and for the goods of an export
        // contract because it is an advance (п. 187.1 «б» ПКУ).
        if not_object::all_rows_not_object(src)? {
            return Ok(Some(not_object::no_invoice_text(ctx, src)?));
        }
        let payment = is_payment(ctx.app(), &src.doc_type);
        if payment && not_object::supplied_abroad(ctx, src)? {
            return Ok(Some(not_object::no_payment_invoice_text(ctx, src)?));
        }
        if let Some(text) = issued_tax_invoice(ctx, src)? {
            return Ok(Some(text));
        }
        if payment && is_export(ctx, deal_key(ctx.app(), src)?)? {
            let export = match self.contract {
                Some(c) => module_sdk_ledger::core_catalogs::is_export_contract(ctx, &c)?,
                None => false,
            };
            let contract = self.contract_name.as_deref().filter(|_| export);
            return Ok(Some(text_c2(&self.name, contract)));
        }
        Ok(None)
    }
}

/// Whether the operation of the payment `src` settles with a party of the side `side`.
fn pays_side(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    side: PartySide,
) -> Result<bool> {
    let roles = party::header_roles(ctx, src)?;
    Ok(roles.iter().any(|r| r.side == Some(side)))
}

/// [`incoming_invoice`] on a payment: the supplier draws up a tax invoice on our advance, the first
/// event of the purchase (п. 187.1, 198.2 ПКУ). A payment of goods already received is not one, and
/// their tax invoice is registered on the receipt.
fn incoming_on_advance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<BasedOnCheck> {
    let name = repr(ctx, &src.id)?;
    let supplier = match party::deal_party_id(ctx.app(), src)? {
        Some(cp) if pays_side(ctx, src, PartySide::Supplier)? => {
            ctx.catalog_item_of(Counterparty::CODE, &cp)?
        }
        _ => {
            return Ok(BasedOnCheck::not_applicable(format!(
                "Документ «{name}» — не оплата постачальникові: вхідну податкову накладну за ним не реєструють (п. 198.6 ПКУ)."
            )));
        }
    };
    if is_nonresident(&supplier)? {
        return Ok(BasedOnCheck::not_applicable(format!(
            "Нерезидент {} податкових накладних не складає (п. 198.6, 208.2 ПКУ).",
            quoted(&supplier.name)
        )));
    }

    if let Some(text) = org_not_payer(ctx, src, "податкові накладні")? {
        return Ok(BasedOnCheck::unavailable(text));
    }
    if !module_sdk_ledger::vat::counterparty_vat_payer_on(&supplier.data, src.date)? {
        return Ok(BasedOnCheck::unavailable(text_a3(&supplier.name)));
    }

    if !src.is_posted() {
        return Ok(BasedOnCheck::available().needs_post().reason(format!(
            "Оплату «{name}» ще не проведено: ПН постачальника реєструють за проведеною передоплатою. Проведіть документ (Ctrl+Enter) і створіть вхідну ПН знову."
        )));
    }

    let entered = incoming_tax_invoice::entered_of(ctx, src)?;
    if let Some(text) = registered_twice(ctx, src, &entered)? {
        return Ok(BasedOnCheck::unavailable(text));
    }

    let advance = incoming_tax_invoice::purchase_remainder(ctx, src, entered)?;
    Ok(match advance {
        Some(advance) if advance.first_event.is_positive() => BasedOnCheck::available(),
        _ => BasedOnCheck::unavailable(format!(
            "Оплата «{name}» не є першою подією: товари чи послуги за нею вже отримано, або вони без ПДВ. ПН постачальника реєструйте на підставі надходження (п. 187.1, 198.2 ПКУ)."
        )),
    })
}

/// The refusal of another registration on an advance whose tax invoices take all of it.
fn registered_twice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
    entered: &[Document],
) -> Result<Option<String>> {
    let left = incoming_tax_invoice::purchase_remainder(ctx, src, entered.to_vec())?;
    if entered.is_empty() || left.is_some_and(|l| l.gross.is_positive()) {
        return Ok(None);
    }
    Ok(Some(format!(
        "За оплатою «{}» уже внесено вхідну податкову накладну {}: відкрийте її. Повторна реєстрація тієї самої ПН постачальника подвоїла б податковий кредит (п. 198.6 ПКУ).",
        repr(ctx, &src.id)?,
        names_of(ctx, entered)?
    )))
}

/// `IncomingTaxInvoice::based_on_check` (a purchase source, or an advance to a supplier).
pub fn incoming_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<BasedOnCheck> {
    if ctx
        .app()
        .document_has(&src.doc_type, Cap::MoneyPayment(HolderKind::Bank))
        || ctx
            .app()
            .document_has(&src.doc_type, Cap::MoneyPayment(HolderKind::Cash))
    {
        return incoming_on_advance(ctx, src);
    }
    if let Some(text) = outside_supplies(ctx, src)? {
        return Ok(BasedOnCheck::not_applicable(text));
    }
    if let Some(text) = org_not_payer(ctx, src, "податкові накладні")? {
        return Ok(BasedOnCheck::unavailable(text));
    }
    let doc_name = repr(ctx, &src.id)?;
    let Some(cp_id) = party::deal_party_id(ctx.app(), src)? else {
        return Ok(BasedOnCheck::available());
    };
    let cp = ctx.catalog_item_of(Counterparty::CODE, &cp_id)?;
    if is_nonresident(&cp)? {
        if has_service_rows(ctx, src)? && not_object::supplied_abroad(ctx, src)? {
            return Ok(BasedOnCheck::unavailable(
                not_object::no_reverse_charge_text(ctx, src)?,
            ));
        }
        if has_service_rows(ctx, src)? {
            return Ok(BasedOnCheck::unavailable(format!(
                "Нерезидент {} податкових накладних не складає. На його послуги, місце постачання яких — Україна, ПН типу 14 складаєте ви як отримувач (п. 208.2 ПКУ): створіть «Податкова накладна» на підставі документа «{doc_name}». Після реєстрації цієї ПН в ЄРПН податковий кредит виникає сам.",
                quoted(&cp.name)
            ))
            .with_alternative(TAX_INVOICE));
        }
        return Ok(with_customs(
            ctx,
            BasedOnCheck::unavailable(format!(
                "Імпорт від нерезидента {}: податковий кредит дає митна декларація, ПН нерезидент не складає (п. 187.8, 198.2 ПКУ). Створіть «Митна декларація (імпорт)» на підставі документа «{doc_name}».",
                quoted(&cp.name)
            )),
        ));
    }
    // The supplier's status on the date of the purchase.
    if !module_sdk_ledger::vat::counterparty_vat_payer_on(&cp.data, src.date)? {
        return Ok(BasedOnCheck::unavailable(format!(
            "Постачальник {} не є платником ПДВ на дату документа: податкової накладної не буде, податкового кредиту немає (п. 198.6 ПКУ).",
            quoted(&cp.name)
        )));
    }
    // The input VAT of a document that is not a purchase of its rows (`Cap::VatInput`).
    let (input_vat, purchase) = match module_sdk_ledger::vat::input::input_rows(ctx, src) {
        Some(input) => (input?.vat, false),
        None => (
            module_sdk_ledger::vat::supply::SupplyTotalsView::of(src)?.vat,
            true,
        ),
    };
    if !input_vat.is_positive() {
        let volume = if purchase {
            ": обсяг придбання входить до рядка 10.4 декларації за самим документом"
        } else {
            ""
        };
        return Ok(BasedOnCheck::unavailable(format!(
            "У документі «{doc_name}» немає ПДВ: податкового кредиту за ним не виникає, реєструвати вхідну ПН не потрібно{volume}."
        )));
    }
    if let Some(text) = registered_incoming_refusal(ctx, src)? {
        return Ok(BasedOnCheck::unavailable(text));
    }
    Ok(BasedOnCheck::available())
}

/// `TaxAdjustment::based_on_check` on a document that changes an invoiced supply or gives its money
/// back. Whether it lowered the first event is judged by drawing the adjustment up
/// (`generator::adjustment_on`).
fn adjustment_on_change(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<BasedOnCheck> {
    let name = repr(ctx, &src.id)?;
    let payment = ctx
        .app()
        .document_has(&src.doc_type, Cap::MoneyPayment(HolderKind::Bank))
        || ctx
            .app()
            .document_has(&src.doc_type, Cap::MoneyPayment(HolderKind::Cash));
    if payment && !pays_side(ctx, src, PartySide::Customer)? {
        return Ok(BasedOnCheck::not_applicable(format!(
            "Документ «{name}» — не повернення коштів покупцеві: податкової накладної продавця він не змінює (п. 192.1 ПКУ)."
        )));
    }
    if let Some(text) = org_not_payer(ctx, src, "розрахунки коригування")? {
        return Ok(BasedOnCheck::unavailable(text));
    }
    if !src.is_posted() {
        return Ok(BasedOnCheck::available().needs_post().reason(format!(
            "Документ «{name}» ще не проведено: розрахунок коригування складають за проведеною зміною. Проведіть документ (Ctrl+Enter) і створіть розрахунок коригування знову."
        )));
    }
    Ok(BasedOnCheck::available())
}

/// `TaxAdjustment::based_on_check` / `IncomingTaxAdjustment::based_on_check`: only a posted
/// (registered) invoice is adjusted.
pub fn adjustment(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    src: &Document,
) -> Result<BasedOnCheck> {
    let app = ctx.app();
    if [
        Cap::SupplyReturn(Side::Customer),
        Cap::SupplyPriceChange(Side::Customer),
        Cap::MoneyPayment(HolderKind::Bank),
        Cap::MoneyPayment(HolderKind::Cash),
    ]
    .into_iter()
    .any(|cap| app.document_has(&src.doc_type, cap))
    {
        return adjustment_on_change(ctx, src);
    }
    if src.is_posted() && incoming_tax_invoice::awaits(src)? {
        return Ok(BasedOnCheck::unavailable(format!(
            "Вхідну податкову накладну «{}» ще не зареєстровано в ЄРПН, тож розрахунок коригування до неї зареєструвати не можна (п. 192.1 ПКУ). Коли постачальник її зареєструє, вкажіть у ній «Дату реєстрації в ЄРПН».",
            repr(ctx, &src.id)?
        )));
    }
    if src.is_posted() || !matches!(src.doc_type.as_str(), TAX_INVOICE | INCOMING) {
        return Ok(BasedOnCheck::available());
    }
    let what = if src.doc_type == TAX_INVOICE {
        "Податкову накладну"
    } else {
        "Вхідну податкову накладну"
    };
    Ok(BasedOnCheck::available().needs_post().reason(format!(
        "{what} «{}» ще не проведено: розрахунок коригування складається лише до проведеної ПН. Проведіть її (Ctrl+Enter) і створіть розрахунок коригування знову.",
        repr(ctx, &src.id)?
    )))
}

/// The `reasonType` that `TaxInvoice::recalc` fills in while it is blank: a resident non-payer → 02
/// (п. 8 Порядку № 1307); a nonresident under an export contract with goods → 07 (пп. 195.1.1 ПКУ).
/// For a nonresident under a contract of an ordinary mode: services only → 21 (services with the
/// place of supply in Ukraine, п. 8, п. 12 абз. 5 Порядку № 1307; ЗІР 101.15 № 40031); no services
/// (goods handed over in Ukraine, or rows without an item, i.e. an advance whose goods are unknown)
/// → 02 «Неплатник» (п. 8, п. 12 абз. 1); with goods and services together the accountant splits
/// them (the generator draws up two invoices). Otherwise it stays blank (a VAT payer).
pub fn auto_reason_type(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<ReasonType>> {
    let h = TaxInvoiceHeader::F;
    let Some(cp) = doc.header.read(h.counterparty)? else {
        return Ok(None);
    };
    let Some(item) = ctx.catalog_item_opt(&cp.id())? else {
        return Ok(None);
    };
    if module_sdk_ledger::vat::counterparty_vat_payer_on(&item.data, doc.date)? {
        return Ok(None);
    }
    if !is_nonresident(&item)? {
        return Ok(Some(ReasonType::NonPayer));
    }
    let export_contract = match doc.header.read(h.contract)? {
        Some(c) => module_sdk_ledger::core_catalogs::is_export_contract(ctx, &c.id())?,
        None => false,
    };
    let goods = has_goods_rows(ctx, doc)?;
    if export_contract {
        return Ok(goods.then_some(ReasonType::Export));
    }
    Ok(match (goods, has_service_rows_of(ctx, doc)?) {
        (false, true) => Some(ReasonType::NonresidentBuyerServices),
        (_, false) => Some(ReasonType::NonPayer),
        (true, true) => None,
    })
}
