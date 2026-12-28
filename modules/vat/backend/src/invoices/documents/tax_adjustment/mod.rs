//! «Розрахунок коригування» (`vat.tax_adjustment`): the document and its print form (додаток 2 до
//! Порядку № 1307).

pub mod print {
    pub mod vat_adjustment;
}
mod change_date;
pub mod groups;
mod invariants;
mod model;
mod non_payer;
mod posting;

pub use model::{TaxAdjustment, TaxAdjustmentHeader};
pub use posting::{decrease_entry, decrease_registered_on, decreases_by_registration};

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::caps::refs::{
    MoneyPaymentBank, MoneyPaymentCash, SupplyPriceChangeCustomer, SupplyReturnCustomer,
};
use module_sdk_ledger::cash::HolderKind;
use module_sdk_ledger::core_catalogs::Item;
use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::requisites::KeptRequisite;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{
    AnyDocRef, ByCap, CapSource, DocDraft, FieldSet, FromBasis, NoFields, Ref, Remainder, Taken,
    TypedRow,
};

use crate::invoices::documents::common::adjustments_of;
use crate::invoices::documents::common::{adjusted_invoice, erpn_extra};
use crate::invoices::documents::numbering;
use crate::invoices::documents::rows::{
    self, AdjustmentRow, AdjustmentTables, InvoiceRow, InvoiceTotals, ROWS,
};
use crate::invoices::documents::tax_invoice::TaxInvoice;
use crate::invoices::documents::tax_invoice::is_reverse_charge;
use crate::invoices::documents::{TAX_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::registers::erpn;
use crate::model::codes::AdjustmentKind;
use crate::model::codes::AdjustmentReason;
use crate::model::rates::money;
use crate::model::reasons::ReasonType;
use crate::rules::VatNotice;

/// Registers the document and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(TaxAdjustment)
        .print(print::vat_adjustment::VatAdjustmentForm)
        .typed::<TaxAdjustment>()
        .invariants()
        .based_on::<TaxInvoice>()
        .based_on::<ByCap<SupplyReturnCustomer>>()
        .based_on::<ByCap<SupplyPriceChangeCustomer>>()
        .based_on::<ByCap<MoneyPaymentBank>>()
        .based_on::<ByCap<MoneyPaymentCash>>()
        .legal_path(super::DATED_BY_EVENT);
}

const H: <TaxAdjustmentHeader as FieldSet>::Ids = TaxAdjustmentHeader::F;

/// What an issued adjustment does to the liabilities (and, for its buyer, to the tax credit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Increase,
    Decrease,
    /// The correction of an error without a change of the compensation (п. 192.1 абз. 6 ПКУ),
    /// or a change of the nomenclature that leaves the VAT as it was.
    NoChange,
}

/// The sign with which the rows of an adjustment of `kind` enter the change of the liabilities. The
/// rows of a decrease (a blank kind is a decrease, as the form's default) hold what it decreases
/// by, those of an increase what it increases by, and those of a change of the nomenclature their
/// own signed change ([`AdjustmentKind::signed_rows`]). A correction without a change of the amount
/// changes nothing.
pub fn row_sign(kind: Option<AdjustmentKind>) -> i32 {
    match kind {
        Some(AdjustmentKind::Increase | AdjustmentKind::Nomenclature) => 1,
        Some(AdjustmentKind::Decrease) | None => -1,
        Some(AdjustmentKind::NoChange) => 0,
    }
}

/// The signed change of the liabilities (VAT, volume, amount with VAT) by the rows of an
/// adjustment: «−» for a decrease, «+» for an increase, and for a change of the nomenclature the
/// sum of its signed rows (20 % → 7 %: −1 000,00 + 392,52 = −607,48 of VAT, +607,48 of volume, 0
/// with VAT).
///
/// A document read without its rows (`all_document_heads`) gives its stored totals, which are the
/// same sums the rows add up to (`engine.document_lines_equal_totals`), signed for a change of the
/// nomenclature.
pub fn signed_change(doc: &Document) -> Result<(Amount, Amount, Amount)> {
    signed_change_with(doc.header.read(H.kind)?, doc)
}

/// [`signed_change`] of an issued or incoming adjustment of the kind `kind`.
pub fn signed_change_with(
    kind: Option<AdjustmentKind>,
    doc: &Document,
) -> Result<(Amount, Amount, Amount)> {
    if !doc.rows(ROWS).is_empty() {
        return signed_change_of(kind, doc.rows(ROWS));
    }
    // A document without rows and without totals (a draft not filled in yet) changes nothing.
    let t = InvoiceTotals::F;
    let (Some(amount), Some(vat)) = (doc.totals.read(t.amount)?, doc.totals.read(t.vat)?) else {
        return Ok((Amount::ZERO, Amount::ZERO, Amount::ZERO));
    };
    Ok(match row_sign(kind) {
        1 => (vat, amount, amount + vat),
        -1 => (-vat, -amount, -(amount + vat)),
        _ => (Amount::ZERO, Amount::ZERO, Amount::ZERO),
    })
}

/// [`signed_change`] from the kind and the rows of an issued or incoming adjustment (the tax credit
/// of the buyer changes by the same rows, п. 192.1, 198.6 ПКУ).
pub fn signed_change_of(
    kind: Option<AdjustmentKind>,
    table: &[Row],
) -> Result<(Amount, Amount, Amount)> {
    let (amount, vat, total) = rows::row_totals(table)?;
    Ok(match row_sign(kind) {
        1 => (vat, amount, total),
        -1 => (-vat, -amount, -total),
        _ => (Amount::ZERO, Amount::ZERO, Amount::ZERO),
    })
}

