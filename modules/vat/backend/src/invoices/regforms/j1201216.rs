//! J1201216 «Розрахунок коригування кількісних і вартісних показників до податкової накладної»
//! (додаток 2 до ПН) from an issued `vat.tax_adjustment` (наказ Мінфіну № 1307).
//!
//! * `HERPN`: the buyer registers the adjustment (a decrease for a VAT-payer buyer of an invoice
//!   given to it, п. 192.1 абз. 5 ПКУ); `HERPN0`: the supplier does (an increase, or a decrease of
//!   an invoice that was not given to the buyer);
//! * `HPODFILL`, `HPODNUM`: date and sequential number of the adjusted tax invoice;
//! * розділ А with signs (`R001G03` VAT; `R02G9`, `R02G111`, `R03G14` VAT at 20 / 7 / 14 %;
//!   `R01G9`, `R01G111`, `R01G14` volumes at 20 / 7 / 14 %; `R006G03`, `R007G03` codes 901, 902;
//!   `R01G11` code 903; in the adjustment `R01G9` is the volume at 20 %);
//! * розділ Б by п. 23 Порядку № 1307 ([`groups`]): every row of the document is a group of
//!   correction (2.2) with one reason code (2.1: 101 price, 102 quantity, 103 return of goods or of
//!   an advance, 104 nomenclature, 201 free supply, 301 correction of an error). The group has the
//!   current row of the invoice with «−» in every column (графа 1 holds its number) and the new row
//!   with the corrected indicators (a new number). It gives the quantity in графи 7–8 (codes other
//!   than 101) or the price in графи 9–10 (code 101, [`groups::value_change`]). A row with no row
//!   of the invoice to correct is the signed change. An adjustment of a consolidated invoice of
//!   п. 198.5 / 199.1 ПКУ by the invoices repeats the rows of that invoice: the volume and the VAT
//!   with «грн», no quantity, price or codes ([`groups::by_invoices`]).

use std::collections::BTreeMap;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::{
    Dec2, Int, J1201216 as K, J1201216Code, J1201216Required, Number,
};
use module_sdk_ledger::xml::{Check, FillRequest, Filled, FormPackage};

use super::{
    BlankValues, Cards, InvoiceBlank, Parties, Purpose, Supply, XmlParty, codes_of,
    consolidated_code, exempt_only, export_contract, form_code, form_serial, imported, number_code,
    parties_of, serial_box, source_document, unit_of,
};
use crate::invoices::documents::rows::{
    AdjustmentRow, InvoicePrice, InvoiceRow, ROWS, exemption_norm, goods_columns,
    names_exemption_norm, of_excess, row_qty,
};
use crate::invoices::documents::tax_adjustment::{
    Adjusted, TaxAdjustmentHeader, adjusted, decreases_credit, earlier_of_redundant, groups,
    is_redundant, row_sign,
};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE, numbering};
use crate::invoices::registers::erpn::requisites::Requisites;
use crate::invoices::registers::erpn::submission;
use crate::model::codes::{AdjustmentReason, RowReason};
use crate::model::rates::invoice_rate_code;
use crate::model::reasons::{self, ReasonType};
use module_sdk_ledger::kinds::{Contract, Counterparty, CounterpartyBranch};
use module_sdk_ledger::typed::{Ref, TypedRow};

/// The reason type of an adjustment to a redundant tax invoice (Порядок № 1307 п. 25: «зазначається
/// тип причини 20»).
pub const REDUNDANT_REASON: &str = "20";
/// Code of the form.
pub const FORM: &str = "J1201216";
/// The form of an individual who is a VAT payer (the same structure; `HTIN` is the РНОКПП).
pub const FORM_F: &str = "F1201216";

