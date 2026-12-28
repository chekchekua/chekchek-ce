//! J1201016 «Податкова накладна» from an issued `vat.tax_invoice` (form and
//! Порядок заповнення of наказ Мінфіну від 31.12.2015 № 1307).
//!
//! | Tag | Value |
//! |---|---|
//! | `R01G1` | code of a consolidated invoice (п. 198.5, 199.1 ПКУ) |
//! | `R03G10S` | «Без ПДВ» when all rows are exempt (код 903) |
//! | `HORIG1`, `HTYPR` | the invoice is not given to the buyer, reason type |
//! | `R001G1D`, `R001G2S`, `R002G1D`, `R002G2S` | export: date and number of the contract and of the customs declaration |
//! | `HFILL`, `HNUM` | date of drawing up, sequential number ([`crate::invoices::documents::numbering`]) |
//! | `HNAMESEL`, `HKSEL`, `HTINSEL`, `HKS`, `HNAMEBUY`, `HKBUY`, `HTINBUY`, `HKB` | the parties ([`super::parties_of`]) |
//! | `R04G11`, `R03G11`, `R03G7`, `R03G109`, `R03G14`, `R01G7`, `R01G109`, `R01G14`, `R01G9`, `R01G8`, `R01G10` | розділ А: totals by rate code |
//! | `RXXXXG3S` … `RXXXXG11_10` | розділ Б: one row per row of the document |
//! | `HBOS`, `HKBOS` | the person who drew up the invoice and the РНОКПП, as on the printed copy ([`super::put_composer`]) |
//!
//! `C_DOC_CNT` of the head is the sequential number (`HNUM` — practice of the software,
//! «(перевірити)»).

use std::collections::BTreeMap;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::xml::forms::{
    Dec2, Int, J1201016 as J, J1201016Code, J1201016Required, Number,
};
use module_sdk_ledger::xml::{Check, FillRequest, Filled, FormPackage};

use super::{
    BlankValues, InvoiceBlank, Purpose, codes_of, consolidated_code, exempt_only, export_contract,
    form_code, form_serial, imported, number_code, serial_box, source_document, unit_of,
};
use crate::invoices::documents::rows::{
    InvoicePrice, InvoiceRow, ROWS, benefit_code_of, exemption_norm, goods_columns,
    names_exemption_norm, of_excess, row_amount, row_qty, row_vat,
};
use crate::invoices::documents::separate_goods::separate_goods_warnings;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{TAX_INVOICE, numbering};
use crate::invoices::registers::erpn::requisites::Requisites;
use crate::model::rates::invoice_rate_code;
use crate::model::reasons::{self, ReasonType};
use crate::rules::VatNotice;
use module_sdk_ledger::notice::Notice;

/// Code of the form.
pub const FORM: &str = "J1201016";
/// The form of an individual who is a VAT payer (the same structure; `HTIN` is the РНОКПП).
pub const FORM_F: &str = "F1201016";

/// The package of the form `code` (J… or F…).
pub fn package_of(code: &str) -> FormPackage {
    let package = FormPackage::new(code)
            .title("Податкова накладна")
            .norm("Наказ Мінфіну від 31.12.2015 № 1307 (форма і Порядок заповнення ПН); п. 201.1, 201.10 ПКУ")
            .periods(&[module_sdk_ledger::xml::InYear::Month])
            .per_document(TAX_INVOICE)
            // The ZIP of a month for M.E.Doc (`regforms.documents.export`).
            .monthly_batch()
    .check(Check::new(
        "R04G11 = R03G11 + R01G7 + R01G109 + R01G14 + R01G9 + R01G8 + R01G10",
        "Розділ А, рядок I: загальна сума з ПДВ = сума ПДВ + обсяги постачання за всіма ставками (п. 7 Порядку № 1307)",
    ))
    .check(Check::new(
        "R03G11 = R03G7 + R03G109 + R03G14",
        "Розділ А, рядок II: загальна сума ПДВ = ПДВ за ставками 20, 7 і 14 %",
    ));
    super::cells::of_invoice(super::filed_by_vat_payers(package, code))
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

/// Sums of base and VAT by the rate code of the form (`20`, `7`, `14`, `901`, `902`, `903`).
pub fn sums_by_code(rows: &[Row]) -> Result<BTreeMap<&'static str, (Amount, Amount)>> {
    let mut out: BTreeMap<&'static str, (Amount, Amount)> = BTreeMap::new();
    for r in rows {
        let e = out.entry(invoice_rate_code(&rate_of(r)?)).or_default();
        e.0 += crate::invoices::documents::rows::row_amount(r)?;
        e.1 += crate::invoices::documents::rows::row_vat(r)?;
    }
    Ok(out)
}