/// What an issued adjustment does to the liabilities: its kind and, for a change of the
/// nomenclature, the sign of its total VAT. This sign rule is provisional: a VAT of −607,48
/// decreases the liabilities (the buyer registers it, and the decrease waits for the registration),
/// a VAT of +607,48 increases them (the supplier registers it). A kind that is not one of the list
/// is an error, not a decrease.
pub fn effect(doc: &Document) -> Result<Effect> {
    effect_with(doc.header.read(H.kind)?, doc)
}

/// [`effect`] of an issued or incoming adjustment of the kind `kind`. It is the shared rule for an
/// issued adjustment (the liabilities of the seller) and an incoming one (the tax credit of the
/// buyer, the same calculation of adjustment registered in ЄРПН:
/// `incoming_tax_adjustment::effect`).
pub fn effect_with(kind: Option<AdjustmentKind>, doc: &Document) -> Result<Effect> {
    // Only a change of the nomenclature reads its rows: the other kinds say it themselves.
    let vat = if kind == Some(AdjustmentKind::Nomenclature) {
        signed_change_with(kind, doc)?.0
    } else {
        Amount::ZERO
    };
    effect_by(kind, vat)
}

/// [`effect_with`] by the signed change of the VAT already known.
fn effect_by(kind: Option<AdjustmentKind>, vat: Amount) -> Result<Effect> {
    Ok(match kind {
        Some(AdjustmentKind::Increase) => Effect::Increase,
        Some(AdjustmentKind::Decrease) | None => Effect::Decrease,
        Some(AdjustmentKind::NoChange) => Effect::NoChange,
        Some(AdjustmentKind::Nomenclature) => {
            if vat.is_negative() {
                Effect::Decrease
            } else if vat.is_positive() {
                Effect::Increase
            } else {
                Effect::NoChange
            }
        }
    })
}

/// Whether an adjustment increases the liabilities ([`effect`]).
pub fn is_increase(doc: &Document) -> Result<bool> {
    Ok(effect(doc)? == Effect::Increase)
}

/// Whether an adjustment decreases the liabilities ([`effect`]).
pub fn is_decrease(doc: &Document) -> Result<bool> {
    Ok(effect(doc)? == Effect::Decrease)
}

