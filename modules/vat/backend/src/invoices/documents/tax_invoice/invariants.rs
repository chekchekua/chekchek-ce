//! The invariants of «Податкова накладна», checked on its structure
//! (`module_sdk_ledger::typed::DocInvariants`): the organization and the contract, the rows, the
//! sequential number, the recipient and the reason type, the rates of the rows by the reason type,
//! the codes of a consolidated tax invoice and the customs declaration of an export. A tax invoice
//! frozen by ЄРПН cannot be changed. The pipeline runs them on posting with the generic checks and
//! reports every error at once (1001).

use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, Kind, TypedRow};
use module_sdk_ledger::vat::{VatRate, VatRateKind};

use super::{TaxInvoice, TaxInvoiceHeader, contractor_act};
use crate::domain::text::quoted;
use crate::model::codes::Consolidated;
use crate::model::reasons::ReasonType;

use crate::invoices::documents::common::{already_posted, check_contract, check_vat_payer};
use crate::invoices::documents::numbering;
use crate::invoices::documents::rows::{self, InvoiceRow, InvoiceTables, ROWS};
use crate::invoices::registers::erpn;

/// The document is read as a draft (the reading of the hand-written checks, `read_draft`): its
/// errors come with the generic ones.
impl DocInvariants for TaxInvoice {
    type Reading = DocDraft<TaxInvoice>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let own = errors.len();
        let (h, date) = (&doc.header, doc.doc.date);
        check_vat_payer(ctx, &doc.doc.org, date, errors)?;
        check_contract(ctx, &doc.doc.org, h.contract, h.counterparty, errors)?;
        // A free supply (Порядок № 1307 п. 15, ЗІР 101.16 № 40195) takes the recipient's tax
        // invoice at the zero price: every row has its quantity and a price of zero; the volume of
        // a free supply goes into a tax invoice of type 15 (п. 188.1 ПКУ).
        let free = !doc.tables.goods.is_empty()
            && doc.tables.goods.iter().all(|r| {
                r.price.is_some_and(|p| p.is_zero())
                    && r.qty.is_some_and(|q| !q.is_negative() && !q.is_zero())
            });
        rows::check_rows_of(
            doc.tables.goods.iter(),
            if free {
                rows::Change::Zero
            } else {
                rows::Change::Positive
            },
            errors,
        );
        rows::check_codes(ctx, doc.tables.goods.iter(), errors)?;
        numbering::validate(ctx, &doc.doc, errors)?;
        check_recipient(doc, ctx, errors)?;
        errors.extend(contractor_act::other_supplier(ctx, &doc.doc)?);
        if errors.len() == own {
            erpn::check_unchanged(ctx, &doc.doc, "Податкову накладну")?;
        }
        Ok(())
    }
}

/// The recipient and the reason type, the rates of the rows, the consolidated tax invoice, the
/// customs declaration.
fn check_recipient(
    doc: &DocDraft<TaxInvoice>,
    ctx: &dyn module_sdk_ledger::BoundedReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let buyer = Buyer::of(doc, ctx)?;
    let rates: Vec<Option<VatRate>> = doc.tables.goods.iter().map(|r| r.vat_rate).collect();

    check_reason_of_buyer(doc, &buyer, errors)?;
    check_exempt_apart(&rates, errors);
    check_rates_of_reason(doc.header.reason_type, &rates, &buyer, errors);
    check_consolidated(doc, errors);
    check_customs_declaration(doc, errors);
    Ok(())
}

/// The recipient of the tax invoice by its card; no card for the invoice without a counterparty.
struct Buyer {
    card: Option<CatalogItem>,
    nonresident: bool,
    /// The invoice is posted already.
    posted: bool,
}

impl Buyer {
    fn of(doc: &DocDraft<TaxInvoice>, ctx: &dyn module_sdk_ledger::BoundedReads) -> Result<Buyer> {
        let Some(counterparty) = doc.header.counterparty else {
            return Ok(Buyer {
                card: None,
                nonresident: false,
                posted: false,
            });
        };
        let card = ctx.catalog_item_of(Counterparty::CODE, &counterparty.id())?;
        // A malformed stored kind is an error naming the field.
        let kind = card.data.read(CounterpartyData::F.kind)?;
        Ok(Buyer {
            nonresident: kind == Some(CounterpartyKind::Nonresident),
            card: Some(card),
            posted: already_posted(ctx, &doc.doc)?,
        })
    }
}

