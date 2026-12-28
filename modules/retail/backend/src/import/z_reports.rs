//! Import of Z-reports exported by a PRRO service.
//!
//! The input is a JSON array of reports:
//!
//! ```json
//! {"prroFiscalNumber":"4000123456","zFiscalNumber":"Z-1234","shiftNumber":17,
//!  "openedAt":"2026-11-10T08:00:00","closedAt":"2026-11-10T21:05:00",
//!  "payments":{"cash":"7200.00","card":"4800.00","other":"0.00"},
//!  "returns":{"cash":"0.00","card":"0.00","other":"0.00"},
//!  "taxes":[{"rate":"20","salesGross":"12000.00","salesVat":"2000.00","returnsGross":"0","returnsVat":"0"}],
//!  "goods":[{"sku":"A-1","name":"Товар А","qty":"70","amount":"7000.00","rate":"20"}],
//!  "returnsGoods":[], "serviceIn":"0.00", "serviceOut":"0.00"}
//! ```
//!
//! The retail excise of beer and alcohol (ПКУ пп. 213.1.9) is a group of `taxes` of its own:
//! `{"type":"EXCISE","salesTax":"246.67","returnsTax":"0.00"}`.
//!
//! The rounding of the cash in the checks — `"rounding"` of `payments` and of `returns`, signed (the
//! field `RNDSUM` of the Z-report of a ПРРО: received less due); `cash` is the sum after it, the
//! rows and the tax groups — before it.
//!
//! A return row has `saleDate` (the date of the sale receipt), `saleReceipt` and `paymentForm`
//! (`CASH` / `CARD` / `OTHER`; the lower case of an older export is accepted). The date of the
//! document is the date of `closedAt` (or `date`).
//!
//! A shift that crosses midnight gives its totals by the days of its receipts
//! (`"days":[{"date":"2026-10-31","payments":{…},"returns":{…}}, …]`) and the receipt day of each
//! row (`checkDate` of `goods` / `returnsGoods`; if blank, the date of the report).

use module_sdk_ledger::notice::{Notice, Notices};
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::model::catalogs::RetailStore;
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::kernel::GrossAmount;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use crate::documents::codes::RETAIL_SALES_REPORT;
use crate::documents::common::store_field_name;
use crate::documents::fields::StoreField;
use crate::documents::retail_sales_report::{
    DayLine, Pay, Payments, ReturnLine, TaxLine, ZLineBase, ZReportHeader, ZReportTables,
    duplicates, lines_total, numbering_available, reserve_cash_order,
};
use crate::model::catalogs::Store;
use crate::model::nonpayer::ensure_contract;

/// The type of the tax group with the retail excise.
const EXCISE_GROUP: &str = "EXCISE";

/// The figures of a Z-report as its document holds them. The preview of a file before the import is
/// a dry run of the import (`dryRun: true`), so the client parses and sums nothing itself.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RetailZReportFigures")]
pub struct ZReportFigures {
    /// The shift number; absent if the file did not give it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shift_number: Option<i64>,
    /// The sales by the forms of payment: cash, card, other.
    pub cash: Amount,
    pub card: Amount,
    pub other: Amount,
    /// The sales across all payment forms (`cash + card + other`).
    pub sales: Amount,
    /// The returns across all payment forms.
    pub returns: Amount,
    /// The number of sale and return rows.
    pub goods: usize,
    pub return_goods: usize,
    /// Σ «Сума з ПДВ» over the sale rows; the first check of a Z-report compares it with `sales`
    /// ([`lines_total`]).
    pub goods_total: Amount,
    /// Σ «Сума з ПДВ» over the return rows.
    pub return_goods_total: Amount,
}

impl ZReportFigures {
    /// The figures of the Z-report document `doc`.
    pub fn of(doc: &Document) -> Result<ZReportFigures> {
        let pay = Payments::of(doc)?;
        let t = ZReportTables::F;
        let sales = doc.table_draft(t.sales).strict()?;
        let returns = doc.table_draft(t.returns).strict()?;
        Ok(ZReportFigures {
            shift_number: doc.header.read(ZReportHeader::F.shift_number)?,
            cash: pay.sales_cash,
            card: pay.sales_card,
            other: pay.sales_other,
            sales: pay.sales(),
            returns: pay.returns(),
            goods: sales.len(),
            return_goods: returns.len(),
            goods_total: lines_total(sales.iter().map(|r| r.base.amount)).amount(),
            return_goods_total: lines_total(returns.iter().map(|r| r.base.amount)).amount(),
        })
    }
}