/// Whether a decreasing adjustment lowers the VAT that the recipient credited. Such an adjustment
/// is registered by the recipient (п. 192.1 абз. 5 ПКУ: the recipient registers the decrease of the
/// compensation because its tax credit falls). A decrease whose rows bear no rate with VAT (the tax
/// invoice on an advance «Без ПДВ» taken out when the goods bear VAT, код 103; ЗІР 101.15 № 42331)
/// changes no credit of the recipient, so the supplier registers it. The rate decides, not the VAT
/// of the rows: a decrease of a few kopecks at 20 % has a VAT that rounds to 0,00 and is still the
/// buyer's. The document is read with its rows.
pub fn decreases_credit(doc: &Document) -> Result<bool> {
    if !is_decrease(doc)? {
        return Ok(false);
    }
    for r in doc.rows(ROWS) {
        if r.read(InvoiceRow::F.vat_rate)?
            .is_some_and(module_sdk_ledger::vat::VatRate::is_taxed)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether an adjustment is a change of the nomenclature ([`AdjustmentKind::Nomenclature`]).
pub fn is_nomenclature(doc: &Document) -> Result<bool> {
    Ok(doc.header.read(H.kind)? == Some(AdjustmentKind::Nomenclature))
}

/// The rows of an adjustment of type 20 to the redundant tax invoice `invoice` (Порядок № 1307
/// п. 25): every row of the invoice in full, decreased (code 301), with its number. This is the
/// shared table of the adjustment that the generator draws up and of the mark «Зайво складена ПН»
/// set on an adjustment «на підставі» the invoice.
pub fn redundant_rows(invoice: &Document) -> Result<Vec<Row>> {
    use crate::invoices::documents::rows::{AdjustmentRow, copy_field, set};
    use crate::model::codes::RowReason;
    let (a, r) = (AdjustmentRow::F, InvoiceRow::F);
    let mut rows = Vec::new();
    for (i, src) in invoice.rows(ROWS).iter().enumerate() {
        let mut row = Row::new();
        for f in [
            r.item.erased(),
            r.description.erased(),
            r.uktzed.erased(),
            r.unit.erased(),
            r.qty.erased(),
            r.price.erased(),
            r.amount.erased(),
            r.vat_rate.erased(),
            r.benefit_code.erased(),
        ] {
            copy_field(src, &mut row, f);
        }
        crate::invoices::documents::rows::mark_taken(&mut row);
        set(
            &mut row,
            a.invoice_line,
            i64::try_from(i + 1)
                .map_err(|_| Error::internal("забагато рядків ПН"))
                .and_then(|n| {
                    module_sdk_ledger::typed::LineRef::new(n)
                        .ok_or_else(|| Error::internal("забагато рядків ПН"))
                })?,
        );
        set(&mut row, a.reason_code, RowReason::Error);
        rows.push(row);
    }
    Ok(rows)
}

/// Whether the adjustment is to a redundant tax invoice (Порядок № 1307 п. 25, тип причини 20).
/// Such an adjustment books nothing and, together with the invoice it adjusts, stays out of the
/// return.
pub fn is_redundant(doc: &Document) -> Result<bool> {
    Ok(doc.doc_type == TAX_ADJUSTMENT && doc.header.read(H.redundant)? == Some(true))
}

/// The latest adjustment registered in ЄРПН to the redundant tax invoice that `doc` corrects, for an
/// adjustment of type 20. With it, the supplier registers the adjustment, whose sections А and Б
/// stay blank and which names the earlier adjustment (Порядок № 1307 п. 25 абз. 7–9).
pub fn earlier_of_redundant(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Document>> {
    if !is_redundant(doc)? {
        return Ok(None);
    }
    let Some(invoice) = doc.header.read(H.tax_invoice)? else {
        return Ok(None);
    };
    let own = AnyDocRef(doc.id);
    let others = adjustments_of(ctx, &invoice.id(), Some(&own))?;
    let mut earlier = None;
    for other in others {
        if other.is_posted()
            && !other.deletion_mark
            && !is_redundant(&other)?
            && erpn::submission(ctx, &other.id)?.is_some_and(|s| s.registered_at.is_some())
        {
            earlier = Some(other);
        }
    }
    Ok(earlier)
}

/// Whether the document `invoice` is a tax invoice of type 22, the export of separate kinds of goods
/// (п. 97 підрозд. 2 розд. XX ПКУ).
pub fn special_export(ctx: &dyn module_sdk_ledger::BoundedReads, invoice: &Id) -> Result<bool> {
    use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
    let Some(doc) = ctx.document_opt(invoice)? else {
        return Ok(false);
    };
    Ok(doc.doc_type == TAX_INVOICE
        && doc.header.read(TaxInvoiceHeader::F.reason_type)? == Some(ReasonType::ExportSpecial))
}

/// Whether the adjustment changes neither the liabilities nor the volumes ([`Effect::NoChange`]:
/// the correction of an error without a change of the compensation, п. 192.1 абз. 6 ПКУ).
pub fn is_no_change(doc: &Document) -> Result<bool> {
    Ok(effect(doc)? == Effect::NoChange)
}

/// The adjusted tax invoice: only a posted one of the same counterparty, by default of the same
/// contract (soft). The picker shows the invoices up to the date of the adjustment. Posting reports
/// a later invoice on the field `date` (validate), where the fix usually is.
fn adjusted_invoice_choices(f: FieldMeta) -> FieldMeta {
    adjusted_invoice(
        f,
        "Податкова накладна «{value}» ще не проведена: розрахунок коригування проводять після неї. Проведіть ПН — «Надіслати всі неподані» в реєстрі ПН проведе й надішле спершу ПН, потім РК",
        "Податкову накладну «{value}» видано іншому покупцю: оберіть ПН покупця цього розрахунку коригування",
    )
    .choice(
        ChoiceParam::context("$dateBefore", ChoiceContextKey::Date)
            .soft()
            .message("Податкова накладна «{value}» складена пізніше за дату розрахунку коригування"),
    )
}

pub const ADJUSTMENT_KINDS: &[(&str, &str)] = AdjustmentKind::OPTIONS;

/// The tax invoice an adjustment adjusts (Порядок № 1307 п. 21): a tax invoice of the program,
/// or one drawn up in the previous program before the start of accounting, named by its number
/// and date (the advance of the opening balances).
#[derive(Debug, Clone)]
pub enum Adjusted {
    Invoice(Box<Document>),
    Previous(PreviousInvoice),
}

/// A tax invoice of the previous program as an adjustment names it: an ordinary tax invoice
/// (type of reason none, not consolidated) to the recipient of the adjustment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousInvoice {
    pub number: String,
    pub date: chrono::NaiveDate,
}

impl PreviousInvoice {
    /// The serial number of the tax invoice: the digits of its number before a «/» of a branch.
    pub fn serial(&self) -> Result<Option<i64>> {
        let head = match self.number.split_once('/') {
            Some((head, _)) => head,
            None => self.number.as_str(),
        };
        let digits: String = head.chars().filter(char::is_ascii_digit).collect();
        if digits.is_empty() {
            return Ok(None);
        }
        digits.parse().map(Some).map_err(|_| {
            Error::field(
                H.previous_invoice_number.name(),
                format!("Номер ПН «{}» задовгий", self.number),
            )
        })
    }
}

/// The tax invoice that the adjustment `doc` adjusts: the document of the program it links,
/// otherwise the tax invoice of the previous program that its number and date name. Returns `None`
/// if there is neither (a draft that the accountant completes).
pub fn adjusted(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Adjusted>> {
    if let Some(ti) = doc.header.read(H.tax_invoice)? {
        return Ok(ctx
            .document_opt(&ti.id())?
            .map(|d| Adjusted::Invoice(Box::new(d))));
    }
    Ok(previous_invoice(doc)?.map(Adjusted::Previous))
}

/// The tax invoice that the adjustment `doc` adjusts, as a document: the tax invoice of the
/// program, or the one of the previous program read from the row of «Введення залишків» that gives
/// its number and date (`crate::invoices::queries::previous::invoice_of`, never saved). The rows of
/// the adjustment are grouped against it the same way. Returns `None` if there is no tax invoice,
/// or if it is one of the previous program that the opening balances do not hold (its rows are
/// those the accountant typed).
pub fn adjusted_document(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Document>> {
    Ok(match adjusted(ctx, doc)? {
        Some(Adjusted::Invoice(d)) => Some(*d),
        Some(Adjusted::Previous(p)) => {
            let Some(contract) = doc.header.read(H.contract)? else {
                return Ok(None);
            };
            let found = crate::invoices::queries::previous::advance_of_invoice(
                ctx, &doc.org, &contract, &p,
            )?;
            let Some((opening, advance)) = found else {
                return Ok(None);
            };
            let rates = module_sdk_ledger::vat::VatRates::on(ctx, opening.date)?;
            let name = contract_name(ctx, &contract.id())?;
            match advance.rate(&rates) {
                Some(rate) => Some(crate::invoices::queries::previous::invoice_of(
                    &opening,
                    &advance,
                    rate,
                    Some(&p),
                    &name,
                )?),
                None => None,
            }
        }
        None => None,
    })
}

/// The name of a contract for a text.
fn contract_name(ctx: &dyn module_sdk_ledger::BoundedReads, contract: &Id) -> Result<String> {
    Ok(ctx
        .catalog_item_of(
            <module_sdk_ledger::kinds::Contract as module_sdk_ledger::typed::Kind>::CODE,
            contract,
        )?
        .name)
}

/// The tax invoice of the previous program an adjustment names (both its number and date).
pub fn previous_invoice(doc: &Document) -> Result<Option<PreviousInvoice>> {
    let number = doc
        .header
        .read(H.previous_invoice_number)?
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    Ok(match (number, doc.header.read(H.previous_invoice_date)?) {
        (Some(number), Some(date)) => Some(PreviousInvoice { number, date }),
        _ => None,
    })
}

/// Whether a document is an adjustment of a tax invoice of type 14 (the recipient of a
/// nonresident's services registers it itself and its correction of the tax credit goes to
/// line 13.1 / 13.2 of the return).
pub fn adjusts_reverse_charge(ctx: &ReadCtx<'_>, doc: &Document) -> Result<bool> {
    if doc.doc_type != TAX_ADJUSTMENT {
        return Ok(false);
    }
    Ok(match doc.header.read(H.tax_invoice)? {
        Some(ti) => {
            ctx.document_opt(&ti.id())?
                .map(|ti| is_reverse_charge(&ti))
                .transpose()?
                == Some(true)
        }
        None => false,
    })
}

/// Fills `invoiceLine` of the rows of an adjustment: the current row of the tax invoice (after
/// its earlier adjustments, [`groups::current_lines`]) with the same item (or the same
/// description) not taken by an earlier row of the adjustment, else the first such row, else the
/// only row of the invoice; a row of a new nomenclature names none, a new row of a change of the
/// nomenclature (code 104, «+») never does: it is not a correction of a row of the invoice (п. 23
/// Порядку № 1307).
/// A row found in the invoice that has no code of goods / services takes the code of that
/// invoice row: the adjustment corrects the indicators of that very row (п. 23 Порядку № 1307 —
/// показники рядка ПН, що коригується), and ЄРПН refuses a row without the code (п. 201.1 ПКУ).
fn fill_invoice_lines(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let (r, a) = (InvoiceRow::F, AdjustmentRow::F);
    // The tax invoice of the program or of the previous program.
    let Some(invoice) = adjusted_document(ctx, doc)? else {
        return Ok(());
    };
    let (lines, _) = groups::current_lines(ctx, &invoice, Some(doc))?;
    // The lines of the stored invoice: a malformed field is an error naming it, not «no match».
    let keys: Vec<(i64, Option<Ref<Item>>, String, String)> = lines
        .iter()
        .map(|l| {
            Ok((
                // The groups number the invoice lines themselves (a blank number reads as 0); a
                // damaged number is an error.
                l.get_i64(groups::LINE)?,
                l.read(r.item)?,
                l.read_or_default(r.description)?,
                l.read_or_default(r.uktzed)?.trim().to_string(),
            ))
        })
        .collect::<Result<_>>()?;
    let mut used: Vec<bool> = vec![false; keys.len()];
    let nomenclature = is_nomenclature(doc)?;
    for row in doc.rows_mut(ROWS) {
        if nomenclature
            && row.blank_at(a.invoice_line)
            && row
                .read(r.amount)?
                .is_some_and(|x| x.amount().is_positive())
        {
            continue;
        }
        let item = row.read(r.item)?;
        let description = row.read_or_default(r.description)?;
        let matches = |k: &(i64, Option<Ref<Item>>, String, String)| {
            (item.is_some() && k.1 == item) || (!description.is_empty() && k.2 == description)
        };
        let by_item = |k: &(i64, Option<Ref<Item>>, String, String)| item.is_some() && k.1 == item;
        let found = (0..keys.len())
            .find(|&i| !used[i] && by_item(&keys[i]))
            .or_else(|| (0..keys.len()).find(|&i| !used[i] && matches(&keys[i])))
            .or_else(|| keys.iter().position(matches));
        let explicit = !row.blank_at(a.invoice_line);
        if !explicit {
            // If no invoice row has the item, the row takes the only row of the invoice, if there
            // is just one, and otherwise none: an increase then adds a new row, and a decrease is
            // shown as the difference ([`groups`]).
            match found
                .or((keys.len() == 1).then_some(0))
                .and_then(|i| module_sdk_ledger::typed::LineRef::new(keys[i].0))
            {
                Some(line) => rows::set(row, a.invoice_line, line),
                None => row.unset(a.invoice_line),
            }
        }
        let line = row
            .read(a.invoice_line)
            // saturate: a row that names no line of the invoice is line 0, which no line has
            .map(|l| l.map_or(0, |l| l.as_i64()))
            // saturate: a malformed code of a draft is refused by the check on save; here it is none
            .ok();
        let pos = keys.iter().position(|k| Some(k.0) == line);
        if let Some(p) = pos {
            used[p] = true;
        }
        // This is the invoice row that the adjustment row names, or the one it was matched with.
        if let Some(pos) = pos.filter(|p| found == Some(*p) || (explicit && found.is_none()))
            && row.read_or_default(r.uktzed)?.trim().is_empty()
            && !keys[pos].3.is_empty()
        {
            rows::set_taken(row, r.uktzed, keys[pos].3.clone());
        }
    }
    Ok(())
}

/// Gives the rows of an adjustment that the program draws up the descriptions of the rows of the
/// invoice they correct (with what the accountant added there: a VIN code, IMEI of the units), so
/// the accountant changes the description for the new row from it, and a description other than
/// that of the invoice is one typed by hand ([`groups::NewDescription`]). An adjustment of the
/// goods themselves names the new ones.
pub(crate) fn describe_by_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    if is_nomenclature(doc)? || is_no_change(doc)? {
        return Ok(());
    }
    let Some(invoice) = adjusted_document(ctx, doc)? else {
        return Ok(());
    };
    fill_invoice_lines(ctx, doc)?;
    let (lines, _) = groups::current_lines(ctx, &invoice, Some(doc))?;
    let r = InvoiceRow::F;
    for row in doc.rows_mut(ROWS) {
        let Some(line) = row.read(AdjustmentRow::F.invoice_line)? else {
            continue;
        };
        let item = row.read(r.item)?;
        for l in &lines {
            if l.get_i64(groups::LINE)? == line.as_i64()
                && item.is_some()
                && l.read(r.item)? == item
            {
                rows::set_taken(row, r.description, l.read_or_default(r.description)?);
            }
        }
    }
    Ok(())
}

impl DocumentType for TaxAdjustment {
    /// Those it was submitted to ЄРПН with ([`erpn::requisites`]).
    fn keeps_own_requisites(&self) -> bool {
        true
    }

    fn kept_requisites(
        &self,
        ctx: &ReadCtx<'_>,
        doc: &Document,
    ) -> Result<Option<Vec<KeptRequisite>>> {
        erpn::requisites::against_cards(ctx, doc)
    }

    /// Setting the flag «Зайво складена ПН» on an adjustment whose table holds no change yet (only
    /// the rows «на підставі» the invoice, or none) decreases the invoice in full: every row of it
    /// with «−», code 301, a decrease for an error (Порядок № 1307 п. 25). Otherwise the table
    /// would have to be typed by hand, row by row, against the invoice.
    fn fields_changed(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        use crate::model::codes::{AdjustmentKind, AdjustmentReason};
        if !changed.iter().any(|c| c == H.redundant.name()) || !is_redundant(doc)? {
            return Ok(());
        }
        // A change the accountant has entered (a quantity or an amount other than zero) is kept. A
        // value that is not a number is an error of its field.
        let r = InvoiceRow::F;
        for row in doc.rows(ROWS) {
            if row.read(r.qty)?.is_some_and(|q| !q.is_zero())
                || row.read(r.amount)?.is_some_and(|a| !a.is_zero())
            {
                return Ok(());
            }
        }
        let Some(invoice) = doc.header.read(H.tax_invoice)?.map(|l| l.id()) else {
            return Ok(());
        };
        let Some(invoice) = ctx.document_opt(&invoice)? else {
            return Ok(());
        };
        doc.header.write(H.kind, AdjustmentKind::Decrease);
        doc.header.write(H.reason, AdjustmentReason::Error);
        *doc.rows_mut(ROWS) = match earlier_of_redundant(ctx, doc)? {
            Some(_) => Vec::new(),
            None => redundant_rows(&invoice)?,
        };
        Ok(())
    }

    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            TAX_ADJUSTMENT,
            "Розрахунок коригування",
            "Розрахунки коригування")
.total_labels(&crate::invoices::documents::rows::InvoiceTotals::LABELS).moves(&["vat.invoices"])
        .capability(Cap::VatAdjustment(Side::Customer))
        .number_prefix("РК-")
        .hryvnia_only()
        .based_on(&[TAX_INVOICE])
        // The documents that change an invoiced supply or give back its money (п. 192.1 ПКУ).
        .based_on_capability(Cap::SupplyReturn(Side::Customer))
        .based_on_capability(Cap::SupplyPriceChange(Side::Customer))
        .based_on_capability(Cap::MoneyPayment(HolderKind::Bank))
        .based_on_capability(Cap::MoneyPayment(HolderKind::Cash))
        // An adjustment corrects a tax invoice already drawn up (п. 192.1 ПКУ), so it is not dated
        // before it. The error goes on «Дата», where the fix usually is.
        .base_date(
            BaseDate::consumes("коригують уже складену податкову накладну (п. 192.1 ПКУ)")
                .of(&[TAX_INVOICE])
                .field_on_date(H.tax_invoice.name())
                .message("Дата РК не може бути раніше дати податкової накладної ({baseDate}): {reason}, а «{base}» складено пізніше за {date}"),
        )
        .base_date(
            BaseDate::consumes("коригують зміну, яку записав цей документ (п. 192.1 ПКУ)")
                .of_capability(Cap::SupplyReturn(Side::Customer))
                .of_capability(Cap::SupplyPriceChange(Side::Customer))
                .of_capability(Cap::MoneyPayment(HolderKind::Bank))
                .of_capability(Cap::MoneyPayment(HolderKind::Cash)),
        )
        // An adjustment of a tax invoice is made «до податкової накладної» (п. 192.1 ПКУ), so it
        // takes that invoice's buyer and contract, which are read-only while the invoice is its
        // base.
        .base_side(
            BaseSide::header(H.counterparty)
                .fixed()
                .message("Розрахунок коригування складено на підставі «{base}», де покупець — «{expected}»: коригування до цієї ПН стосується лише його, а не «{value}»"),
        )
        .base_side(BaseSide::header(H.contract).fixed())
        .header_of::<TaxAdjustmentHeader>()
        .tables_of::<AdjustmentTables>()
        .totals_of::<InvoiceTotals>()
    }

    /// Only a posted tax invoice is adjusted, by a posted document of the change.
    fn based_on_check(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        crate::invoices::documents::based_on::adjustment(ctx, src)
    }

    /// A decrease shows its total with «−» in the journal, as in the registry of tax invoices and
    /// in розділ А of the form.
    fn journal_sign(&self, doc: &Document) -> Result<i32> {
        // The totals of a change of the nomenclature are signed themselves; a damaged kind is the
        // error naming it, not a decrease.
        Ok(if row_sign(doc.header.read(H.kind)?) > 0 {
            1
        } else {
            -1
        })
    }

    fn extra_json(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<Option<Value>> {
        erpn_extra(ctx, doc)
    }

    /// [`Phase::Edit`]: details without which ЄРПН rejects the document (УКТЗЕД / ДКПП, unit) are shown at save and post time but do not block posting ([`rows::registration_warnings`]). [`Phase::Withdraw`]: an adjustment registered in ЄРПН (or under review, or awaiting the buyer) cannot be unposted or marked for deletion ([`erpn::check_can_unpost`]). The warnings that read the other adjustments of the invoice and the books run on posting ([`Self::check_books`]).
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit => return Ok(()),
            Phase::Withdraw => return erpn::check_can_unpost(ctx, doc, "Розрахунок коригування"),
        }
        out.notices(rows::registration_warnings(ctx, doc)?);
        // A nonresident without «Країна» gets a warning here; in the file for ЄРПН it is an error.
        let counterparty = doc
            .header
            .read(TaxAdjustmentHeader::F.counterparty)?
            .map(|c| c.id());
        if let Some(msg) =
            crate::invoices::regforms::nonresident_without_country(ctx, counterparty)?
        {
            out.notice(Notice::on(
                VatNotice::NonresidentCountryMissing,
                TaxAdjustmentHeader::F.counterparty.error(msg),
            ));
        }
        out.notices(non_payer::warning(ctx, doc)?);
        out.notices(services_return_warning(ctx, doc)?);
        out.notices(regime_change_date_warning(doc)?);
        Ok(())
    }

    /// The warnings of posting, which read other documents and the books: rows that a decrease
    /// cannot show against the current rows of the invoice after its earlier adjustments
    /// ([`groups::warnings`]), a decrease that the books do not record
    /// ([`unbacked_decrease_warning`]) and a date that is not the date of the change
    /// ([`change_date`]; before a return it is an error).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase == Phase::Commit && out.shows_warnings() {
            out.notices(groups::warnings(ctx, doc)?);
            out.notices(invariants::other_goods_warnings(ctx, doc)?);
            out.notices(unbacked_decrease_warning(ctx, doc)?);
            out.notices(change_date::warning(ctx, doc)?);
        } else if phase == Phase::Commit {
            out.errors(change_date::too_early(ctx, doc)?);
        }
        Ok(())
    }

    /// Fills the sequential number under monthly numbering (п. 6 Порядку № 1307). It reads the
    /// documents of the month, so it runs only on saving ([`numbering::fill`]).
    fn fill_on_save(
        &self,
        ctx: &dyn module_sdk_ledger::PostingReads,
        doc: &mut Document,
    ) -> Result<()> {
        numbering::fill(ctx, doc)
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        if let Some(ti) = doc.header.read(H.tax_invoice)?
            && let Some(src) = ctx.document_opt(&ti.id())?
        {
            for key in [H.counterparty.erased(), H.contract.erased()] {
                rows::fill_field(&src.header, &mut doc.header, key);
            }
        }
        fill_invoice_lines(ctx, doc)?;
        rows::recalc_document_rows(ctx, doc)?;
        // A correction without a change of the sums has no sums of its own; a change of the
        // nomenclature keeps its signed rows even when they give zero.
        if doc.header.read(H.kind)? == Some(AdjustmentKind::NoChange) {
            rows::zero_change_rows(doc);
        }
        groups::store(ctx, doc)
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }

    /// Keeps the ЄРПН state «не подано» in step with the books: posting writes it, while unposting
    /// and the deletion mark remove it, in the same transaction as the transition. So registration
    /// deadlines can find unregistered documents through the index of the states instead of reading
    /// every document of 1095 days ([`erpn::keep_in_step`]).
    fn after(
        &self,
        tx: &mut WriteCtx<'_>,
        doc: &Document,
        _event: module_sdk_ledger::document::Event,
    ) -> Result<()> {
        erpn::keep_in_step(tx, doc)
    }
}