/// Writes розділ А of a tax invoice: totals and amounts by rate code.
///
/// Порядок № 1307 п. 16: in an invoice on exempt supplies (all rows have код 903) «рядки II–Х не
/// заповнюються», and «у клітинках податкової накладної, які не підлягають заповненню, нулі,
/// прочерки та інші знаки чи символи не проставляються», so `R03G11` (рядок II) is left out
/// (`minOccurs="0"` in the XSD). An invoice with taxable or zero-rated rows keeps it.
pub fn put_section_a(f: &mut J, sums: &BTreeMap<&'static str, (Amount, Amount)>) {
    // saturate: a rate the invoice does not have is zero in розділ А (the form prints zero rows)
    let get = |c: &str| sums.get(c).copied().unwrap_or_default();
    let base: Amount = sums.values().map(|v| v.0).sum();
    let vat: Amount = sums.values().map(|v| v.1).sum();
    let exempt_only = !sums.is_empty() && sums.keys().all(|c| *c == "903");
    f.R04G11 = Some(Dec2::from(base + vat));
    if !exempt_only {
        f.R03G11 = Some(Dec2::from(vat));
    }
    // A rate with a volume or a VAT: both cells.
    let both = |(b, v): (Amount, Amount)| {
        (!b.is_zero() || !v.is_zero()).then(|| (Some(Dec2::from(v)), Some(Dec2::from(b))))
    };
    // A zero rate or an exemption: the volume.
    let volume = |(b, _): (Amount, Amount)| (!b.is_zero()).then(|| Dec2::from(b));
    if let Some((v, b)) = both(get("20")) {
        (f.R03G7, f.R01G7) = (v, b);
    }
    if let Some((v, b)) = both(get("7")) {
        (f.R03G109, f.R01G109) = (v, b);
    }
    if let Some((v, b)) = both(get("14")) {
        (f.R03G14, f.R01G14) = (v, b);
    }
    f.R01G9 = volume(get("901"));
    f.R01G8 = volume(get("902"));
    f.R01G10 = volume(get("903"));
}

/// The stored rate code of a row (графа 8), `""` if blank.
fn rate_of(row: &Row) -> Result<String> {
    Ok(row
        .read(InvoiceRow::F.vat_rate)?
        .map(|r| r.code().to_string())
        // saturate: a row without a rate has no code
        .unwrap_or_default())
}

/// The values of J1201016 for the tax invoice of the request.
pub fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let doc = source_document(ctx, req, TAX_INVOICE, "Податкова накладна")?;
    let filled = values(ctx, &doc, req.form.as_str(), Purpose::Xml).map(BlankValues::filled)?;
    let counterparty = doc
        .header
        .read(TaxInvoiceHeader::F.counterparty)?
        .map(|c| c.id());
    Ok(
        match super::nonresident_without_country(ctx, counterparty)? {
            Some(msg) => filled.error(super::NONRESIDENT_COUNTRY_FIELD, msg),
            None => filled,
        },
    )
}

/// The values of the form of the tax invoice `doc` (`form`: J1201016 or F1201016). The file for
/// ЄРПН ([`fill`]) and the printed copy (`crate::invoices::documents::tax_invoice::print`) are made
/// from them.
pub fn values(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    form: &str,
    purpose: Purpose,
) -> Result<BlankValues<J>> {
    let code: J1201016Code = form_code(form)?;
    let h = TaxInvoiceHeader::F;
    let serial = form_serial(doc);
    if serial.is_none() && purpose == Purpose::Xml {
        return Err(Error::field(
            numbering::SERIAL,
            "Порядковий номер ПН має бути цілим числом від 1 до 9 999 999",
        ));
    }
    let reason = doc.header.read(h.reason_type)?;
    let rows = doc.rows(ROWS);
    let Requisites { parties, signatory } = super::requisites(ctx, doc, purpose)?;

    let mut f = J::new(J1201016Required {
        HNUM: serial_box(serial),
        HNAMESEL: parties.seller.name.clone(),
        HNAMEBUY: parties.buyer.name.clone(),
        HKSEL: parties.seller_ipn(),
        HKBUY: parties.buyer_ipn(),
    });
    f.put_kind(consolidated_code(doc)?, exempt_only(rows)?);
    f.put_reason(reason);
    if matches!(reason, Some(ReasonType::Export | ReasonType::ExportSpecial)) {
        put_export(&mut f, ctx, doc)?;
    }
    f.HNUM1 = number_code(reason, rows)?.map(Int::from);
    f.HFILL = Some(doc.date);
    f.put_parties(&parties);
    f.put_signatory(signatory);
    put_section_a(&mut f, &sums_by_code(rows)?);

    let mut warnings = Vec::new();
    let by_invoices = reasons::by_invoices(doc.header.read(h.consolidated)?, reason);
    for (n, row) in (1u32..).zip(rows.iter()) {
        // Графа 2.
        f.RXXXXG3S
            .set(n, row.read_or_default(InvoiceRow::F.description)?.trim());
        if by_invoices {
            put_row_by_invoices(&mut f, n, row)?;
        } else {
            warnings.extend(put_row(&mut f, n, ctx, doc, row)?);
        }
    }
    if names_exemption_norm(ctx, doc)? {
        f.R003G10S = exemption_norm(ctx, doc)?;
    }
    // Warns about the obligatory details without which ЄРПН rejects the invoice: the same list as
    // the warnings of the document and the simulator of ЄРПН.
    warnings.extend(requisite_warnings(ctx, doc)?);
    warnings.extend(super::changed_party_warnings(ctx, doc)?);
    Ok(BlankValues {
        form: f,
        code,
        doc_count: serial,
        blank_table: false,
        warnings,
    })
}