/// The totals of the reports in a file by payment form ([`ImportResult::totals`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RetailZReportFileTotals")]
pub struct FileTotals {
    /// The number of reports in the file (created and skipped).
    pub reports: usize,
    pub cash: Amount,
    pub card: Amount,
    pub other: Amount,
    pub sales: Amount,
    pub returns: Amount,
}

impl FileTotals {
    fn add(&mut self, f: &ZReportFigures) {
        self.reports += 1;
        self.cash += f.cash;
        self.card += f.card;
        self.other += f.other;
        self.sales += f.sales;
        self.returns += f.returns;
    }
}

/// A created document.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RetailImportedZReport")]
pub struct Imported {
    /// The position of the report in the file, from 0.
    pub index: usize,
    pub id: Id,
    pub number: String,
    pub date: Date,
    pub prro_fiscal_number: String,
    pub z_fiscal_number: String,
    /// `POSTED` or `DRAFT`.
    pub status: String,
    /// Why the report stayed a draft (unrecognized goods, a refused posting): the notices of the
    /// catalogue `retail`.
    #[serde(default, skip_serializing_if = "Notices::is_empty")]
    pub problems: Notices,
    #[serde(flatten)]
    pub figures: ZReportFigures,
}

/// A report that was not imported.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RetailSkippedZReport")]
pub struct Skipped {
    pub index: usize,
    /// The date of the report (that of the document that already holds it, which is the same
    /// report).
    pub date: Date,
    pub prro_fiscal_number: String,
    pub z_fiscal_number: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<Id>,
    /// The figures of the report as stored in the document that already holds it (the same fiscal
    /// numbers mean the same report).
    #[serde(flatten)]
    pub figures: ZReportFigures,
}

/// Result of `retail.zReport.import`. With `dryRun: true` it is a preview of the file before the
/// import, with the same reports, problems and figures that the import gives.
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "RetailZReportImport")]
pub struct ImportResult {
    pub created: Vec<Imported>,
    pub skipped: Vec<Skipped>,
    /// The totals of the file, covering every report in it, created or skipped.
    pub totals: FileTotals,
}

module_sdk_ledger::receipt! {
    /// A report saved by the import: the document and why it stayed a draft (a notice per
    /// problem; the posting errors are computed inside the call).
    pub struct CreatedZReport {
        pub id: Id,
        pub problems: module_sdk_ledger::usecase::Notices,
    }
}

module_sdk_ledger::receipt! {
    /// A report not imported: its index in the array and the document that already has it.
    pub struct SkippedZReport {
        pub index: usize,
        pub doc: Id,
    }
}

module_sdk_ledger::receipt! {
    /// The receipt of `retail.zReport.import`; the answer ([`ZReportsImported::result`])
    /// reads the documents.
    pub struct ZReportsImported {
        pub created: Vec<CreatedZReport>,
        pub skipped: Vec<SkippedZReport>,
    }
}