/// The package of the form `code` (J… or F…).
pub fn package_of(code: &str) -> FormPackage {
    let package = FormPackage::new(code)
        .title("Розрахунок коригування до податкової накладної")
        .norm("Наказ Мінфіну від 31.12.2015 № 1307 (додаток 2 до ПН); п. 192.1, 201.10 ПКУ")
        .periods(&[module_sdk_ledger::xml::InYear::Month])
        .per_document(TAX_ADJUSTMENT)
        // The ZIP of a month for M.E.Doc (`regforms.documents.export`).
        .monthly_batch()
        .check(Check::new(
            "R001G03 = R02G9 + R02G111 + R03G14",
            "Розділ А: сума коригування ПДВ = коригування ПДВ за ставками 20, 7 і 14 %",
        ))
        .check(Check::new(
            "R001G03 = sum(RXXXXG11_10)",
            "Сума коригування ПДВ розділу А = сумі графи 14 розділу Б",
        ));
    super::cells::of_adjustment(super::filed_by_vat_payers(package, code))
}

/// The form package of a legal entity.
pub fn package() -> FormPackage {
    package_of(FORM)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(module_sdk_ledger::xml::registry::form(
        package_of(FORM),
        fill,
    ));
    m.contribute::<module_sdk_ledger::xml::RegForms>(module_sdk_ledger::xml::registry::form(
        package_of(FORM_F),
        fill,
    ));
}

/// The stored rate code of a row (графа 8), `""` if blank.
fn rate_of(row: &Row) -> Result<String> {
    Ok(row
        .read(InvoiceRow::F.vat_rate)?
        .map(|r| r.code().to_string())
        // saturate: a row without a rate has no code
        .unwrap_or_default())
}

/// The reason code of a row (графа 2.1): the row's own code or that of the header reason.
pub fn row_reason(row: &Row, header_reason: Option<AdjustmentReason>) -> Result<RowReason> {
    if let Some(own) = row.read(AdjustmentRow::F.reason_code)? {
        return Ok(own);
    }
    match header_reason {
        Some(AdjustmentReason::Return | AdjustmentReason::AdvanceRefund) => Ok(RowReason::Return),
        Some(AdjustmentReason::Price) => Ok(RowReason::Price),
        Some(AdjustmentReason::Qty) => Ok(RowReason::Qty),
        Some(AdjustmentReason::Nomenclature) => Ok(RowReason::Nomenclature),
        Some(AdjustmentReason::Error | AdjustmentReason::HeaderError) => Ok(RowReason::Error),
        Some(AdjustmentReason::ExportBeforeDeclaration) => Ok(RowReason::ExportBeforeDeclaration),
        Some(AdjustmentReason::ExportToDeclaration) => Ok(RowReason::ExportToDeclaration),
        Some(AdjustmentReason::ExportZeroRate) => Ok(RowReason::ExportZeroRate),
        Some(AdjustmentReason::Other) | None => Err(Error::field(
            TaxAdjustmentHeader::F.reason.name(),
            "Для причини «Інша причина» вкажіть у рядках код причини коригування (101–104, 201, 301): без нього ЄРПН не прийме розрахунок",
        )),
    }
}

/// The values of J1201216 for the adjustment of the request.
pub fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let doc = source_document(ctx, req, TAX_ADJUSTMENT, "Розрахунок коригування")?;
    let filled = values(ctx, &doc, req.form.as_str(), Purpose::Xml).map(BlankValues::filled)?;
    let counterparty = doc
        .header
        .read(TaxAdjustmentHeader::F.counterparty)?
        .map(|c| c.id());
    Ok(
        match super::nonresident_without_country(ctx, counterparty)? {
            Some(msg) => filled.error(super::NONRESIDENT_COUNTRY_FIELD, msg),
            None => filled,
        },
    )
}

/// The sign of the changes of an adjustment: «+» for an increase, «−» for a decrease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sign {
    Plus,
    Minus,
}

impl Sign {
    fn of(increase: bool) -> Self {
        if increase { Sign::Plus } else { Sign::Minus }
    }

    fn amount(self, a: Amount) -> Amount {
        match self {
            Sign::Plus => a,
            Sign::Minus => -a,
        }
    }