/// Fills `doc` with the adjustment the generator would draw up (`draft`): the invoice with its
/// buyer and contract, the kind, the reason, the document of the change, the date and the rows.
fn take_generated(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &mut Document,
    draft: &Document,
) -> Result<()> {
    let generated = TaxAdjustmentHeader::read_draft(&draft.header).strict()?;
    doc.header.write_opt(H.tax_invoice, generated.tax_invoice);
    doc.header.write_opt(H.counterparty, generated.counterparty);
    doc.header.write_opt(H.contract, generated.contract);
    if let Some(kind) = generated.kind {
        doc.header.write(H.kind, kind);
    }
    if let Some(reason) = generated.reason {
        doc.header.write(H.reason, reason);
    }
    if let Some(source) = generated.source_document {
        doc.header.write(H.source_document, source);
    }
    let closed = ctx
        .lock_date(&doc.org)?
        .is_some_and(|lock| draft.date <= lock);
    if !closed || doc.date < draft.date {
        doc.date = draft.date;
    }
    *doc.rows_mut(ROWS) = draft.rows(ROWS).to_vec();
    doc.comment = draft.comment.clone();
    describe_by_invoice(ctx, doc)
}

/// «Розрахунок коригування» на підставі the document of the change: a return of the buyer, a change
/// of the price, a refund. The generator tells which tax invoice it corrects and by how much
/// ([`crate::invoices::documents::generator::adjustment_on`]); a change spread over several
/// invoices gives the next one each time.
macro_rules! on_the_change {
    ($($marker:ty),* $(,)?) => {$(
        impl FromBasis<ByCap<$marker>> for TaxAdjustment {
            fn from_basis(
                basis: &CapSource<NoFields>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                let draft = taken.rest(|_| {
                    crate::invoices::documents::generator::adjustment_on(ctx, &basis.doc)
                })?;
                take_generated(ctx, doc, draft.get())?;
                Ok(draft.map(|_| ()))
            }
        }
    )*};
}

