//! «Накладна на повернення», the default print form of «Повернення товарів від покупця»
//! (`trade.customer_return`) and «Повернення товарів постачальнику» (`trade.supplier_return`).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title with the direction of the return, number
//! and date; the supplier and buyer of the original delivery with their codes, tax status,
//! addresses and bank accounts; the contract, the original waybill (the basis of the return) and
//! the reason; the warehouse; the returned goods with units, quantities, prices and amounts without
//! VAT, the VAT and the total; the total in words; the persons who handed over and received the
//! goods, with places to sign (the director responsible for the operation signs for the
//! organization, and the counterparty's side receives under a power of attorney).
//!
//! The parties keep their roles from the original delivery: in a return from a buyer, the buyer
//! hands the goods back to the organization (the supplier); in a return to a supplier, the
//! organization (the buyer) hands them back to the supplier.
//!
//! Prints in Ukrainian, English (Return Note, an additional copy, Положення № 88 п. 1.4) or both; by
//! default in the «Мова документів» of the contract or the counterparty, as the waybill of the
//! delivery.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format, lang};

use crate::documents::codes::{CUSTOMER_RETURN, SUPPLIER_RETURN};
use crate::documents::common::{GOODS, VatMode, doc_vat_mode};
use crate::print::common::{
    POWER_OF_ATTORNEY, POWER_OF_ATTORNEY_EN, RESPONSIBLE_NOTE, RESPONSIBLE_NOTE_EN, Sums,
    contract_currency, contract_text_in, document_language, document_reference_in, document_totals,
    lines_table_in, no_vat_phrase, no_vat_phrase_en, party_of, purchase_no_vat_phrase,
    purchase_no_vat_phrase_en, read_tables, storekeeper_signature_in, vat_words_in, warehouse_of,
};

/// Code of the form.
pub const RETURN_WAYBILL: &str = "trade.return_waybill";

const TEMPLATE: &str = include_str!("../../../../templates/return_waybill.typ");

/// «Накладна на повернення».
pub struct ReturnWaybill;

/// What differs between the two directions of a return.
struct Direction {
    subtitle: (&'static str, &'static str),
    /// The header field of the original delivery.
    base_field: &'static str,
    supplier: Option<Party>,
    buyer: Option<Party>,
    /// The phrases for no VAT (Ukrainian, English).
    no_vat: (String, String),
    signatures: Value,
}

impl Direction {
    fn of(
        ctx: &PrintCtx<'_>,
        doc: &Document,
        org: Party,
        counterparty: Option<Party>,
        responsible: Option<&module_sdk_ledger::people::Signatory>,
    ) -> Result<Self> {
        let l = ctx.language();
        if doc.doc_type == CUSTOMER_RETURN {
            return Ok(Direction {
                subtitle: (
                    "(повернення товарів від покупця)",
                    "(goods returned by the buyer)",
                ),
                base_field: "sale",
                no_vat: (no_vat_phrase(ctx, doc)?, no_vat_phrase_en(ctx, doc)?),
                signatures: json!([
                    lang::blank_signature(l, "Здав(ла) (від покупця)", "Handed over by (Buyer)"),
                    storekeeper_signature_in(l, ("Прийняв(ла)", "Received by"), responsible),
                    lang::head_signature(l, "Від постачальника*", "For the Supplier*", &org),
                ]),
                supplier: Some(org),
                buyer: counterparty,
            });
        }
        Ok(Direction {
            subtitle: (
                "(повернення товарів постачальнику)",
                "(goods returned to the supplier)",
            ),
            base_field: "receipt",
            no_vat: (
                purchase_no_vat_phrase(ctx, doc, &org, counterparty.as_ref())?,
                purchase_no_vat_phrase_en(ctx, doc, &org, counterparty.as_ref())?,
            ),
            signatures: json!([
                storekeeper_signature_in(l, ("Здав(ла)", "Handed over by"), responsible),
                data::signature_with_note(
                    &lang::t(
                        l,
                        "Прийняв(ла) (від постачальника)",
                        "Received by (Supplier)",
                    ),
                    "",
                    &SignatoryName::BLANK,
                    &lang::t(l, POWER_OF_ATTORNEY, POWER_OF_ATTORNEY_EN),
                ),
                lang::head_signature(l, "Від покупця*", "For the Buyer*", &org),
            ]),
            supplier: counterparty,
            buyer: Some(org),
        })
    }
}