/// Checks that the reason type (or its absence) suits the recipient.
fn check_reason_of_buyer(
    doc: &DocDraft<TaxInvoice>,
    buyer: &Buyer,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (h, f) = (&doc.header, TaxInvoiceHeader::F);
    let reason = h.reason_type;
    // The buyer's status on the date of the tax invoice (dated card data).
    let payer_on = |item: &CatalogItem| {
        module_sdk_ledger::vat::counterparty_vat_payer_on(&item.data, doc.doc.date)
    };
    // One consolidated tax invoice to all the non-payers of the month (п. 201.4 абз. 4 ПКУ, п. 19
    // Порядку № 1307): «Неплатник», no counterparty.
    let to_non_payers =
        h.consolidated == Some(Consolidated::Continuous) && reason == Some(ReasonType::NonPayer);

    match &buyer.card {
        None if to_non_payers => {}
        None if !reason.is_some_and(ReasonType::own_recipient) => errors.push(f.counterparty.error(
            "Вкажіть отримувача (покупця). Без отримувача складається лише ПН, отримувачем якої є сам платник (типи причини 03–06, 08–10, 13, 15)",
        )),
        Some(item) if !payer_on(item)? && reason.is_none() => {
            let suggestion = if buyer.nonresident {
                "07 — товари на експорт, 02 — товари нерезидентові, передані в Україні без вивезення, 21 — послуги нерезиденту з місцем постачання в Україні"
            } else {
                "наприклад, 02 — постачання неплатнику"
            };
            errors.push(f.reason_type.error(
                format!(
                    "Контрагент {} не є платником ПДВ: вкажіть тип причини ({suggestion})",
                    quoted(&item.name)
                ),
            ));
        }
        // A VAT payer gets the tax invoice with its own details and registers the tax credit by it
        // (п. 198.6, 201.1 ПКУ; Порядок № 1307, п. 8, 12).
        Some(item)
            if payer_on(item)? && reason == Some(ReasonType::NonPayer) =>
        {
            errors.push(f.reason_type.error(
                format!(
                    "Покупець {} — платник ПДВ: ПН видається йому з його реквізитами, тип причини 02 лише для неплатників (п. 8, 12 Порядку № 1307). Очистіть тип причини",
                    quoted(&item.name)
                ),
            ));
        }
        // Type 07 is for goods exported to a nonresident buyer (пп. 195.1.1 ПКУ; Порядок № 1307,
        // п. 8); a resident buyer gets the tax invoice.
        Some(item)
            if reason == Some(ReasonType::Export) && !buyer.nonresident =>
        {
            errors.push(f.reason_type.error(
                format!(
                    "Покупець {} — резидент: тип причини 07 ставлять лише на товари, вивезені нерезиденту за межі митної території України (пп. 195.1.1 ПКУ, п. 8 Порядку № 1307). {}",
                    quoted(&item.name),
                    if payer_on(item)? {
                        "Очистіть тип причини: платнику ПН видається"
                    } else {
                        "Для неплатника оберіть тип 02"
                    }
                ),
            ));
        }
        // Type 21 is for services supplied in Ukraine to a nonresident: the file then names the
        // conditional ІПН, so a resident payer would lose the tax credit (п. 198.6 ПКУ).
        Some(item)
            if reason == Some(ReasonType::NonresidentBuyerServices)
                && !buyer.nonresident
                && !buyer.posted =>
        {
            errors.push(f.reason_type.error(
                format!(
                    "Покупець {} — резидент: тип причини 21 ставлять лише на послуги нерезиденту з місцем постачання в Україні (п. 8 Порядку № 1307). {}",
                    quoted(&item.name),
                    if payer_on(item)? {
                        "Очистіть тип причини: платнику ПН видається"
                    } else {
                        "Для неплатника оберіть тип 02"
                    }
                ),
            ));
        }
        _ => {}
    }
    Ok(())
}

fn check_exempt_apart(rates: &[Option<VatRate>], errors: &mut Vec<FieldError>) {
    let exempt = rates
        .iter()
        .filter(|r| **r == Some(VatRate::Exempt))
        .count();
    if exempt > 0 && exempt < rates.len() {
        errors.push(FieldError::new(
            ROWS,
            "Операції, звільнені від оподаткування, оформлюються окремою податковою накладною (п. 17 Порядку № 1307): рядки «Без ПДВ» не поєднуються з іншими ставками",
        ));
    }
}

