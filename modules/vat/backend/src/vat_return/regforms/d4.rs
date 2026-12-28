//! Д4 (J0299326): the supplies that are not an object of VAT (table 1) and the exempt ones by the
//! code of the benefit (table 2). The volumes of the purchases used in the exempt supplies (графи
//! 6–9 of table 2) are in [`super::d4_purchases`].

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::core_catalogs::{EsvPayerKind, OrganizationData};
use module_sdk_ledger::kernel::{Rounding, format_date_ua};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::VatReturnPeriod;
use module_sdk_ledger::typed::{Kind, TypedRow};
use module_sdk_ledger::vat::benefits::{contract_is_defence_state, exclusion};
use module_sdk_ledger::vat::{VAT_BENEFIT_CONDITIONAL, VatRates, is_vat_benefit_code};
use module_sdk_ledger::xml::FormData;
use module_sdk_ledger::xml::forms::{Dec0, Dec2, Int, J0299326, J0299326Code};

use super::d4_purchases::{ExemptPurchases, exempt_purchases};
use super::j0200126::{put_amount, rounded_cell};
use super::period::over;
use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::rows::{InvoiceRow, ROWS, benefit_code_of};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::queries::not_object::{
    GOODS_ABROAD_NORM, GOODS_ABROAD_OPERATION, goods_supplied_abroad, is_not_object_row,
    supplied_abroad,
};
use crate::model::benefit_codes::{HandbookCheck, handbook_check};
use crate::rules::VatNotice;
use crate::vat_return::queries::declaration::{
    NotObjectOperation, exempt_volumes, months_of, not_object_operations,
};
use crate::vat_return::registers::settings;

/// The exempt supplies of a period by the code of their VAT benefit.
pub(crate) type ByCode = BTreeMap<String, ExemptSupplies>;

/// The exempt supplies of one code of a VAT benefit in a period ([`exempt_supplies_by_code`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExemptSupplies {
    /// Графа 2 of table 2 of Д4.
    pub(crate) name: String,
    /// The volume without VAT less its adjustments (графа 5): negative when the period only gives
    /// supplies back.
    pub(crate) amount: Amount,
    /// Whether every supply of the code is one that the law takes out of п. 198.5 ПКУ on its date
    /// and under its contract (the list `vat_benefit_exclusions` with its condition of the state
    /// contract); its columns 6–9 then stay empty. A code with both kinds of supplies in the period
    /// shares the purchases like any other (unverified: the form has one row per code).
    pub(crate) no_compensation: bool,
    /// The volume of the supplies of this code that the law takes out of ст. 199 ПКУ.
    pub(crate) no_share: Amount,
}

/// The exempt supplies of `months` by the code of their VAT benefit (table 2 of Д4, columns 2, 3 and
/// 5): the exempt rows of the documents that line 5.1 of the return counts, with the adjustments of
/// line 5.1.1 ([`exempt_volumes`]), under the code of the row (else of the contract, else of the
/// item card), with what the list of the exclusions switches off for each on the date of its supply
/// and under its contract.
pub(crate) fn exempt_supplies_by_code(
    ctx: &dyn PostingReads,
    org: &Id,
    months: &[Period],
) -> Result<ByCode> {
    let mut by_code = ByCode::new();
    for (id, volume) in over(months, |p| exempt_volumes(ctx, org, p))? {
        let Some(doc) = ctx.document_opt(&id)? else {
            continue;
        };
        let contract = doc
            .header
            .read(TaxInvoiceHeader::F.contract)?
            .map(|c| c.id());
        let supply = Supply {
            defence: contract_is_defence_state(ctx, contract.as_ref())?,
            on: supplied_on(ctx, &doc)?,
        };

        let mut rows: Vec<(&Row, Amount)> = Vec::new();
        for row in doc.rows(ROWS) {
            if row.text_at(InvoiceRow::F.vat_rate)? == "EXEMPT" {
                rows.push((row, row.get_amount("amount")?));
            }
        }
        // An adjustment that decreases holds its rows positive; the volume has the sign.
        let sum: Amount = rows.iter().map(|(_, amount)| *amount).sum();
        let negate = sum.is_positive() && volume.is_negative();
        for (row, amount) in rows {
            let amount = if negate { -amount } else { amount };
            add_exempt_row(ctx, &mut by_code, &doc, (row, amount), supply)?;
        }
    }
    Ok(by_code)
}