on_the_change!(
    SupplyReturnCustomer,
    SupplyPriceChangeCustomer,
    MoneyPaymentBank,
    MoneyPaymentCash,
);

/// «Розрахунок коригування» на підставі «Податкова накладна» adjusts that invoice and takes its
/// buyer and contract. If the books record a decrease for the invoice (a return, a refund, a
/// «Коригування реалізації»), it gives the reason, the document and the rows, as the generator
/// draws them up. Without one, the adjustment gets the invoice rows with no change and no reason.
impl FromBasis<TaxInvoice> for TaxAdjustment {
    fn from_basis(
        basis: &DocDraft<TaxInvoice>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let src = &basis.doc;
        doc.header
            .write(H.tax_invoice, module_sdk_ledger::typed::Link::new(src.id));
        // Takes the deal party and contract of the invoice (they use the same keys).
        if let Some(cp) = basis.header.counterparty {
            doc.header.write(H.counterparty, cp);
        }
        if let Some(contract) = basis.header.contract {
            doc.header.write(H.contract, contract);
        }
        // The date is that of the decrease (п. 192.1 ПКУ, [`change_date`]), not the day of the entry.
        // In a closed period it stays the date of the draft, which can be saved.
        //
        // The decrease the books hold for this invoice (a return, a refund, a «Коригування
        // реалізації») gives the reason, the document and the rows, as the generator draws them up
        // (not a return of the whole invoice for a decrease of the price of a service; п. 192.1
        // ПКУ, п. 23 Порядку № 1307).
        //
        // The decrease no adjustment covers yet is the remainder of the invoice: a second
        // adjustment «на підставі» it takes the next one.
        let pending = taken
            .rest(|_| crate::invoices::documents::generator::pending_adjustment_for(ctx, src))?;
        if let Some(draft) = pending.get() {
            take_generated(ctx, doc, draft)?;
            return Ok(pending.map(|_| ()));
        }
        // With no decrease in the books, the rows of the invoice come without the change and
        // without the reason: the accountant states what changed. A return is not assumed, because
        // the amounts of a decrease rest on the document of the change (п. 192.1 ПКУ).
        let (lines, _) = groups::current_lines(ctx, src, None)?;
        let rows: Vec<Row> = lines
            .into_iter()
            .map(|mut row| -> Result<Row> {
                // The groups number the invoice lines themselves (a blank number reads as 0, no
                // line); a damaged number is an error, never the first line.
                let line = row.get_i64(groups::LINE)?;
                let r = InvoiceRow::F;
                row.remove(groups::LINE);
                rows::remove_fields(
                    &mut row,
                    &[
                        r.qty.erased(),
                        r.price.erased(),
                        r.amount.erased(),
                        r.vat.erased(),
                        r.total.erased(),
                    ],
                );
                // Keeps the description, the code, the unit and the rate of the invoice line.
                rows::mark_taken(&mut row);
                if let Some(line) = module_sdk_ledger::typed::LineRef::new(line) {
                    rows::set(&mut row, AdjustmentRow::F.invoice_line, line);
                }
                Ok(row)
            })
            .collect::<Result<_>>()?;
        *doc.rows_mut(ROWS) = rows;
        doc.header.unset(H.reason);
        Ok(taken.whole())
    }
}

