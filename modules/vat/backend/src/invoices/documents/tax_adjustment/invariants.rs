//! The invariants of «Розрахунок коригування» on its structure
//! (`module_sdk_ledger::typed::DocInvariants`): the organization and the contract, the rows, the
//! sequential number, the adjusted tax invoice (of the organization, posted, of the same buyer) and
//! the open amount of a decrease. An adjustment that ЄРПН has frozen is not changed. The pipeline
//! runs these invariants on posting together with the generic checks and reports every error at
//! once (1001).

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, DocDraft, DocInvariants, LineRef, Ref, TypedRow};

use super::{TaxAdjustment, TaxAdjustmentHeader};
use crate::invoices::documents::common::{
    already_posted, check_contract, check_vat_payer, draft_of_ref, open_amount,
};
use crate::invoices::documents::numbering;
use crate::invoices::documents::rows::{self, ROWS};
use crate::invoices::documents::tax_invoice::TaxInvoice;
use crate::invoices::registers::erpn;
use crate::model::codes::{AdjustmentKind, AdjustmentReason};
use crate::model::rates::money;
use crate::rules::VatNotice;

/// Checks a change of the nomenclature: the reason is «Зміна номенклатури» (code 104 of every row,
/// п. 23 Порядку № 1307: a group has one reason), and every row with «−» names the row of the tax
/// invoice it takes out.
fn check_nomenclature(doc: &DocDraft<TaxAdjustment>, errors: &mut Vec<FieldError>) {
    let f = TaxAdjustmentHeader::F;
    // The change of the rate to 0 % (пп. «в» пп. 97.4) also takes out the row of the invoice and
    // adds a new one, under its own code.
    if !matches!(
        doc.header.reason,
        Some(AdjustmentReason::Nomenclature | AdjustmentReason::ExportZeroRate)
    ) {
        errors.push(f.reason.error(
            "Для виду «Зміна номенклатури (ставки)» причина коригування — «Зміна номенклатури» (код 104)",
        ));
    }
    let mut minus = false;
    for (i, r) in doc.tables.goods.iter().enumerate() {
        let negative = r.line.amount.is_some_and(|a| a.amount().is_negative());
        minus |= negative;
        if negative && r.invoice_line.is_none() {
            errors.push(rows::AdjustmentTables::F.goods.row_error(
                i,
                crate::invoices::documents::rows::AdjustmentRow::F.invoice_line,
                "рядок зі знаком «−» — рядок податкової накладної, що коригується: вкажіть його номер",
            ));
        }
    }
    if !minus && !doc.tables.goods.is_empty() {
        errors.push(FieldError::new(
            ROWS,
            "Зміна номенклатури — це рядок податкової накладної зі знаком «−» і новий рядок (п. 23 Порядку № 1307): додайте рядок ПН зі знаком «−»",
        ));
    }
}

/// The document is read as a draft (the reading of the hand-written checks): its errors come with
/// the generic ones.
impl DocInvariants for TaxAdjustment {
    type Reading = DocDraft<TaxAdjustment>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let h = &doc.header;
        let invoice = named_invoice(doc, ctx, errors)?;

        let own = errors.len();
        check_vat_payer(ctx, &doc.doc.org, doc.doc.date, errors)?;
        check_contract(ctx, &doc.doc.org, h.contract, h.counterparty, errors)?;
        // An adjustment of type 20 to an invoice adjusted before bears no rows (Порядок № 1307
        // п. 25 абз. 9).
        if !doc.tables.goods.is_empty() || super::earlier_of_redundant(ctx, &doc.doc)?.is_none() {
            check_rows_of_kind(doc, errors);
        }
        check_prices_of_quantity(doc, ctx, errors)?;
        numbering::validate(ctx, &doc.doc, errors)?;
        if let Some(invoice) = invoice {
            check_adjusted(doc, ctx, invoice, errors)?;
        }
        check_special_export(doc, ctx, invoice, errors)?;
        if errors.len() == own {
            erpn::check_unchanged(ctx, &doc.doc, "Розрахунок коригування")?;
        }
        Ok(())
    }
}