impl ZReportsImported {
    /// The response of the import (`RetailZReportImport`): the documents as stored in the database,
    /// with the fiscal numbers from their headers. A skipped report has the numbers of the document
    /// that already holds it, which is how it was found.
    pub fn result(&self, ctx: &dyn InteractiveReads) -> Result<ImportResult> {
        let h = ZReportHeader::F;
        let numbers = |doc: &Document| -> Result<(String, String)> {
            // saturate: the ПРРО number is optional on the report (neither the file nor the card of
            // the store may give it); the response returns a blank one as ""
            let prro = doc.header.read(h.prro_fiscal_number)?.unwrap_or_default();
            // The import refuses a report without its fiscal number, and a duplicate is found by
            // it.
            let Some(z) = doc.header.read(h.z_fiscal_number)? else {
                return Err(Error::internal(format!(
                    "Z-звіт {} без фіскального номера",
                    doc.number
                )));
            };
            Ok((prro, z))
        };
        let mut out = ImportResult::default();
        // Every report in the file is created or skipped, in file order (a report that the import
        // cannot read rejects the whole call), so the created ones take the positions that the
        // skipped ones leave.
        let skipped: std::collections::BTreeSet<usize> =
            self.skipped.iter().map(|s| s.index).collect();
        let mut next = 0usize;
        // The document of a report of this file, by its position: a repeat of it in the file is
        // named so, not «уже імпортовано».
        let mut of_file: std::collections::BTreeMap<Id, usize> = Default::default();
        for c in &self.created {
            let doc = ctx.document(&c.id)?;
            let (prro, z) = numbers(&doc)?;
            let figures = ZReportFigures::of(&doc)?;
            out.totals.add(&figures);
            while skipped.contains(&next) {
                next += 1;
            }
            let index = next;
            next += 1;
            of_file.insert(c.id, index);
            out.created.push(Imported {
                index,
                id: doc.id,
                number: doc.number.clone(),
                date: doc.date,
                prro_fiscal_number: prro,
                z_fiscal_number: z,
                status: doc.status.code().to_string(),
                problems: c.problems.notices().clone(),
                figures,
            });
        }
        for s in &self.skipped {
            let doc = ctx.document(&s.doc)?;
            let (prro, z) = numbers(&doc)?;
            let figures = ZReportFigures::of(&doc)?;
            out.totals.add(&figures);
            out.skipped.push(Skipped {
                index: s.index,
                date: doc.date,
                prro_fiscal_number: prro,
                z_fiscal_number: z,
                reason: match of_file.get(&doc.id) {
                    Some(first) => format!("повторює Z-звіт № {} цього файлу", first + 1),
                    None => format!(
                        "уже імпортовано: {}",
                        ctx.document_title(&doc.id)?
                            .unwrap_or_else(|| doc.number.clone())
                    ),
                },
                doc_id: Some(doc.id),
                figures,
            });
        }
        Ok(out)
    }
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A number field: absent → zero; malformed → an error with the path.
fn number<T: std::str::FromStr<Err = module_sdk_ledger::kernel::KernelError> + Default>(
    v: &Value,
    key: &str,
    path: &str,
    errors: &mut Vec<FieldError>,
) -> T {
    let s = text(v, key);
    if s.is_empty() {
        return T::default();
    }
    match s.parse::<T>() {
        Ok(x) => x,
        Err(e) => {
            errors.push(FieldError::new(
                format!("{path}.{key}"),
                format!("Поле «{key}»: {e}"),
            ));
            T::default()
        }
    }
}

fn find_item(ctx: &ReadCtx<'_>, sku: &str, name: &str) -> Result<Option<Id>> {
    if !sku.is_empty()
        && let Some(it) = ctx.catalog_by_code(Item::CODE, sku)?
        && !it.is_group
    {
        return Ok(Some(it.id));
    }
    if name.is_empty() {
        return Ok(None);
    }
    let wanted = name.to_lowercase();
    let mut found = None;
    for it in ctx.catalog_items(Item::CODE, None)? {
        if !it.is_group && !it.deletion_mark && it.name.trim().to_lowercase() == wanted {
            if found.is_some() {
                // Ambiguous name: leave it to the accountant.
                return Ok(None);
            }
            found = Some(it.id);
        }
    }
    Ok(found)
}

/// A code of an enumeration as the service gave it: an unknown one is refused by the save of
/// the document with the text of the enumeration (the import does not guess).
fn put_code(row: &mut Row, field: &str, code: String) {
    row.insert(field.to_string(), Value::String(code));
}

fn rows(
    ctx: &ReadCtx<'_>,
    list: Option<&Value>,
    path: &str,
    returns: bool,
    errors: &mut Vec<FieldError>,
    unknown: &mut Vec<String>,
) -> Result<Vec<Row>> {
    let mut out = Vec::new();
    for (i, g) in list
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let p = format!("{path}[{i}]");
        let (sku, name) = (text(g, "sku"), text(g, "name"));
        let (f, rf) = (ZLineBase::F, ReturnLine::F);
        let mut row = Row::new();
        match find_item(ctx, &sku, &name)? {
            Some(id) => row.write(f.item, Ref::new(id)),
            None => unknown.push(if sku.is_empty() {
                name.clone()
            } else {
                format!("{name} (код {sku})")
            }),
        }
        row.write(f.name, name.clone());
        row.write(f.qty, number::<Qty>(g, "qty", &p, errors));
        row.write(
            f.amount,
            GrossAmount::from_amount(number::<Amount>(g, "amount", &p, errors)),
        );
        let rate = text(g, "rate");
        if !rate.is_empty() {
            put_code(&mut row, f.vat_rate.name(), rate);
        }
        // The receipt date of a row, for a shift that crosses midnight.
        let check = text(g, "checkDate");
        if !check.is_empty() {
            match date_in(&check) {
                Some(date) => row.write(f.check_date, date),
                None => errors.push(FieldError::new(
                    format!("{p}.checkDate"),
                    "Некоректна дата чеків (РРРР-ММ-ДД)",
                )),
            }
        }
        if returns {
            match date_in(&text(g, "saleDate")) {
                Some(date) => row.write(rf.sale_date, date),
                None => errors.push(FieldError::new(
                    format!("{p}.saleDate"),
                    "Дату продажу не заповнено або вона некоректна (РРРР-ММ-ДД)",
                )),
            }
            row.write(rf.sale_receipt, text(g, "saleReceipt"));
            let form = text(g, "paymentForm");
            put_code(
                &mut row,
                rf.payment_form.name(),
                if form.is_empty() {
                    Pay::Cash.code().into()
                } else {
                    form.to_uppercase()
                },
            );
        }
        out.push(row);
    }
    Ok(out)
}