/// Warns about a decrease of the liabilities that the books do not record: a decreasing adjustment
/// without the document of the change (`sourceDocument`) whose amount is more than the decreases of
/// the first event of the contract that have no adjustment yet (a return, a refund, a «Коригування
/// реалізації»). Under п. 192.1 ПКУ, liabilities are adjusted when the consideration changes. A
/// correction of an error of the invoice (`ERROR`) has no such document.
fn unbacked_decrease_warning(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Notice>> {
    // saturate(input): `unbacked_decrease_warning` reads the input of a form, a card or a draft
    // before it is saved; the generic check of the save reports a malformed field
    let h = TaxAdjustmentHeader::read_draft(&doc.header).value;
    if is_increase(doc)?
        || is_no_change(doc)?
        || h.reason == Some(AdjustmentReason::Error)
        || !doc.header.blank_at(H.source_document)
    {
        return Ok(None);
    }
    let total = doc
        .totals
        .read(InvoiceTotals::F.total)?
        // saturate: a blank total of the adjustment is zero, as the form shows it
        .unwrap_or_default()
        .abs();
    if !total.is_positive() {
        return Ok(None);
    }
    let Some(ti) = doc
        .header
        .read(H.tax_invoice)?
        .map(|r| ctx.document_opt(&r.id()))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let pending: Amount = crate::invoices::documents::generator::pending_decreases(ctx, &ti)?
        .iter()
        .map(|s| -s.delta())
        .sum();
    if total <= pending {
        return Ok(None);
    }
    let what = if pending.is_positive() {
        format!(
            "зменшення першої події без розрахунку коригування — лише {}",
            money(pending)
        )
    } else {
        "повернення, зміни ціни чи повернення авансу, до яких ще немає розрахунку коригування, немає".to_string()
    };
    Ok(Some(Notice::on(
        VatNotice::DecreaseNotInBooks,
        FieldError::new(
            ROWS,
            format!(
                "Облік не підтверджує зменшення податкових зобов'язань на {} з ПДВ: за договором ПН {} {what}. Розрахунок коригування на зменшення складають на зміну суми компенсації, відображену в обліку (п. 192.1 ПКУ): проведіть «Коригування реалізації» чи «Повернення від покупця» і створіть РК на підставі ПН — він заповниться за тим документом",
                money(total),
                ti.number
            ),
        ),
    )))
}

/// Warns when an adjustment whose rows are all services gives the reason «Повернення товарів». A
/// service cannot be returned: its volume (102) or its price (101) changes (the ДПС codes of
/// reasons, п. 23 Порядку № 1307).
fn services_return_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    if doc.header.read(H.reason)? != Some(AdjustmentReason::Return) {
        return Ok(None);
    }
    let rows = doc.rows(ROWS);
    if rows.is_empty() {
        return Ok(None);
    }
    for row in rows {
        let Some(item) = row.read(InvoiceRow::F.item)? else {
            return Ok(None);
        };
        let service = match ctx.catalog_item_opt(&item.id())? {
            Some(i) => rows::is_service(&i)?,
            None => false,
        };
        if !service {
            return Ok(None);
        }
    }
    Ok(Some(Notice::on(
        VatNotice::ServicesReturnReason,
        FieldError::new(
            H.reason.name(),
            "Причина «Повернення товарів», а в розрахунку коригування лише послуги: послуги не повертають. Для зміни вартості оберіть «Зміна ціни» (код 101), для зміни обсягу — «Зміна кількості» (код 102)",
        ),
    )))
}