impl PrintForm for ReturnWaybill {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(RETURN_WAYBILL, "Накладна на повернення")
            .document(CUSTOMER_RETURN)
            .document(SUPPLIER_RETURN)
            .default_form()
            // Return Note for a nonresident; a primary document
            .multilingual()
            .primary_document()
    }

    fn default_language(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintLanguage> {
        match input {
            PrintInput::Document(doc) => document_language(ctx, doc, "contract"),
            // The form prints from a document only (`build` refuses the rest).
            PrintInput::Report { .. } | PrintInput::CatalogItem(_) => Ok(PrintLanguage::Uk),
        }
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Накладна на повернення» друкується з документа",
            ));
        };
        let l = ctx.language();
        let (title, title_en) = ("Накладна на повернення", "Return Note");
        let currency = contract_currency(ctx, doc, "contract")?;
        let org = ctx.organization_in(&doc.org, doc.date, currency.as_str())?;
        let counterparty = party_of(ctx, doc, "counterparty")?;
        let (warehouse, responsible) = warehouse_of(ctx, doc)?;
        let direction = Direction::of(ctx, doc, org, counterparty, responsible.as_ref())?;

        let mode = doc_vat_mode(ctx, doc)?;
        let with_vat = mode != VatMode::None;
        let lines = read_tables(ctx, doc, &[GOODS], mode)?;
        let sums = Sums::of(&lines, currency);
        let table = lines_table_in(l, &lines, ("Товар", "Goods"), with_vat, currency);
        let no_vat = (direction.no_vat.0.as_str(), direction.no_vat.1.as_str());

        let basis = match doc.header.get_id(direction.base_field)?.or(doc.based_on) {
            Some(id) => document_reference_in(l, ctx, &id)?,
            None => String::new(),
        };
        let reason = doc.header.text_of(
            "reason",
            &ctx.app().doc_field_label(&doc.doc_type, None, "reason"),
        )?;

        let data = json!({
            "frame": lang::document_frame(ctx, doc, title, title_en, true),
            "title": title,
            "titles": lang::title_lines(l, title, title_en, &doc.number, doc.date),
            "subtitle": lang::t(l, direction.subtitle.0, direction.subtitle.1),
            "number": doc.number,
            "date": format::date_long(doc.date),
            "supplier": direction.supplier,
            "buyer": direction.buyer,
            "parties": [
                [lang::t(l, "Постачальник", "Supplier"), &direction.supplier],
                [lang::t(l, "Покупець", "Buyer"), &direction.buyer],
            ],
            "info": [
                [lang::t(l, "Договір", "Contract"), contract_text_in(l, ctx, doc, "contract")?],
                [lang::t(l, "Підстава", "Basis"), basis],
                [lang::t(l, "Причина повернення", "Reason for the return"), reason],
                [lang::t(l, "Склад", "Warehouse"), warehouse],
            ],
            "currency": currency,
            "lines": table.to_json(),
            "count": lines.len(),
            "countLabel": lang::t(l, "Усього найменувань", "Total items"),
            "totals": document_totals(ctx, l, doc, &lines, sums, with_vat)?,
            "words": lang::text_value(lang::words(l, sums.total_cur())),
            "wordsLabel": lang::t(l, "Усього на суму", "Total amount"),
            "vatWords": lang::text_value(vat_words_in(l, &lines, sums, with_vat, no_vat)),
            "signatures": direction.signatures,
            "footnote": lang::t(l, RESPONSIBLE_NOTE, RESPONSIBLE_NOTE_EN),
            "comment": doc.comment,
            "commentLabel": lang::t(l, "Коментар", "Comment"),
        });
        Ok(PrintSource::new(
            TEMPLATE,
            data,
            lang::document_file_name(l, title, title_en, doc),
        ))
    }
}