/// The export block: the date and the number of the contract and of the customs declaration.
fn put_export(f: &mut J, ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
    let h = TaxInvoiceHeader::F;
    if let Some((date, number)) = export_contract(ctx, doc.header.read(h.contract)?)? {
        f.R001G1D = date;
        f.R001G2S = Some(number);
    }
    f.R002G1D = doc.header.read(h.customs_declaration_date)?;
    f.R002G2S = doc
        .header
        .read(h.customs_declaration_number)?
        .map(|n| n.trim().to_string());
    Ok(())
}

/// A row of a consolidated invoice of п. 11 Порядку № 1307 other than type 13 (п. 16): the dates and
/// numbers of the invoices (the rows of the document) in графа 2 and «грн» in графа 4; графи 3.1,
/// 3.2.1, 3.2.2, 3.3 and 5–9 are blank («нулі, прочерки та інші знаки чи символи не
/// проставляються»). The base and the VAT go to графи 10 and 11.
fn put_row_by_invoices(f: &mut J, n: u32, row: &Row) -> Result<()> {
    f.RXXXXG4S.set(n, reasons::CONSOLIDATED_UNIT);
    put_base_and_vat(f, n, row)
}

/// Графи 10 and 11. The VAT of the row is its volume × the rate within 1 kopeck (п. 7 Порядку
/// № 1307, the logic of ЄРПН). Saving the document keeps it so (`rows::recalc_row`), so the file
/// does not check it again.
fn put_base_and_vat(f: &mut J, n: u32, row: &Row) -> Result<()> {
    f.RXXXXG010.set(n, row_amount(row)?);
    if module_sdk_ledger::vat::is_taxed(&rate_of(row)?) {
        f.RXXXXG11_10.set(n, row_vat(row)?);
    }
    Ok(())
}

/// Графи 3–11 of a row of goods or services; returns the warning on a missing benefit code.
fn put_row(
    f: &mut J,
    n: u32,
    ctx: &ReadCtx<'_>,
    doc: &Document,
    row: &Row,
) -> Result<Option<Notice>> {
    let goods = goods_columns(of_excess(ctx, &doc.header)?, row);
    let (uktzed, dkpp) = codes_of(ctx, &goods)?;
    if !uktzed.is_empty() {
        f.RXXXXG4.set(n, uktzed);
    }
    if imported(ctx, &goods)? {
        f.RXXXXG32.set(n, true);
    }
    if !dkpp.is_empty() {
        f.RXXXXG33.set(n, dkpp);
    }
    let (unit, kspovo) = unit_of(ctx, &goods)?;
    if !unit.is_empty() {
        f.RXXXXG4S.set(n, unit);
    }
    if !kspovo.is_empty() {
        f.RXXXXG105_2S.set(n, kspovo);
    }

    // Write графа 6 with up to 12 decimals (a share of a supply).
    let qty = row_qty(row)?;
    if qty.is_positive() {
        f.RXXXXG5.set(n, Number::from(qty.value()));
    }
    // For графа 7, takes the price of the row, or the one that gives its volume (up to 12
    // decimals).
    let base = row_amount(row)?;
    let price = row
        .read(InvoiceRow::F.price)?
        .filter(|p| p.is_positive())
        .or_else(|| InvoicePrice::fit(base, qty.value(), None));
    if let Some(p) = price {
        f.RXXXXG6.set(n, Number::from(p.value()));
    }

    let code = invoice_rate_code(&rate_of(row)?);
    f.RXXXXG008.set(n, Int::code(code));
    let mut warning = None;
    if code == "903" {
        // Takes the benefit code of the row, else of the contract, else of the item card.
        match benefit_code_of(ctx, doc, row)? {
            Some(benefit) => {
                f.RXXXXG009.set(n, Int::code(benefit.as_str()));
            }
            None => {
                warning = Some(Notice::new(
                    VatNotice::FileBenefitCodeMissing,
                    format!(
                        "Рядок {n}: для операції, звільненої від оподаткування, не вказано код пільги (графа 9, Довідник податкових пільг)"
                    ),
                ))
            }
        }
    }
    put_base_and_vat(f, n, row)?;
    Ok(warning)
}

/// The messages of the check of a file for ЄРПН (J1201016, J1201216) about the obligatory details
/// missing in the rows of its document ([`crate::invoices::documents::rows::missing_requisites`]).
pub fn requisite_warnings(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Vec<Notice>> {
    let mut out: Vec<Notice> = crate::invoices::documents::rows::missing_requisites(ctx, doc)?
        .into_iter()
        .map(|m| Notice::new(m.requisite.notice(), m.message()))
        .collect();
    out.extend(separate_goods_warnings(ctx, doc)?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_matches_the_schema() {
        assert_eq!(package().problems(), Vec::<String>::new());
        assert_eq!(package_of(FORM_F).problems(), Vec::<String>::new());
    }
}