    fn number(self, n: Number) -> Number {
        match self {
            Sign::Plus => n,
            Sign::Minus => Number::from(-n.decimal()),
        }
    }
}

/// The values of the form of the adjustment `doc` (`form`: J1201216 or F1201216). The file for ЄРПН
/// ([`fill`]) and the printed copy (`crate::invoices::documents::tax_adjustment::print`) are made
/// from them.
pub fn values(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    form: &str,
    purpose: Purpose,
) -> Result<BlankValues<K>> {
    let code: J1201216Code = form_code(form)?;
    let invoice = CorrectedInvoice::of(ctx, doc)?;
    let serial = form_serial(doc);
    if purpose == Purpose::Xml {
        if serial.is_none() {
            return Err(Error::field(
                numbering::SERIAL,
                "Порядковий номер РК має бути цілим числом від 1 до 9 999 999",
            ));
        }
        if invoice.serial.is_none() {
            return Err(Error::field(
                TaxAdjustmentHeader::F.tax_invoice.name(),
                "Порядковий номер податкової накладної, що коригується, не визначено",
            ));
        }
    }

    let Requisites { parties, signatory } = super::requisites(ctx, doc, purpose)?;
    let mut f = K::new(J1201216Required {
        HNUM: serial_box(serial),
        HPODFILL: invoice.date,
        HPODNUM: serial_box(invoice.serial),
        HNAMESEL: parties.seller.name.clone(),
        HNAMEBUY: parties.buyer.name.clone(),
        HKSEL: parties.seller_ipn(),
        HKBUY: parties.buyer_ipn(),
    });
    let earlier = earlier_of_redundant(ctx, doc)?;
    if earlier.is_none() && invoice.registered_by_buyer(ctx, doc)? {
        f.HERPN = true;
    } else {
        f.HERPN0 = true;
    }
    f.put_kind(invoice.consolidated, exempt_only(doc.rows(ROWS))?);
    f.put_reason(invoice.reason);
    put_redundant(ctx, &mut f, doc, parties.seller.branch)?;
    put_export(ctx, &mut f, doc, &invoice)?;
    // The number of the adjustment is made as that of the tax invoice (Порядок № 1307 п. 6, 21).
    f.HNUM1 = invoice.code.map(Int::from);
    f.HPODNUM1 = invoice.code.map(Int::from);
    f.HPODNUM2 = parties.seller.branch.map(Int::from);
    f.HFILL = Some(doc.date);
    f.put_parties(&parties);
    f.put_signatory(signatory);
    if let Some(earlier) = &earlier {
        // Sections А and Б stay blank (Порядок № 1307 п. 25 абз. 9).
        f.R0302G1D = Some(earlier.date);
        f.R0302G2 = positive_serial(numbering::serial_of(earlier)).map(Int::from);
        f.R0302G3 = invoice.code.map(Int::from);
        f.R0302G4 = parties.seller.branch.map(Int::from);
        f.R0302G5 = registration_number(ctx, &earlier.id)?;
    } else {
        put_section_a(&mut f, doc)?;
        put_section_b(ctx, &mut f, doc, invoice.by_invoices, purpose)?;
        if names_exemption_norm(ctx, doc)? {
            let own = doc.header.read(TaxAdjustmentHeader::F.benefit_norm)?;
            f.R003G10S = own.or_else(|| invoice.benefit_norm.clone());
        }
    }
    let mut warnings = super::j1201016::requisite_warnings(ctx, doc)?;
    warnings.extend(super::changed_party_warnings(ctx, doc)?);
    Ok(BlankValues {
        form: f,
        code,
        doc_count: serial,
        blank_table: earlier.is_some(),
        warnings,
    })
}

/// Whether the adjustment `doc` corrects an error in the header of its invoice (Порядок № 1307
/// п. 22).
fn corrects_header(doc: &Document) -> Result<bool> {
    Ok(doc.header.read(TaxAdjustmentHeader::F.reason)? == Some(AdjustmentReason::HeaderError))
}

