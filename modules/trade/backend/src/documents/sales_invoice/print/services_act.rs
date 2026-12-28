//! «Акт надання послуг» (виконаних робіт): a print form of «Реалізація товарів і послуг»
//! (`trade.sales_invoice`) for sales of services.
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, number and date; the contractor (the
//! organization) and the customer with codes, tax status, addresses and bank accounts; the
//! contract; the services with units, quantities, prices and amounts, VAT and the total; the total
//! in words; the statement that the services were rendered and accepted; positions and names of the
//! representatives of both parties with places to sign.
//!
//! The act lists the services of the sale; a sale of goods only has no act (`applies`).
//!
//! Prints in Ukrainian, English (Certificate of Completion, an additional copy and marked as one,
//! since the primary document keeps the Ukrainian text, Положення № 88 п. 1.4) or both side by
//! side; by default in the «Мова документів» of the contract or the counterparty, and bilingual for
//! a nonresident.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, lang, words};

use crate::documents::codes::SALES_INVOICE;
use crate::documents::common::{GOODS, SERVICES, doc_vat_mode};
use crate::print::common::{
    RESPONSIBLE_NOTE, RESPONSIBLE_NOTE_EN, Sums, add_hryvnias, all_not_object, contract_currency,
    contract_text, contract_text_en, document_language, hryvnias_of_table, lines_table_in,
    party_of, prints_vat, read_tables, services_only, totals_in, under_contract, vat_words_in,
};

/// Code of the form.
pub const SERVICES_ACT: &str = "trade.services_act";

const TEMPLATE: &str = include_str!("../../../../templates/services_act.typ");

/// «Акт надання послуг».
pub struct ServicesAct;

impl PrintForm for ServicesAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(SERVICES_ACT, "Акт надання послуг (виконаних робіт)")
            .document(SALES_INVOICE)
            // Certificate of Completion for a nonresident; a primary document, so
            // the English-only copy is an additional one (Положення № 88 п. 1.4)
            .multilingual()
            .primary_document()
    }

    /// A sale of services only (no goods) prints the act by default, not the waybill: a waybill
    /// documents the release of goods, rendered services are confirmed by an act.
    fn preferred_for(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        Ok(services_only(doc))
    }

    /// Goods are released by a waybill: a sale without services has nothing the act could confirm.
    /// A draft without rows is offered both forms.
    fn applies(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        Ok(doc.rows(GOODS).is_empty() || !doc.rows(SERVICES).is_empty())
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
                "«Акт надання послуг» друкується з документа",
            ));
        };
        let l = ctx.language();
        let (title, title_en) = ("Акт надання послуг", "Certificate of Completion");
        let currency = contract_currency(ctx, doc, "contract")?;
        let contractor = ctx.payee(doc, "contract", currency.as_str())?;
        let customer = party_of(ctx, doc, "counterparty")?;
        let mode = doc_vat_mode(ctx, doc)?;
        let lines = read_tables(ctx, doc, &[SERVICES], mode)?;
        let with_vat = prints_vat(mode, &lines);
        let no_vat = crate::print::common::no_vat_phrase(ctx, doc)?;
        let no_vat_en = crate::print::common::no_vat_phrase_en(ctx, doc)?;
        let sums = Sums::of(&lines, currency);
        let table = lines_table_in(
            l,
            &lines,
            (
                "Найменування послуги (роботи)",
                "Description of services (works)",
            ),
            with_vat,
            currency,
        );
        // The goods of the same sale are in its waybill: the act shows the hryvnias of its services.
        let recorded = hryvnias_of_table(doc, &[GOODS, SERVICES], SERVICES, currency)?;
        let mut totals = totals_in(l, &lines, sums, with_vat);
        add_hryvnias(ctx, l, doc, sums, recorded, &mut totals)?;
        let contract = contract_text(ctx, doc, "contract")?;
        let contract_en = contract_text_en(ctx, doc, "contract")?;
        let (preamble, preamble_en) =
            preamble(&contractor, customer.as_ref(), &contract, &contract_en);
        let vat = if all_not_object(&lines) {
            // п. 186.3 ПКУ: not «у т. ч. ПДВ: нуль»
            (
                "без ПДВ (не є об'єктом оподаткування, п. 186.3 ПКУ)".to_string(),
                "without VAT (not subject to VAT, paragraph 186.3 of the Tax Code of Ukraine)"
                    .to_string(),
            )
        } else if with_vat {
            (
                words::vat_words(sums.vat_cur()),
                words::vat_words_en(sums.vat_cur()),
            )
        } else {
            (no_vat.clone(), no_vat_en.clone())
        };
        let (statement, statement_en) = statement(lang::words_lower(sums.total_cur()), vat);

        let data = json!({
            "frame": lang::document_frame(ctx, doc, title, title_en, true),
            "title": title,
            "titles": lang::title_lines(l, title, title_en, &doc.number, doc.date),
            "subtitle": lang::t(l, "(виконаних робіт)", "(act of services rendered, works performed)"),
            "number": doc.number,
            "date": format::date_long(doc.date),
            "contractor": contractor,
            "customer": customer,
            "parties": [
                [lang::t(l, "Виконавець", "Contractor"), &contractor],
                [lang::t(l, "Замовник", "Customer"), &customer],
            ],
            "contract": lang::lines(l, &contract, &contract_en),
            "contractLabel": lang::t(l, "Договір", "Contract"),
            "currency": currency,
            "preamble": lang::text_value(lang::paragraphs(l, preamble, preamble_en)),
            "lines": table.to_json(),
            "count": lines.len(),
            "countLabel": lang::t(l, "Усього найменувань", "Total items"),
            "totals": totals,
            "words": lang::text_value(lang::words(l, sums.total_cur())),
            "wordsLabel": lang::t(l, "Усього на суму", "Total amount"),
            "vatWords": lang::text_value(vat_words_in(l, &lines, sums, with_vat, (&no_vat, &no_vat_en))),
            "statement": lang::text_value(lang::paragraphs(l, statement, statement_en)),
            "signatures": [
                lang::head_signature(l, "Від Виконавця*", "For the Contractor*", &contractor),
                lang::blank_signature(l, "Від Замовника", "For the Customer"),
            ],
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

/// Who signs the act, that the services were rendered, and under what contract; a customer or an
/// English name that is not found prints blank. (Ukrainian, English).
fn preamble(
    contractor: &Party,
    customer: Option<&Party>,
    contract: &str,
    contract_en: &str,
) -> (String, String) {
    let (customer, customer_en) = match customer {
        Some(c) => (c.name.as_str(), c.name_en.as_str()),
        None => ("", ""),
    };
    let mut uk = format!(
        "Ми, що нижче підписалися, представник Виконавця {}, з одного боку, і представник \
         Замовника {customer}, з другого боку, склали цей акт про те, що Виконавець надав, а \
         Замовник прийняв такі послуги (роботи)",
        contractor.name,
    );
    if !contract.is_empty() {
        uk.push_str(&format!(" {}", under_contract(contract)));
    }
    uk.push(':');
    let mut en = format!(
        "We, the undersigned, the representative of the Contractor {}, on the one part, and \
         the representative of the Customer {customer_en}, on the other part, have drawn up this \
         act certifying that the Contractor has rendered and the Customer has accepted the \
         following services (works)",
        contractor.name_en,
    );
    if !contract_en.is_empty() {
        en.push_str(&format!(" under {contract_en}"));
    }
    en.push(':');
    (uk, en)
}

/// The total of the act and its VAT in words, and that the services were rendered in full. The act
/// certifies the fact and the volume (ст. 9 Закону № 996-XIV): the program writes neither the
/// quality nor a waiver of claims for the parties. The arguments and the result are (Ukrainian,
/// English).
fn statement(total: (String, String), vat: (String, String)) -> (String, String) {
    (
        format!(
            "Загальна вартість наданих послуг (виконаних робіт) становить {}, {}. \
             Послуги надані (роботи виконані) в повному обсязі.",
            total.0, vat.0
        ),
        format!(
            "The total cost of the services rendered (works performed) is {}, {}. The \
             services have been rendered (works performed) in full.",
            total.1, vat.1
        ),
    )
}