/// The adjusted tax invoice is required: one of the program, or one of the previous program by its
/// number and date, one of the two. If it is blank, only its own error is reported. Returns the
/// invoice of the program.
fn named_invoice(
    doc: &DocDraft<TaxAdjustment>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Ref<TaxInvoice>>> {
    let (h, f) = (&doc.header, TaxAdjustmentHeader::F);
    let previous = super::previous_invoice(&doc.doc)?;
    // Under a contract with an advance of the opening balances, the adjustment may be to the
    // advance's tax invoice of the previous program before the accountant gives its number and
    // date. ЄРПН rejects the adjustment until then (`erpn::simulator::submit`).
    let before_books = match (&h.tax_invoice, &previous, h.contract) {
        (None, None, Some(c)) => {
            crate::invoices::queries::previous::has_opening_advance(ctx, &doc.doc.org, &c)?
        }
        _ => false,
    };
    let ti_ref = match (&h.tax_invoice, &previous) {
        (None, Some(_)) => None,
        (None, None) if before_books => None,
        _ => Some(doc.required(&h.tax_invoice, f.tax_invoice)?),
    };
    if ti_ref.is_some()
        && (h.previous_invoice_number.is_some() || h.previous_invoice_date.is_some())
    {
        errors.push(f.previous_invoice_number.error(
            "Розрахунок коригування складають або до податкової накладної програми, або до ПН попередньої програми (номер і дата) — заповніть одне з двох",
        ));
    }
    if let Some(p) = &previous {
        if p.date > doc.doc.date {
            errors.push(f.previous_invoice_date.error(
                "Податкова накладна попередньої програми складена пізніше за розрахунок коригування",
            ));
        }
        if p.serial()?.is_none() {
            errors.push(f.previous_invoice_number.error(
                "Номер ПН — порядковий номер у ЄРПН (цифри, з номером філії через «/» за потреби)",
            ));
        }
    }
    Ok(ti_ref.map(|link| link.r()))
}

/// Checks an adjustment by п. 97.4 підрозд. 2 розд. XX ПКУ: it is of a tax invoice of type 22;
/// under пп. «б», «в» it names the customs declaration (Порядок № 1307 п. 24), and under пп. «в» it
/// is a change of the rate.
fn check_special_export(
    doc: &DocDraft<TaxAdjustment>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    invoice: Option<Ref<TaxInvoice>>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (h, f) = (&doc.header, TaxAdjustmentHeader::F);
    let Some(reason) = h.reason.filter(|r| r.is_special_export()) else {
        return Ok(());
    };
    let special = match invoice {
        Some(i) => super::special_export(ctx, &i.id())?,
        None => false,
    };
    if !special {
        errors.push(f.reason.error(
            "Ця причина — лише для податкової накладної на вивезення окремих видів товарів (тип причини 22)",
        ));
    }
    if reason == AdjustmentReason::ExportZeroRate && h.kind != Some(AdjustmentKind::Nomenclature) {
        errors.push(f.kind.error(
            "Ставка 0 % після завершення розрахунків — вид «Зміна номенклатури (ставки)»: рядок ПН зі знаком «−» і новий рядок за ставкою 0 %",
        ));
    }
    if reason != AdjustmentReason::ExportBeforeDeclaration {
        if h.customs_declaration_number
            .as_deref()
            .is_none_or(|n| n.trim().is_empty())
        {
            errors.push(f.customs_declaration_number.error(
                "Вкажіть номер митної декларації, за якою вивезено товар (п. 24 Порядку № 1307)",
            ));
        }
        if h.customs_declaration_date.is_none() {
            errors.push(f.customs_declaration_date.error(
                "Вкажіть дату митної декларації, за якою вивезено товар (п. 24 Порядку № 1307)",
            ));
        }
    }
    Ok(())
}

/// Checks the rows and the reason against the kind of the adjustment.
fn check_rows_of_kind(doc: &DocDraft<TaxAdjustment>, errors: &mut Vec<FieldError>) {
    let (h, f) = (&doc.header, TaxAdjustmentHeader::F);
    let no_change = h.kind == Some(AdjustmentKind::NoChange);
    let nomenclature = h.kind == Some(AdjustmentKind::Nomenclature);
    if nomenclature {
        check_nomenclature(doc, errors);
    }
    // Порядок № 1307 п. 22: the adjustment for an error in the heading part has no rows.
    let header_only = h.reason == Some(crate::model::codes::AdjustmentReason::HeaderError);
    if header_only && !no_change {
        errors.push(
            f.reason.error(
                "«Помилка в заголовній частині» — лише для виду «Виправлення без зміни суми»",
            ),
        );
    }
    if header_only && no_change {
        if !doc.tables.goods.is_empty() {
            errors.push(FieldError::new(
                ROWS,
                "Розрахунок коригування до заголовної частини рядків товарів не містить (п. 22 Порядку № 1307): виправлені реквізити шапки, без розділів А і Б",
            ));
        }
    } else {
        rows::check_rows_of(
            doc.tables.goods.iter().map(|r| &r.line),
            if no_change {
                rows::Change::Zero
            } else if nomenclature {
                rows::Change::Signed
            } else {
                rows::Change::Positive
            },
            errors,
        );
    }
    if no_change && !header_only {
        // п. 23 Порядку № 1307: the row of the tax invoice being corrected is named
        for (i, r) in doc.tables.goods.iter().enumerate() {
            if r.invoice_line.is_none() {
                errors.push(rows::AdjustmentTables::F.goods.row_error(
                    i,
                    crate::invoices::documents::rows::AdjustmentRow::F.invoice_line,
                    "виправлення без зміни суми: вкажіть рядок податкової накладної, що виправляється",
                ));
            }
        }
    }
}

/// Checks that a change of the quantity keeps the price of the tax invoice row.
fn check_prices_of_quantity(
    doc: &DocDraft<TaxAdjustment>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    for m in super::groups::price_mismatches(ctx, &doc.doc)? {
        errors.push(rows::AdjustmentTables::F.goods.row_error(
            m.index,
            rows::InvoiceRow::F.price,
            format!(
                "кількість змінюється за ціною рядка № {} податкової накладної — {}, а не {} (п. 23 Порядку № 1307: рядок ПН зі знаком «−» і новий рядок тієї самої ціни); зміну ціни оформіть окремим рядком з кодом причини 101",
                m.line.no(),
                m.line_price.shown(),
                m.price.shown(),
            ),
        ));
    }
    Ok(())
}

/// Checks that every row of a decrease corrects a row of the tax invoice: the goods and the rate of
/// that row (п. 192.1 ПКУ, Порядок № 1307 п. 21–23). ЄРПН does not take an adjustment to a row the
/// tax invoice does not have. A row that an earlier adjustment has already replaced is a warning of
/// the group (`super::groups`). The rows of an adjustment posted already stay: a registered one is
/// corrected only by another adjustment.
fn check_corrected_rows(
    doc: &DocDraft<TaxAdjustment>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    invoice: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if !matches!(doc.header.kind, Some(AdjustmentKind::Decrease) | None)
        || already_posted(ctx, &doc.doc)?
    {
        return Ok(());
    }

    let a = rows::AdjustmentRow::F;
    let (lines, last) = super::groups::current_lines(ctx, invoice, Some(&doc.doc))?;
    for (i, row) in doc.tables.goods.iter().enumerate() {
        let mut corrected = None;
        for line in &lines {
            let number = line.get_i64(super::groups::LINE)?;
            if row.invoice_line.is_some_and(|n| n.as_i64() == number) {
                corrected = Some(line);
            }
        }

        let replaced = |n: LineRef<rows::TaxInvoiceLine>| (1..=last).contains(&n.as_i64());
        let message = match corrected {
            None if row.invoice_line.is_some_and(replaced) => continue,
            None => format!(
                "рядка, який зменшує цей розрахунок коригування, у податковій накладній {} немає. Вкажіть номер її рядка або виберіть накладну, у якій є цей товар (п. 192.1 ПКУ, п. 21–23 Порядку № 1307)",
                invoice.number
            ),
            Some(line) => match other_goods(line, &doc.doc.rows(ROWS)[i], invoice)? {
                Some(message) => message,
                None => continue,
            },
        };
        errors.push(
            rows::AdjustmentTables::F
                .goods
                .row_error(i, a.invoice_line, message),
        );
    }
    Ok(())
}

/// The message that `row` of an adjustment has other goods or another rate than the `line` of the
/// tax invoice it corrects.
fn other_goods(line: &Row, row: &Row, invoice: &Document) -> Result<Option<String>> {
    let r = rows::InvoiceRow::F;
    let rate = line.read(r.vat_rate)?;
    let same_goods = match (line.read(r.item)?, row.read(r.item)?) {
        (Some(invoiced), Some(corrected)) => invoiced == corrected,
        _ => true,
    };
    if same_goods && rate == row.read(r.vat_rate)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "у рядку № {} податкової накладної {} — «{}», ПДВ: {}. Розрахунок коригування складають до накладної, у якій є цей товар з тією самою ставкою (п. 192.1 ПКУ, п. 21–23 Порядку № 1307)",
        line.get_i64(super::groups::LINE)?,
        invoice.number,
        line.read_or_default(r.description)?,
        match rate {
            Some(rate) => rate.label(),
            None => "не вказано",
        },
    )))
}