/// A report of the file read into the rows of the document.
struct ZReport {
    /// The position in the file, from 0.
    index: usize,
    prro: String,
    z_number: String,
    date: Date,
    header: Row,
    taxes: Vec<Row>,
    goods: Vec<Row>,
    returns: Vec<Row>,
    /// The totals of a shift that crosses midnight, by the days of the receipts.
    days: Vec<Row>,
    /// The goods that the catalog does not have.
    unknown: Vec<String>,
}

/// Imports the reports of `text` (a JSON array) into a store.
pub fn import_z_reports(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    store_id: &Ref<RetailStore>,
    text_json: &str,
    post: bool,
) -> Result<ZReportsImported> {
    let store = Store::load(&ctx.read(), org, store_id, store_field_name())?;
    let file = parse_file(text_json)?;
    ensure_contract(ctx, org)?;

    let mut errors = Vec::new();
    let mut reports = Vec::new();
    for (index, report) in file.iter().enumerate() {
        reports.extend(read_report(
            &ctx.read(),
            &store,
            index,
            report,
            &mut errors,
        )?);
    }
    Error::check(errors)?;

    let mut result = ZReportsImported {
        created: Vec::new(),
        skipped: Vec::new(),
    };
    for report in reports {
        let doc = ctx.new_document_on(RETAIL_SALES_REPORT, org, None, Some(report.date))?;
        let entered = duplicates(&ctx.read(), &doc, &report.prro, &report.z_number)?;
        if let Some(existing) = entered.first() {
            result.skipped.push(SkippedZReport {
                index: report.index,
                doc: existing.id,
            });
            continue;
        }
        result.created.push(create(ctx, &store, doc, report, post)?);
    }
    Ok(result)
}

/// The reports of the file: an array, or one report.
fn parse_file(text_json: &str) -> Result<Vec<Value>> {
    let parsed: Value = serde_json::from_str(text_json)
        .map_err(|e| Error::field("json", format!("Дані Z-звітів не є коректним JSON: {e}")))?;
    match parsed {
        Value::Array(reports) => Ok(reports),
        Value::Object(_) => Ok(vec![parsed]),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
            Err(Error::field("json", "Очікується масив Z-звітів"))
        }
    }
}

/// The date at the start of a text (`РРРР-ММ-ДД` of a date or of a moment).
fn date_in(text: &str) -> Option<Date> {
    // saturate: a text that does not start with a date gives none; every caller reports it
    text.get(..10).and_then(|s| s.parse::<Date>().ok())
}

/// The objects of the array `key` of a report, with the path of each.
fn objects<'v>(
    report: &'v Value,
    key: &'v str,
    path: &'v str,
) -> impl Iterator<Item = (String, &'v Value)> {
    report
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(move |(i, value)| (format!("{path}.{key}[{i}]"), value))
}