/// What the list of the exclusions asks of an exempt supply.
#[derive(Debug, Clone, Copy)]
struct Supply {
    /// Its contract is a state contract of defence.
    defence: bool,
    on: Date,
}

/// The date of the supply of a tax document: an adjustment changes the supply of its tax invoice.
fn supplied_on(ctx: &dyn PostingReads, doc: &Document) -> Result<Date> {
    if doc.doc_type != TAX_ADJUSTMENT {
        return Ok(doc.date);
    }
    let invoice = match doc.header.read(TaxAdjustmentHeader::F.tax_invoice)? {
        Some(link) => ctx.document_opt(&link.id())?,
        None => None,
    };
    Ok(match invoice {
        Some(invoice) => invoice.date,
        None => doc.date,
    })
}

fn add_exempt_row(
    ctx: &dyn PostingReads,
    by_code: &mut ByCode,
    doc: &Document,
    (row, amount): (&Row, Amount),
    supply: Supply,
) -> Result<()> {
    // Takes the code of the row, else of the contract, else of the item card.
    let code = benefit_code_of(ctx, doc, row)?;
    let name = match &code {
        Some(code) => format!("Операції, звільнені від оподаткування (код пільги {code})"),
        None => "Операції, звільнені від оподаткування".to_string(),
    };
    // Accepts a VAT benefit code of the handbook or the conditional code (type DGCodPilg1406 of the
    // XSD). The tax invoice and the item card admit no other, so the conditional code replaces only
    // a code of a document saved before that check.
    let code = match code {
        Some(code) if is_vat_benefit_code(&code) => code,
        Some(_) | None => VAT_BENEFIT_CONDITIONAL.to_string(),
    };
    let excluded = exclusion(ctx, supply.on, &code, supply.defence)?;

    let supplies = by_code.entry(code).or_insert_with(|| ExemptSupplies {
        name,
        amount: Amount::ZERO,
        no_compensation: true,
        no_share: Amount::ZERO,
    });
    supplies.amount += amount;
    supplies.no_compensation &= excluded.as_ref().is_some_and(|x| x.no_compensation);
    if excluded.is_some_and(|x| x.no_share) {
        supplies.no_share += amount;
    }
    Ok(())
}

/// Maps the codes of table 2 of Д4 to the handbooks of the ДПС on the date of the filing
/// (`filed_on`, the day of the file, as Д1 takes it): Порядок № 21, розд. V-1 п. 2 (ред. наказу
/// № 400) says «У разі відсутності коду пільги у довідниках податкових пільг станом на дату подання
/// декларації у графі 3 … проставляється умовний код «99999999»». A code that the handbook in force
/// on that date does not have joins the row of «99999999» (графа 2 keeps the name with the code of
/// the tax invoice), and the file says so. A code whose benefit has ended according to the handbook
/// stays, because the handbook has it. Without a built-in handbook on the date, the codes stay.
fn on_filing_date(
    ctx: &ReadCtx<'_>,
    by_code: ByCode,
    filed_on: Date,
    notices: &mut Vec<Notice>,
) -> Result<ByCode> {
    let mut out: ByCode = ByCode::new();
    for (code, e) in by_code {
        let code = match handbook_check(ctx, filed_on, &code)? {
            HandbookCheck::Missing { handbook } => {
                notices.push(Notice::new(
                    VatNotice::D4BenefitCodeConditional,
                    format!(
                    "Д4, таблиця 2: коду пільги {code} немає в Довідниках податкових пільг ДПС на дату подання {} ({handbook}) — у графі 3 умовний код 99999999 (Порядок № 21, розд. V-1 п. 2). Якщо ДПС уже затвердила новіший довідник з цим кодом, додайте його версією норми «Коди пільг з ПДВ за Довідниками податкових пільг ДПС»",
                    format_date_ua(filed_on)
                ),
                ));
                VAT_BENEFIT_CONDITIONAL.to_string()
            }
            HandbookCheck::NoHandbook
            | HandbookCheck::Conditional
            | HandbookCheck::Listed
            | HandbookCheck::NotInForce { .. } => code,
        };
        match out.entry(code) {
            Entry::Vacant(v) => {
                v.insert(e);
            }
            Entry::Occupied(mut o) => {
                let m = o.get_mut();
                m.amount += e.amount;
                m.no_compensation &= e.no_compensation;
                m.no_share += e.no_share;
            }
        }
    }
    Ok(out)
}