/// Warns about a decrease for the reason «Зміна номенклатури»: the advance is offset by a supply
/// under another VAT regime («Без ПДВ» against a rate with VAT), which gives the code 103 and a new
/// tax invoice. Both, and the liabilities, are dated by the change of the subject of the supply that
/// a document confirms before the shipment, otherwise by the shipment. The program learns of such a
/// document from the «Ручна операція» that moves the advance to the contract of the supplementary
/// agreement (`manual_operation::advance` of the core): with the advance «Без ПДВ» on 03.03, the
/// agreement on 25.03 and the shipment on 10.04 the VAT 1 000,00 is of March. An advance left under
/// its contract is offset by the shipment, and the accountant is told what the date rests on.
fn regime_change_date_warning(doc: &Document) -> Result<Option<Notice>> {
    if doc.header.read(H.kind)? != Some(AdjustmentKind::Decrease)
        || doc.header.read(H.reason)? != Some(AdjustmentReason::Nomenclature)
    {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        VatNotice::RegimeChangeDate,
        FieldError::new(
            H.reason.name(),
            "Аванс зараховано постачанням іншого режиму ПДВ («Без ПДВ» проти ставки з ПДВ): розрахунок коригування (код причини 103), нову податкову накладну й зобов'язання датовано відвантаженням. Якщо предмет постачання змінено документом до відвантаження (додаткова угода, специфікація), їхня дата — дата цього документа: заведіть для угоди окремий договір, датою угоди перенесіть на нього аванс ручною операцією Дт 681 Кт 681, відвантаження оформіть за цим договором і сформуйте податкові документи ще раз",
        ),
    )))
}