/// Reads one report. `None` for a report without a date, which `errors` names.
///
/// The keys of the service (`payments`, `returns`, …) are its model, read in this file only.
fn read_report(
    ctx: &ReadCtx<'_>,
    store: &Store,
    index: usize,
    report: &Value,
    errors: &mut Vec<FieldError>,
) -> Result<Option<ZReport>> {
    let path = format!("json[{index}]");
    let prro = {
        let given = text(report, "prroFiscalNumber");
        if given.is_empty() {
            store.prro.clone()
        } else {
            given
        }
    };
    if let Some(problem) = store.prro_problem(ctx, &prro)? {
        errors.push(FieldError::new(format!("{path}.prroFiscalNumber"), problem));
    }
    let z_number = text(report, "zFiscalNumber");
    if z_number.is_empty() {
        errors.push(FieldError::new(
            format!("{path}.zFiscalNumber"),
            "Не заповнено фіскальний номер Z-звіту",
        ));
    }
    let date = date_in(&text(report, "closedAt")).or_else(|| date_in(&text(report, "date")));
    if date.is_none() {
        errors.push(FieldError::new(
            format!("{path}.closedAt"),
            "Не заповнено дату закриття зміни (closedAt, РРРР-ММ-ДДTгг:хх:сс)",
        ));
    }

    let mut header = Row::new();
    header.write(StoreField::F.store, store.id);
    header.write(ZReportHeader::F.prro_fiscal_number, prro.clone());
    header.write(ZReportHeader::F.z_fiscal_number, z_number.clone());
    read_shift(report, &path, &mut header, errors);
    let mut taxes = Vec::new();
    for (path, tax) in objects(report, "taxes", &path) {
        if text(tax, "type").to_uppercase() == EXCISE_GROUP {
            read_excise(tax, &path, &mut header, errors);
        } else {
            taxes.push(read_tax_group(tax, &path, errors));
        }
    }
    let days = objects(report, "days", &path)
        .map(|(path, day)| read_day(day, &path, errors))
        .collect();
    let mut unknown = Vec::new();
    let goods = rows(
        ctx,
        report.get("goods"),
        &format!("{path}.goods"),
        false,
        errors,
        &mut unknown,
    )?;
    let returns = rows(
        ctx,
        report.get("returnsGoods"),
        &format!("{path}.returnsGoods"),
        true,
        errors,
        &mut unknown,
    )?;

    Ok(date.map(|date| ZReport {
        index,
        prro,
        z_number,
        date,
        header,
        taxes,
        goods,
        returns,
        days,
        unknown,
    }))
}