/// Builds Д4 by the form of наказ № 21 у ред. наказу № 400 (ЗІР 101.24 № 42244):
///
/// * table 1, part 1 (`T11…`, total `R011G4`): the supplies that are not an object of VAT (ст. 196
///   ПКУ); part 2 (`T12…`, `R012G4`): the services supplied outside the customs territory and those
///   whose place of supply is abroad under п. 186.2, 186.3 ПКУ; графа 2 is the name of the
///   operation, графа 3 the norm of the Code, графа 4 the volume; `R01G4` goes to line 5;
/// * table 2: the exempt supplies by the code of the benefit (Порядок № 21, розд. V-1 п. 2): графа
///   2 is the name, графа 3 the code (a code that is not a VAT code of the handbook, `1406…`, gets
///   the conditional «99999999», розд. V-1 п. 2 абз. 3; the XSD admits no other), графа 5 the
///   volume with the adjustments of the period (`R02G5` goes to lines 5 and 5.1, and line 5.1 is «з
///   урахуванням коригування»). Графа 4, the VAT not paid because of the benefit,
///   follows the formula of розд. V-1 п. 3 with the volumes of the purchases used in the exempt
///   supplies of the period (графи 6–9, [`super::d4_purchases::exempt_purchases`]).
pub(super) fn annex_d4(
    ctx: &ReadCtx<'_>,
    org: &Id,
    filed_on: Date,
    span: &VatReturnPeriod,
    code: J0299326Code,
    notices: &mut Vec<Notice>,
) -> Result<FormData> {
    let mut f = J0299326::new();
    let by_code = on_filing_date(
        ctx,
        exempt_supplies_by_code(ctx, org, &months_of(span))?,
        filed_on,
        notices,
    )?;
    put_exempt(&mut f, ctx, org, span, &by_code)?;

    let operations = not_object_rows(ctx, org, span)?;
    put_not_object(&mut f, &operations);
    put_disability_shares(&mut f, ctx, org, span, !by_code.is_empty(), notices)?;
    Ok(f.into_data(code))
}

/// Writes table 3: the indicators by which the payer is an enterprise of persons with disabilities,
/// as entered in the settings of the return. Such an enterprise files them when it supplies under
/// an exemption (Порядок № 21 розд. III п. 14), so a blank table is a warning.
fn put_disability_shares(
    f: &mut J0299326,
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    exempt: bool,
    notices: &mut Vec<Notice>,
) -> Result<()> {
    let s = settings::load(ctx, org, Period::of(span.to()))?;
    if let Some(shares) = &s.disabled_shares {
        f.R04G2 = shares.staff.map(whole_percent);
        f.R05G2 = shares.payroll.map(whole_percent);
        f.R06G2 = shares.processing.map(whole_percent);
    }

    let card = ctx.catalog_item_of(Organization::CODE, org)?;
    let founded =
        card.data.read(OrganizationData::F.esv_payer_kind)? == Some(EsvPayerKind::DisabledNgo);
    if founded && exempt && s.disabled_shares.is_none() {
        notices.push(Notice::new(
            VatNotice::D4DisabilitySharesMissing,
            "Додаток 4, таблиця 3: підприємство громадської організації осіб з інвалідністю постачає зі звільненням від ПДВ, а відсотки чисельності, фонду оплати праці та витрат з переробки не вказано — заповніть їх у налаштуваннях декларації за період (Порядок № 21, розд. III п. 14)",
        ));
    }
    Ok(())
}

/// A percent of table 3 (whole, as the form has it).
fn whole_percent(percent: u32) -> Dec0 {
    Dec0::round_uah(percent)
}