/// The warnings of the rows of a posted decrease that name other goods than the tax invoice: a new
/// one is refused ([`check_corrected_rows`]), and ЄРПН does not take one not registered yet. A row
/// that the invoice does not have is a warning of the group.
pub(super) fn other_goods_warnings(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let h = TaxAdjustmentHeader::F;
    let decreases = matches!(
        doc.header.read(h.kind)?,
        Some(AdjustmentKind::Decrease) | None
    );
    let Some(invoice) = doc.header.read(h.tax_invoice)? else {
        return Ok(Vec::new());
    };
    if !decreases || erpn::submission(ctx, &doc.id)?.is_some_and(|s| s.registered_at.is_some()) {
        return Ok(Vec::new());
    }
    let Some(invoice) = ctx.document_opt(&invoice.id())? else {
        return Ok(Vec::new());
    };

    let a = rows::AdjustmentRow::F;
    let (lines, _) = super::groups::current_lines(ctx, &invoice, Some(doc))?;
    let mut out = Vec::new();
    for (i, row) in doc.rows(ROWS).iter().enumerate() {
        let Some(number) = row.read(a.invoice_line)? else {
            continue;
        };
        for line in &lines {
            if line.get_i64(super::groups::LINE)? != number.as_i64() {
                continue;
            }
            if let Some(message) = other_goods(line, row, &invoice)? {
                let field = rows::AdjustmentTables::F.goods;
                out.push(Notice::on(
                    VatNotice::AdjustmentOtherGoods,
                    field.row_error(i, a.invoice_line, message),
                ));
            }
        }
    }
    Ok(out)
}