/// Checks the rates of the rows against the reason type.
fn check_rates_of_reason(
    reason: Option<ReasonType>,
    rates: &[Option<VatRate>],
    buyer: &Buyer,
    errors: &mut Vec<FieldError>,
) {
    let f = TaxInvoiceHeader::F;
    match reason {
        Some(ReasonType::NonresidentServices) => {
            if !buyer.nonresident {
                errors.push(f.counterparty.error(
                    "ПН типу 14 складає отримувач послуг від нерезидента (п. 208.2 ПКУ): вкажіть контрагента-нерезидента",
                ));
            }
            // 20 or 7 %: 14 % is for agricultural goods only (пп. «г» п. 193.1 ПКУ), the
            // return has lines 6.1 / 6.2 and 13.1 / 13.2 only
            require_rates(
                rates,
                "послуги нерезидента оподатковуються за ставкою 20 % або 7 % (п. 208.2, п. 193.1 ПКУ)",
                |r| matches!(r, Some(VatRate::Twenty | VatRate::Seven)),
                errors,
            );
        }
        Some(ReasonType::Export) => {
            // An export is taxed at 0 % (пп. 195.1.1, код 901) or is exempt: scrap, re-export,
            // cultural values (п. 23 підрозд. 2 розд. XX, п. 206.5, 210.7 ПКУ; код 903, line 2.2 of
            // the return, Порядок № 21 розд. V п. 3 пп. 3).
            require_rates(
                rates,
                "експорт товарів оподатковується за нульовою ставкою (пп. 195.1.1 ПКУ, код 901) або звільнений від оподаткування (код 903)",
                |r| r.is_some_and(|r| r.kind() == VatRateKind::Zero || r == VatRate::Exempt),
                errors,
            );
        }
        Some(ReasonType::ExportSpecial) => {
            // Under п. 97.2 підрозд. 2 розд. XX ПКУ, a payer of пп. «а» applies 0 %, and the others
            // apply the rates of the customs territory, 20 % or 14 % (пп. «а», «г» п. 193.1), with
            // lines 2.3.1–2.3.3.
            require_rates(
                rates,
                "вивезення окремих видів товарів у митному режимі експорту оподатковується за ставкою 0 % (код 901), 20 % або 14 % (пп. 97.2 п. 97 підрозд. 2 розд. XX ПКУ)",
                |r| {
                    matches!(
                        r,
                        Some(VatRate::ZeroExport | VatRate::Twenty | VatRate::Fourteen)
                    )
                },
                errors,
            );
        }
        // The other types (and a buyer that is a VAT payer) never take the export rate.
        Some(_) | None => {
            if let Some(i) = rates.iter().position(|r| *r == Some(VatRate::ZeroExport)) {
                errors.push(f.reason_type.error(
                    format!(
                        "Рядок {} має ставку 0 % для експорту (код 901): така ПН складається з типом причини 07 (22 — окремі види товарів у митному режимі експорту) і покупцю не видається (п. 16 Порядку № 1307)",
                        i + 1
                    ),
                ));
            }
        }
    }
}

/// Reports with `text` every row whose rate `suits` refuses.
fn require_rates(
    rates: &[Option<VatRate>],
    text: &str,
    suits: impl Fn(Option<VatRate>) -> bool,
    errors: &mut Vec<FieldError>,
) {
    for (i, rate) in rates.iter().enumerate() {
        if !suits(*rate) {
            errors.push(
                InvoiceTables::F
                    .goods
                    .row_error(i, InvoiceRow::F.vat_rate, text),
            );
        }
    }
}

/// Checks the code of the consolidated tax invoice (Порядок № 1307, п. 11).
fn check_consolidated(doc: &DocDraft<TaxInvoice>, errors: &mut Vec<FieldError>) {
    let (f, date) = (TaxInvoiceHeader::F, doc.doc.date);
    let reason = doc.header.reason_type;
    match doc.header.consolidated {
        None => {}
        Some(Consolidated::NonBusiness | Consolidated::PartialUse)
            if !reason.is_some_and(ReasonType::non_business) =>
        {
            errors.push(f.consolidated.error(
                "Коди ознаки 1 і 2 зведеної ПН (п. 198.5, 199.1 ПКУ) — лише з типами причини 04, 06, 08–10, 13 (п. 11 Порядку № 1307)",
            ))
        }
        Some(Consolidated::MinBase) if reason != Some(ReasonType::MinBase) => {
            errors.push(f.consolidated.error(
                "Код ознаки 3 (зведена ПН на перевищення ціни придбання над ціною постачання, п. 15 Порядку № 1307) ставиться лише з типом причини 15",
            ))
        }
        Some(Consolidated::Continuous)
            if !(reason.is_none() || reason == Some(ReasonType::NonPayer)) =>
        {
            errors.push(f.consolidated.error(
                "Код ознаки 4 — зведена ПН на безперервне (ритмічне) постачання (п. 201.4 ПКУ, п. 19 Порядку № 1307): складається покупцю — платнику без типу причини або неплатникам з типом 02",
            ))
        }
        Some(Consolidated::Continuous) if Period::of(date).last_day() != date => {
            errors.push(FieldError::new(
                "date",
                "Зведена ПН на безперервне постачання складається не пізніше останнього дня місяця, у якому відбувалися постачання (п. 201.4 ПКУ): поставте дату — останній день місяця",
            ))
        }
        Some(
            Consolidated::NonBusiness
            | Consolidated::PartialUse
            | Consolidated::MinBase
            | Consolidated::Continuous,
        ) => {}
    }
}

fn check_customs_declaration(doc: &DocDraft<TaxInvoice>, errors: &mut Vec<FieldError>) {
    let (h, f) = (&doc.header, TaxInvoiceHeader::F);
    if let Some(md_number) = h.customs_declaration_number.as_deref().map(str::trim)
        && !md_number.is_empty()
        && !module_sdk_ledger::vat::customs_number_ok(md_number)
    {
        errors.push(
            f.customs_declaration_number
                .error(module_sdk_ledger::vat::CUSTOMS_NUMBER_FORMAT),
        );
    }
    if let Some(md) = h.customs_declaration_date
        && md > doc.doc.date
    {
        errors.push(f.customs_declaration_date.error(
            "Дата митної декларації не може бути пізнішою за дату ПН: ПЗ при експорті виникають на дату оформлення МД (п. 187.1 ПКУ)",
        ));
    }
}