/// Writes table 2: every benefit with the purchases used in its supplies.
fn put_exempt(
    f: &mut J0299326,
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    by_code: &ByCode,
) -> Result<()> {
    // A benefit that the law takes out of п. 198.5 ПКУ (the list `vat_benefit_exclusions` on the
    // date of each supply and under its contract) used no purchase with liabilities under п. 198.5
    // / 199.1, so columns 6–9 belong to the other benefits (Порядок № 21 розд. V-1 п. 3 counts the
    // purchases «на такі операції платником податку нараховано податкові зобов'язання відповідно до
    // пункту 198.5 статті 198 та пункту 199.1 статті 199»). Its column 4 is its whole volume × 20
    // %. If every benefit is excluded, the purchases stay split over all of them.
    let all_excluded = by_code.values().all(|e| e.no_compensation);
    let shares_purchases = |e: &ExemptSupplies| all_excluded || !e.no_compensation;
    let sharing = by_code.values().filter(|e| shares_purchases(e)).count();
    // Only the benefits that share the purchases form the basis of their split.
    let split_over: Amount = by_code
        .values()
        .filter(|e| shares_purchases(e))
        .map(split_weight)
        .sum();

    // The purchases used in the exempt supplies (columns 6–9) and the VAT not paid because of the
    // benefit (column 4), split by the benefits in proportion to their volume.
    let used = exempt_purchases(ctx, org, span)?;
    // The formula of розд. V-1 п. 3 Порядку № 21 multiplies every volume by 20 %, regardless of the
    // purchase rate: 20 % is the basic rate of the period (пп. «а» п. 193.1 ПКУ, taken from the
    // history of the rates).
    let benefit_rate = VatRates::on(ctx, span.to())?.standard_percent()?;

    let mut left = used;
    let mut shared = 0usize;
    let mut total_not_paid = Amount::ZERO;
    let mut total_used = ExemptPurchases::default();
    for (n, (code, supplies)) in (1u32..).zip(by_code) {
        // The last benefit takes the rest, so the columns add up to the purchases of the period.
        let part = if shares_purchases(supplies) {
            shared += 1;
            if shared == sharing {
                left
            } else {
                used.share(split_weight(supplies), split_over)
            }
        } else {
            ExemptPurchases::default()
        };
        left = left.minus(part);
        total_used.plus(part);

        f.T2RXXXXG2S.set(n, supplies.name.as_str());
        f.T2RXXXXG3.set(n, Int::code(code.as_str()));
        f.T2RXXXXG5.set(n, supplies.amount);
        put_amount(&mut f.T2RXXXXG6, n, part.rate20);
        put_amount(&mut f.T2RXXXXG7, n, part.rate7);
        put_amount(&mut f.T2RXXXXG8, n, part.exempt_or_zero);
        put_amount(&mut f.T2RXXXXG9, n, part.rate14);

        // By розд. V-1 п. 3 Порядку № 21, ΣПП = V пост. зв. × 20 % − (V прид. 20 % + V прид. 7 % +
        // V прид. 0 %/зв. + V прид. 14 %) × 20 %. A negative sum is not filled in (виноска **
        // бланка).
        let not_paid = (supplies.amount - part.sum()).percent(benefit_rate, Rounding::Kopeck);
        if not_paid.is_positive() {
            f.T2RXXXXG4.set(n, not_paid);
            total_not_paid += not_paid;
        }
    }

    f.R02G4 = rounded_cell(total_not_paid);
    // The графа 5 of every benefit goes to lines 5 and 5.1, not only of those that share the
    // purchases.
    f.R02G5 = rounded_cell(by_code.values().map(|e| e.amount).sum());
    f.R02G6 = rounded_cell(total_used.rate20);
    f.R02G7 = rounded_cell(total_used.rate7);
    f.R02G8 = rounded_cell(total_used.exempt_or_zero);
    f.R02G9 = rounded_cell(total_used.rate14);
    Ok(())
}

/// The weight of a benefit in the split of the purchases: a period that only gives its supplies back
/// used none.
fn split_weight(supplies: &ExemptSupplies) -> Amount {
    supplies.amount.max_of(Amount::ZERO)
}

/// The key of a row of table 1; the rows go in its order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NotObjectRow {
    /// Part 2, services abroad (пп. «б» п. 185.1, п. 186.2–186.3 ПКУ); otherwise part 1, supplies
    /// that are not an object of VAT (ст. 196 ПКУ).
    abroad: bool,
    /// Графа 3.
    norm: String,
    /// Графа 2.
    operation: String,
}