/// The shift and the totals of a report in the header of its document.
fn read_shift(report: &Value, path: &str, header: &mut Row, errors: &mut Vec<FieldError>) {
    let h = ZReportHeader::F;
    let shift_number = report.get("shiftNumber").and_then(|v| {
        v.as_i64()
            // saturate: a shift number that is neither a number nor a numeric text is left blank, to fill in by hand
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    if let Some(number) = shift_number {
        header.write(h.shift_number, number);
    }
    header.write(h.shift_opened_at, text(report, "openedAt"));
    header.write(h.shift_closed_at, text(report, "closedAt"));

    let sums = payments(report, path, errors);
    header.write(h.sales_cash, sums.sales_cash);
    header.write(h.sales_card, sums.sales_card);
    header.write(h.sales_other, sums.sales_other);
    header.write(h.returns_cash, sums.returns_cash);
    header.write(h.returns_card, sums.returns_card);
    header.write(h.returns_other, sums.returns_other);
    if !sums.sales_rounding.is_zero() {
        header.write(h.sales_rounding, sums.sales_rounding);
    }
    if !sums.returns_rounding.is_zero() {
        header.write(h.returns_rounding, sums.returns_rounding);
    }

    header.write(
        h.service_in,
        number::<Amount>(report, "serviceIn", path, errors),
    );
    header.write(
        h.service_out,
        number::<Amount>(report, "serviceOut", path, errors),
    );
    if let Some(n) = report.get("offlineReceipts").and_then(Value::as_i64) {
        header.write(h.offline_receipts, n);
    }
}

/// The totals `payments` and `returns` of a report or of one of its days; the ones that the service
/// does not give are zero.
fn payments(source: &Value, path: &str, errors: &mut Vec<FieldError>) -> Payments {
    let mut sum = |parent: &str, form: &str| -> Amount {
        match source.get(parent) {
            Some(sums) => number(sums, form, &format!("{path}.{parent}"), errors),
            None => Amount::ZERO,
        }
    };
    Payments {
        sales_cash: sum("payments", "cash"),
        sales_card: sum("payments", "card"),
        sales_other: sum("payments", "other"),
        returns_cash: sum("returns", "cash"),
        returns_card: sum("returns", "card"),
        returns_other: sum("returns", "other"),
        sales_rounding: sum("payments", "rounding"),
        returns_rounding: sum("returns", "rounding"),
    }
}

/// The retail excise of the report: its sums go to the header, it is no rate of VAT.
fn read_excise(tax: &Value, path: &str, header: &mut Row, errors: &mut Vec<FieldError>) {
    let f = ZReportHeader::F;
    for (key, field) in [
        ("salesTax", f.sales_excise),
        ("returnsTax", f.returns_excise),
    ] {
        let sum: Amount = number(tax, key, path, errors);
        if !sum.is_zero() {
            header.write(field, sum);
        }
    }
}

fn read_tax_group(tax: &Value, path: &str, errors: &mut Vec<FieldError>) -> Row {
    let f = TaxLine::F;
    let mut row = Row::new();
    put_code(&mut row, f.rate.name(), text(tax, "rate"));
    let mut amount = |key: &str| number::<Amount>(tax, key, path, errors);
    row.write(
        f.sales_gross,
        GrossAmount::from_amount(amount("salesGross")),
    );
    row.write(f.sales_vat, amount("salesVat"));
    row.write(
        f.returns_gross,
        GrossAmount::from_amount(amount("returnsGross")),
    );
    row.write(f.returns_vat, amount("returnsVat"));
    row
}

/// The totals of one day of a shift that crosses midnight.
fn read_day(day: &Value, path: &str, errors: &mut Vec<FieldError>) -> Row {
    let f = DayLine::F;
    let mut row = Row::new();
    match date_in(&text(day, "date")) {
        Some(date) => row.write(f.date, date),
        None => errors.push(FieldError::new(
            format!("{path}.date"),
            "День чеків не заповнено або він некоректний (РРРР-ММ-ДД)",
        )),
    }
    let sums = payments(day, path, errors);
    row.write(f.sales_cash, sums.sales_cash);
    row.write(f.sales_card, sums.sales_card);
    row.write(f.sales_other, sums.sales_other);
    row.write(f.returns_cash, sums.returns_cash);
    row.write(f.returns_card, sums.returns_card);
    row.write(f.returns_other, sums.returns_other);
    if !sums.sales_rounding.is_zero() {
        row.write(f.sales_rounding, sums.sales_rounding);
    }
    if !sums.returns_rounding.is_zero() {
        row.write(f.returns_rounding, sums.returns_rounding);
    }
    row
}

/// Saves a report as a document: posted, or a draft with the problems that the accountant solves.
fn create(
    ctx: &mut WriteCtx<'_>,
    store: &Store,
    mut doc: Document,
    report: ZReport,
    post: bool,
) -> Result<CreatedZReport> {
    let t = ZReportTables::F;
    doc.header.extend(report.header);
    doc.tables.insert(t.taxes.name().into(), report.taxes);
    doc.tables.insert(t.sales.name().into(), report.goods);
    doc.tables.insert(t.returns.name().into(), report.returns);
    if !report.days.is_empty() {
        doc.tables.insert(t.check_days.name().into(), report.days);
    }
    let mut problems = Vec::new();
    if !report.unknown.is_empty() && store.item_accounting {
        let unknown = report.unknown.join(", ");
        problems.push(Notice::new(
            RetailNotice::ZReportGoodsUnrecognized,
            format!("Не розпізнано товари: {unknown}"),
        ));
        doc.comment = format!("На розгляд: не розпізнано товари — {unknown}");
    }
    // The number of the cash order of the proceeds (the continuous numbering of the cash book).
    if numbering_available(&ctx.read()) {
        reserve_cash_order(ctx, &mut doc)?;
    }

    let saved = if post && problems.is_empty() {
        match ctx.savepoint(|c| c.save_document(doc.clone(), true)) {
            Ok(saved) => saved,
            Err(e) if matches!(e.code(), 1001 | 1003 | 1006) => {
                problems.push(Notice::new(RetailNotice::ZReportNotPosted, e.to_string()));
                doc.comment = format!("На розгляд: {e}");
                ctx.save_document(doc, false)?
            }
            Err(e) => return Err(e),
        }
    } else {
        ctx.save_document(doc, false)?
    };
    let field = format!("json[{}]", report.index);
    Ok(CreatedZReport {
        id: saved.id,
        problems: problems.into_iter().map(|n| n.at(field.clone())).collect(),
    })
}