/// Checks the tax invoice the document adjusts: of the organization, posted, of the same buyer,
/// with an open amount for a decrease. For a tax invoice of the previous program there is nothing
/// to check against.
fn check_adjusted(
    doc: &DocDraft<TaxAdjustment>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    invoice: Ref<TaxInvoice>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (h, f) = (&doc.header, TaxAdjustmentHeader::F);
    let Some(ti) = draft_of_ref(ctx, invoice)? else {
        errors.push(
            f.tax_invoice
                .error("Податкову накладну, що коригується, не знайдено"),
        );
        return Ok(());
    };
    if ti.doc.org != doc.doc.org {
        errors.push(
            f.tax_invoice
                .error("Податкова накладна належить іншій організації"),
        );
    }
    if !ti.doc.is_posted() || ti.doc.deletion_mark {
        errors.push(f.tax_invoice.error(format!(
            "Податкова накладна {} ще не проведена: розрахунок коригування проводять після неї. Проведіть ПН — «Надіслати всі неподані» в реєстрі ПН проведе й надішле спершу ПН, потім РК",
            ti.doc.number
        )));
    }
    // This is the same rule as the choice condition of `taxInvoice`: the generic check
    // reports the field first, and this text is then dropped. The rule is kept here so
    // that posting stays correct whatever the client sends.
    if ti.header.counterparty != h.counterparty {
        errors.push(
            f.tax_invoice
                .error("Покупець у РК має збігатися з покупцем у податковій накладній"),
        );
    }
    check_corrected_rows(doc, ctx, &ti.doc, errors)?;
    // The engine rejects a tax invoice dated after the adjustment
    // (`.base_date(…).field_on_date(H.tax_invoice.name())`).
    //
    // A blank kind is a decrease, as the form's default. A change of the nomenclature
    // keeps the amount with VAT of the rows it replaces (its «−» rows are checked
    // against the rows of the invoice by their groups).
    if matches!(h.kind, Some(AdjustmentKind::Decrease) | None) {
        let open = open_amount(ctx, &ti.doc, Some(&AnyDocRef(doc.doc.id)))?;
        let total = doc.totals.total_amount();
        let blank = super::earlier_of_redundant(ctx, &doc.doc)?.is_some();
        if total > open && blank {
            errors.push(FieldError::new(
                ROWS,
                "До зайво складеної накладної вже зареєстровано розрахунок коригування: рядків товарів у РК з типом причини 20 не зазначають (п. 25 Порядку № 1307) — видаліть їх",
            ));
        } else if total > open {
            errors.push(FieldError::new(
                ROWS,
                format!(
                    "Сума зменшення {} перевищує залишок податкової накладної {} ({})",
                    money(total),
                    ti.doc.number,
                    money(open)
                ),
            ));
        }
    }
    Ok(())
}