/// The volumes of table 1, by the name of the operation and the norm.
fn not_object_rows(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<BTreeMap<NotObjectRow, Amount>> {
    let mut rows: BTreeMap<NotObjectRow, Amount> = BTreeMap::new();
    for operation in over(&months_of(span), |p| not_object_operations(ctx, org, p))? {
        let Some(doc) = ctx.document_opt(&operation.recorder)? else {
            continue;
        };
        let amount = operation.amount;
        *rows
            .entry(not_object_row(ctx, &doc, operation)?)
            .or_default() += amount;
    }
    Ok(rows)
}

/// Decides the part, the norm and the name of an operation. An event that names its norm
/// (пп. 196.1.5 for the assignment of a claim) goes into part 1 regardless of the contract of its
/// document. Goods (a non-current asset) supplied where they lie outside the customs territory are
/// outside the object of VAT under пп. «а» п. 185.1 and пп. «а» п. 186.1 ПКУ, so they go into part 1
/// of table 1 with that norm, not «ст. 196» (графа 3 is «норма ПКУ (підпункт, пункт та стаття ПКУ)»,
/// ЗІР 101.24 № 42244). Services abroad go into part 2. Otherwise the general norm of the part
/// applies.
fn not_object_row(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    operation: NotObjectOperation,
) -> Result<NotObjectRow> {
    let goods = operation.norm.is_none() && goods_supplied_abroad(ctx, doc)?;
    let abroad = operation.norm.is_none() && !goods && supplied_abroad(ctx, doc)?;
    let norm = match operation.norm {
        Some(norm) => norm,
        None if goods => GOODS_ABROAD_NORM.to_string(),
        None if abroad => "пп. «б» п. 185.1, п. 186.3 ПКУ".to_string(),
        None => "ст. 196 ПКУ".to_string(),
    };

    // Puts «назва операції» into графа 2 (ЗІР 101.24 № 42244): for goods abroad the operation
    // itself, for services the names of the services.
    let mut names: Vec<String> = operation.operation.into_iter().collect();
    if goods {
        names.push(GOODS_ABROAD_OPERATION.to_string());
    } else {
        add_service_names(ctx, doc, &mut names)?;
    }
    Ok(NotObjectRow {
        abroad,
        norm,
        operation: if names.is_empty() {
            "Операції, що не є об'єктом оподаткування".to_string()
        } else {
            names.join(", ")
        },
    })
}

/// Adds the names of the rows of `doc` that are not an object of VAT, each once.
fn add_service_names(ctx: &ReadCtx<'_>, doc: &Document, names: &mut Vec<String>) -> Result<()> {
    for (table, rows) in &doc.tables {
        for row in rows {
            if !is_not_object_row(row)? {
                continue;
            }
            let name = match row.get_id("item")? {
                Some(item) => ctx
                    .catalog_item_opt(&item)?
                    .map(|card| card.name)
                    // saturate: an item not found is named blank
                    .unwrap_or_default(),
                // This is a row of another module's document, named by the label of its form.
                None => {
                    let label =
                        ctx.app()
                            .doc_field_label(&doc.doc_type, Some(table), "description");
                    row.text_of("description", &label)?
                }
            };
            let name = name.trim().to_string();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    Ok(())
}

/// Writes table 1: part 1 (`T11…`) and part 2 (`T12…`), each with its total.
fn put_not_object(f: &mut J0299326, rows: &BTreeMap<NotObjectRow, Amount>) {
    let part = |abroad: bool| (1u32..).zip(rows.iter().filter(move |(r, _)| r.abroad == abroad));
    for (n, (row, amount)) in part(false) {
        f.T11RXXXXG2S.set(n, row.operation.as_str());
        f.T11RXXXXG3S.set(n, row.norm.as_str());
        f.T11RXXXXG4.set(n, *amount);
    }
    for (n, (row, amount)) in part(true) {
        f.T12RXXXXG2S.set(n, row.operation.as_str());
        f.T12RXXXXG3S.set(n, row.norm.as_str());
        f.T12RXXXXG4.set(n, *amount);
    }

    let total = |abroad: bool| -> Amount { part(abroad).map(|(_, (_, amount))| *amount).sum() };
    let (not_object, services_abroad) = (total(false), total(true));
    f.R011G4 = (!not_object.is_zero()).then(|| Dec2::from(not_object));
    f.R012G4 = (!services_abroad.is_zero()).then(|| Dec2::from(services_abroad));
    f.R01G4 = rounded_cell(not_object + services_abroad);
}