/// The tax invoice whose codes of the parties the adjustment `doc` repeats: ЄРПН finds the invoice
/// by them, and only an adjustment of the header writes one of them otherwise («всі правильно
/// заповнені реквізити податкової накладної повторюються», Порядок № 1307 п. 22). `None` for such
/// an adjustment, for one to an invoice of the previous program and for any other document.
pub(super) fn invoice_of_codes(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Option<Box<Document>>> {
    if doc.doc_type != TAX_ADJUSTMENT || corrects_header(doc)? {
        return Ok(None);
    }
    Ok(match adjusted(ctx, doc)? {
        Some(Adjusted::Invoice(invoice)) => Some(invoice),
        Some(Adjusted::Previous(_)) | None => None,
    })
}

/// The supply that the adjustment `doc` corrects.
pub(super) fn supply(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Supply> {
    let invoice = CorrectedInvoice::of(ctx, doc)?;
    Ok(Supply {
        counterparty: invoice.counterparty,
        branch: match doc.header.read(TaxAdjustmentHeader::F.buyer_branch)? {
            Some(corrected) if corrects_header(doc)? => Some(corrected),
            _ => invoice.branch,
        },
        reason: invoice.reason,
        date: invoice.date,
    })
}

/// The parties of the adjustment `doc`: the names by the cards on its own date (it is drawn up in
/// the order of a tax invoice, Порядок № 1307 п. 21), and the codes and the numbers of the branches
/// as in the invoice it corrects ([`invoice_of_codes`]).
pub(super) fn parties(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    cards: Cards<'_>,
    purpose: Purpose,
) -> Result<Parties> {
    let parties = parties_of(ctx, &doc.org, supply(ctx, doc)?, cards, purpose)?;
    let Some(invoice) = invoice_of_codes(ctx, doc)? else {
        return Ok(parties);
    };
    let of_invoice = super::requisites(ctx, &invoice, Purpose::Print)?.parties;
    Ok(Parties {
        seller: XmlParty {
            name: parties.seller.name,
            ..of_invoice.seller
        },
        buyer: XmlParty {
            name: parties.buyer.name,
            ..of_invoice.buyer
        },
    })
}

/// The tax invoice that an adjustment corrects: one of this program, or one of the previous program
/// named by its number and date. The latter counts as an ordinary tax invoice to the recipient of
/// the adjustment.
struct CorrectedInvoice {
    date: Date,
    serial: Option<u32>,
    counterparty: Option<Ref<Counterparty>>,
    /// The branch of the buyer: for an invoice of the previous program, the party of the contract.
    branch: Option<Ref<CounterpartyBranch>>,
    /// The type of reason it was not given to the buyer.
    reason: Option<ReasonType>,
    /// The code of a consolidated invoice.
    consolidated: Option<u32>,
    /// The second part of its number.
    code: Option<u32>,
    contract: Option<Ref<Contract>>,
    /// The norm of an exemption without a code of the handbooks.
    benefit_norm: Option<String>,
    /// The date and the number of its customs declaration.
    customs_declaration: (Option<Date>, Option<String>),
    /// Its rows are the invoices of the supplies (Порядок № 1307 п. 16), and so are the rows of the
    /// adjustment (п. 21, 23).
    by_invoices: bool,
}

impl CorrectedInvoice {
    fn of(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Self> {
        let a = TaxAdjustmentHeader::F;
        match adjusted(ctx, doc)? {
            None => Err(Error::field(
                a.tax_invoice.name(),
                "Не вказано податкову накладну, що коригується: оберіть ПН або заповніть номер і дату ПН попередньої програми",
            )),
            Some(Adjusted::Invoice(invoice)) if invoice.doc_type != TAX_INVOICE => {
                Err(Error::field(
                    a.tax_invoice.name(),
                    "Розрахунок коригування складається до податкової накладної",
                ))
            }
            Some(Adjusted::Invoice(invoice)) => {
                let h = TaxInvoiceHeader::F;
                Ok(Self {
                    date: invoice.date,
                    serial: positive_serial(numbering::serial_of(&invoice)),
                    counterparty: invoice.header.read(h.counterparty)?,
                    branch: invoice.header.read(h.buyer_branch)?,
                    reason: invoice.header.read(h.reason_type)?,
                    consolidated: consolidated_code(&invoice)?,
                    code: number_code(invoice.header.read(h.reason_type)?, invoice.rows(ROWS))?,
                    contract: invoice.header.read(h.contract)?,
                    benefit_norm: exemption_norm(ctx, &invoice)?,
                    customs_declaration: (
                        invoice.header.read(h.customs_declaration_date)?,
                        invoice.header.read(h.customs_declaration_number)?,
                    ),
                    by_invoices: groups::by_invoices(&invoice)?,
                })
            }
            Some(Adjusted::Previous(invoice)) => Ok(Self {
                date: invoice.date,
                serial: positive_serial(invoice.serial()?),
                counterparty: doc.header.read(a.counterparty)?,
                branch: module_sdk_ledger::core_catalogs::branch_of_deal(
                    ctx,
                    None,
                    doc.header.read(a.contract)?,
                )?,
                reason: None,
                consolidated: None,
                code: None,
                contract: None,
                benefit_norm: None,
                customs_declaration: (None, None),
                by_invoices: false,
            }),
        }
    }

    /// п. 192.1 абз. 5 ПКУ: the buyer registers a decrease of an invoice given to a VAT-payer
    /// buyer, and the supplier registers any other adjustment. A change of the nomenclature goes by
    /// the sign of its VAT (a provisional decision: `tax_adjustment::effect`); the supplier
    /// registers a decrease of rows without VAT (`tax_adjustment::decreases_credit`).
    fn registered_by_buyer(&self, ctx: &ReadCtx<'_>, doc: &Document) -> Result<bool> {
        let card = match self.counterparty {
            Some(buyer) => ctx.catalog_item_opt(&buyer.id())?,
            None => None,
        };
        let buyer_pays_vat = match card {
            Some(card) => module_sdk_ledger::vat::counterparty_vat_payer_on(&card.data, self.date)?,
            None => false,
        };
        Ok(decreases_credit(doc)? && buyer_pays_vat && self.reason.is_none())
    }
}

/// The number of the corrected invoice for its box: a positive whole number.
fn positive_serial(serial: Option<i64>) -> Option<u32> {
    match u32::try_from(serial?) {
        Ok(n) if n >= 1 => Some(n),
        _ => None,
    }
}

/// The export block of an adjustment to the tax invoice of an export: the contract as in the
/// invoice, and the customs declaration of the adjustment (п. 24 Порядку № 1307), else that of the
/// invoice.
fn put_export(
    ctx: &ReadCtx<'_>,
    f: &mut K,
    doc: &Document,
    invoice: &CorrectedInvoice,
) -> Result<()> {
    if !matches!(
        invoice.reason,
        Some(ReasonType::Export | ReasonType::ExportSpecial)
    ) {
        return Ok(());
    }
    if let Some((date, number)) = export_contract(ctx, invoice.contract)? {
        f.R001G1D = date;
        f.R001G2S = Some(number);
    }
    let h = TaxAdjustmentHeader::F;
    let filled = |n: Option<String>| n.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    let own = (
        doc.header.read(h.customs_declaration_date)?,
        filled(doc.header.read(h.customs_declaration_number)?),
    );
    (f.R002G1D, f.R002G2S) = if own == (None, None) {
        invoice.customs_declaration.clone()
    } else {
        own
    };
    Ok(())
}

/// An adjustment to a redundant tax invoice states тип 20 under «Не підлягає наданню отримувачу …
/// з причин» without the mark «х», and the date and the number of the correct tax invoice in the
/// information field (Порядок № 1307 п. 25), with the registration number that ЄРПН gave it.
fn put_redundant(ctx: &ReadCtx<'_>, f: &mut K, doc: &Document, branch: Option<u32>) -> Result<()> {
    if !is_redundant(doc)? {
        return Ok(());
    }
    f.HORIG1 = false;
    f.HTYPR = Some(REDUNDANT_REASON.to_string());
    let Some(correct) = doc.header.read(TaxAdjustmentHeader::F.correct_invoice)? else {
        return Ok(());
    };
    if let Some(invoice) = ctx.document_opt(&correct.id())? {
        f.R0301G1D = Some(invoice.date);
        if let Some(serial) = positive_serial(numbering::serial_of(&invoice)) {
            f.R0301G2 = Some(Int::from(serial));
        }
        let reason = invoice.header.read(TaxInvoiceHeader::F.reason_type)?;
        f.R0301G3 = number_code(reason, invoice.rows(ROWS))?.map(Int::from);
        f.R0301G4 = branch.map(Int::from);
        f.R0301G5 = registration_number(ctx, &invoice.id)?;
    }
    Ok(())
}

/// The registration number of a document in ЄРПН: digits only, as the receipt gives it.
fn registration_number(ctx: &ReadCtx<'_>, doc: &Id) -> Result<Option<Int>> {
    Ok(submission(ctx, doc)?
        .and_then(|s| s.reg_number)
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map(Int::code))
}

/// Розділ А: the volumes and the VAT by the rate codes of the form, signed.
fn put_section_a(f: &mut K, doc: &Document) -> Result<()> {
    let sign = sign_of(doc)?;
    let mut by_code: BTreeMap<&'static str, RateTotals> = BTreeMap::new();
    for r in doc.rows(ROWS) {
        let totals = by_code.entry(invoice_rate_code(&rate_of(r)?)).or_default();
        totals.base += sign.amount(groups::row_amount(r)?);
        totals.vat += sign.amount(groups::row_vat(r)?);
    }
    let vat: Amount = by_code.values().map(|t| t.vat).sum();
    f.R001G03 = Some(Dec2::from(vat));

    // A taxed rate with a volume or a VAT: both cells.
    let taxed = |code: &str| {
        by_code
            .get(code)
            .filter(|t| !t.base.is_zero() || !t.vat.is_zero())
            .map(|t| (Some(Dec2::from(t.vat)), Some(Dec2::from(t.base))))
    };
    if let Some((vat, base)) = taxed("20") {
        (f.R02G9, f.R01G9) = (vat, base);
    }
    if let Some((vat, base)) = taxed("7") {
        (f.R02G111, f.R01G111) = (vat, base);
    }
    if let Some((vat, base)) = taxed("14") {
        (f.R03G14, f.R01G14) = (vat, base);
    }
    // A zero rate or an exemption: the volume.
    let volume = |code: &str| {
        by_code
            .get(code)
            .filter(|t| !t.base.is_zero())
            .map(|t| Dec2::from(t.base))
    };
    f.R006G03 = volume("901");
    f.R007G03 = volume("902");
    f.R01G11 = volume("903");
    Ok(())
}

/// The volume and the VAT of the rows at a rate.
#[derive(Default)]
struct RateTotals {
    base: Amount,
    vat: Amount,
}

/// The sign of the rows of an adjustment; those of a change of the nomenclature (code 104) hold
/// their own signs.
fn sign_of(doc: &Document) -> Result<Sign> {
    let kind = doc.header.read(TaxAdjustmentHeader::F.kind)?;
    Ok(Sign::of(row_sign(kind) > 0))
}

/// Розділ Б by п. 23 Порядку № 1307.
fn put_section_b(
    ctx: &ReadCtx<'_>,
    f: &mut K,
    doc: &Document,
    by_invoices: bool,
    purpose: Purpose,
) -> Result<()> {
    let sign = sign_of(doc)?;
    let header_reason = doc.header.read(TaxAdjustmentHeader::F.reason)?;
    let groups = groups::groups_of(ctx, doc)?;
    let numbers = groups::numbers(doc.header.read(TaxAdjustmentHeader::F.kind)?, &groups);
    let mut table = SectionB {
        ctx,
        f,
        by_invoices,
        of_excess: of_excess(ctx, &doc.header)?,
        filled: 0,
    };
    for ((number, row), group) in numbers.into_iter().zip(doc.rows(ROWS)).zip(groups) {
        let code = match row_reason(row, header_reason) {
            Ok(code) => Some(code),
            // A draft of «Інша причина» without the code of a row prints графа 2.1 blank; the XML
            // is refused.
            Err(_) if purpose != Purpose::Xml => None,
            Err(e) => return Err(e),
        };
        let row_group = RowGroup {
            code,
            value: groups::value_change(code, row)?,
            number,
        };
        if group.is_difference() {
            // No current row of the invoice to correct: the signed change in one row. A row that
            // names no line of the invoice is the first one.
            let line = match row.read(AdjustmentRow::F.invoice_line)? {
                Some(line) => line.as_i64(),
                None => 1,
            };
            table.put_row(line, row_group, row, sign)?;
            continue;
        }
        // The row of the invoice with «−» in every column and the new row with the corrected
        // indicators form one group with one reason. A line of the invoice is numbered by the
        // groups themselves; a damaged number is an error, never the first line of the XML.
        if let Some(before) = &group.before {
            table.put_row(
                before.get_i64(groups::LINE)?,
                row_group,
                before,
                Sign::Minus,
            )?;
        }
        if let Some(after) = &group.after {
            table.put_row(after.get_i64(groups::LINE)?, row_group, after, Sign::Plus)?;
        }
    }
    Ok(())
}

/// The group of correction a row of розділ Б belongs to: its reason code (графа 2.1), whether it
/// changes the value (графи 9–10) and its number (графа 2.2).
#[derive(Debug, Clone, Copy)]
struct RowGroup {
    code: Option<RowReason>,
    value: bool,
    number: u32,
}

/// Розділ Б being filled.
struct SectionB<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    f: &'a mut K,
    by_invoices: bool,
    /// The adjusted invoice is of type 15 ([`of_excess`]).
    of_excess: bool,
    /// The rows filled so far.
    filled: u32,
}

impl SectionB<'_, '_> {
    /// One row of розділ Б: графа 1 holds `line` (the number of the row of the invoice, or the new
    /// number of a new row), 2.1 and 2.2 those of its `group`. It has the quantity (графи 7–8,
    /// графа 7 with the sign) or, for a change of the value ([`groups::value_change`]: code 101, a
    /// consolidated invoice without a quantity), the price (графи 9–10, графа 9 with the sign),
    /// then the volume (13) and the VAT (14) with `sign`. A row of an adjustment of a consolidated
    /// invoice by the invoices is filled as the row of that invoice: графа 3 holds the dates and
    /// numbers of the invoices, 5 «грн», then 13 and 14; графи 4, 6–12 are blank (Порядок № 1307
    /// п. 16, 21, 23; ЗІР 101.15 № 42721).
    fn put_row(&mut self, line: i64, group: RowGroup, row: &Row, sign: Sign) -> Result<()> {
        self.filled += 1;
        let n = self.filled;
        let rate = rate_of(row)?;
        self.f.RXXXXG001.set(n, line);
        // A draft of «Інша причина» without the code of a row leaves графа 2.1 blank.
        let reason = match group.code {
            Some(code) => code.code(),
            None => "",
        };
        self.f.RXXXXG21.set(n, Int::code(reason));
        self.f.RXXXXG22.set(n, group.number);
        self.f
            .RXXXXG3S
            .set(n, row.read_or_default(InvoiceRow::F.description)?.trim());
        if self.by_invoices {
            self.f.RXXXXG4S.set(n, reasons::CONSOLIDATED_UNIT);
        } else {
            self.put_goods(n, row)?;
            self.put_quantity(n, group.value, row, sign)?;
            self.put_rate(n, &rate, row)?;
        }
        self.f
            .RXXXXG010
            .set(n, sign.amount(groups::row_amount(row)?));
        if module_sdk_ledger::vat::is_taxed(&rate) {
            self.f
                .RXXXXG11_10
                .set(n, sign.amount(groups::row_vat(row)?));
        }
        Ok(())
    }

    /// The codes of the goods and the unit (графи 4–6).
    fn put_goods(&mut self, n: u32, row: &Row) -> Result<()> {
        let row = &goods_columns(self.of_excess, row);
        let (uktzed, dkpp) = codes_of(self.ctx, row)?;
        if !uktzed.is_empty() {
            self.f.RXXXXG4.set(n, uktzed);
        }
        if imported(self.ctx, row)? {
            self.f.RXXXXG32.set(n, true);
        }
        if !dkpp.is_empty() {
            self.f.RXXXXG33.set(n, dkpp);
        }
        let (unit, kspovo) = unit_of(self.ctx, row)?;
        if !unit.is_empty() {
            self.f.RXXXXG4S.set(n, unit);
        }
        if !kspovo.is_empty() {
            self.f.RXXXXG105_2S.set(n, kspovo);
        }
        Ok(())
    }

    /// The quantity and the price (графи 7–10).
    fn put_quantity(&mut self, n: u32, value: bool, row: &Row, sign: Sign) -> Result<()> {
        let qty = row_qty(row)?;
        if !qty.is_positive() {
            return Ok(());
        }
        // Takes the price of the row, or the one that gives its volume (up to 12 decimals).
        let base = groups::row_amount(row)?.abs();
        let price = row
            .read(InvoiceRow::F.price)?
            .filter(|p| p.is_positive())
            .or_else(|| InvoicePrice::fit(base, qty.value(), None))
            .map(|p| Number::from(p.value()));
        let qty = Number::from(qty.value());
        if value {
            // A change of the price (value): графа 9 is the price (±), графа 10 the quantity.
            if let Some(price) = price {
                self.f.RXXXXG7.set(n, sign.number(price));
            }
            self.f.RXXXXG8.set(n, qty);
        } else {
            // A change of quantity or a return: графа 7 is the quantity (±), графа 8 the price.
            self.f.RXXXXG5.set(n, sign.number(qty));
            if let Some(price) = price {
                self.f.RXXXXG6.set(n, price);
            }
        }
        Ok(())
    }

    /// The code of the rate and of the benefit (графи 11–12).
    fn put_rate(&mut self, n: u32, rate: &str, row: &Row) -> Result<()> {
        let code = invoice_rate_code(rate);
        self.f.RXXXXG008.set(n, Int::code(code));
        // A row at rate 903 without the code of the benefit leaves it blank; the check of the
        // document asks for it.
        if code == "903"
            && let Some(benefit) = row.read(InvoiceRow::F.benefit_code)?
            && !benefit.trim().is_empty()
        {
            self.f.RXXXXG009.set(n, Int::code(benefit.trim()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_matches_the_schema() {
        assert_eq!(package().problems(), Vec::<String>::new());
        assert_eq!(package_of(FORM_F).problems(), Vec::<String>::new());
    }

    #[test]
    fn reason_codes_of_rows() {
        let row = Row::new();
        let code = |row: &Row, reason| row_reason(row, Some(reason)).map(RowReason::code);
        assert_eq!(code(&row, AdjustmentReason::Return).unwrap(), "103");
        assert_eq!(code(&row, AdjustmentReason::Price).unwrap(), "101");
        assert_eq!(code(&row, AdjustmentReason::Error).unwrap(), "301");
        assert!(code(&row, AdjustmentReason::Other).is_err());
        let mut own = Row::new();
        crate::invoices::documents::rows::set(
            &mut own,
            AdjustmentRow::F.reason_code,
            RowReason::Nomenclature,
        );
        assert_eq!(code(&own, AdjustmentReason::Other).unwrap(), "104");
    }
}
