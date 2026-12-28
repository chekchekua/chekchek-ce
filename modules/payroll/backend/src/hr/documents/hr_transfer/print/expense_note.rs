//! `hr.expense_account_note` — «Бухгалтерська довідка про рахунок витрат зарплати»: the only form
//! of its own of a `hr.transfer` of the kind [`TransferKind::ExpenseAccount`]; the other kinds
//! print the order ([`super::transfer_order`]). The account of the wages is not a term of work
//! (ст. 32 КЗпП), so the note has the mandatory details of a document (ч. 2 ст. 9 Закону № 996-XIV:
//! the name, the date, the enterprise, the content, the volume and the unit of measure, the
//! positions and the signatures) and neither the order of the head nor the acknowledgement of the
//! employee.

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Signature, Table},
    format,
};
use module_sdk_ledger::typed::{AnyDocRef, Kind as _, TypedRow};
use serde::Serialize;

use crate::hr::documents::hr_transfer::{HrTransferHeader, TransferKind};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::print::common::{data_value, executor, item_name};
use crate::hr::queries::employment::{Terms, Timeline, doc_types};
use crate::print::common::{date_quoted, expect_document, org_block, person, source, terms_on};

const TEMPLATE: &str = include_str!("../../../../../templates/expense_account_note.typ");

const TITLE: &str = "Бухгалтерська довідка про рахунок витрат зарплати";

/// Form `hr.expense_account_note`.
pub struct ExpenseAccountNote;

impl PrintForm for ExpenseAccountNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new("hr.expense_account_note", TITLE).document(doc_types::TRANSFER)
    }

    fn applies(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        replaces_order(doc)
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let f = HrTransferHeader::F;
        let emp = Employee::load(ctx, &doc.header.read_req(f.employee)?.id())?;
        let effective = doc.header.read_req(f.effective_date)?;

        // The terms before: the orders without this document.
        let tl = Timeline::load_excluding(ctx, &doc.org, &emp, Some(AnyDocRef(doc.id)))?;
        let before = terms_on(&tl, &emp, dates::prev_day(effective));
        build(ctx, doc, &emp, &before)
    }
}

/// Whether the document prints the note and not the order: it changes only the account of the wages.
pub(super) fn replaces_order(doc: &Document) -> Result<bool> {
    let kind = doc.header.read(HrTransferHeader::F.kind)?;
    Ok(TransferKind::or_default(kind) == TransferKind::ExpenseAccount)
}

/// The data for the template of the note.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ExpenseNoteData {
    frame: Value,
    org: Value,
    number: String,
    date: String,
    subtitle: &'static str,
    employee: Value,
    from: String,
    address: Value,
    basis: String,
    signatures: Vec<Value>,
}

/// The note of `doc` about the employee `emp`, whose terms before it are `before`.
fn build(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    emp: &Employee,
    before: &Terms,
) -> Result<PrintSource> {
    let org = ctx.organization(&doc.org, doc.date)?;
    let effective = doc.header.read_req(HrTransferHeader::F.effective_date)?;
    let data = data_value(&ExpenseNoteData {
        frame: data::document_frame(ctx, doc, TITLE),
        org: org_block(&org),
        number: doc.number.clone(),
        date: format::date(doc.date),
        subtitle: "Довільна форма (ст. 9 Закону № 996-XIV)",
        employee: person(ctx, emp, before)?,
        from: date_quoted(effective),
        address: address_table(ctx, doc, emp, before)?,
        basis: doc.header.read_or_default(HrTransferHeader::F.basis)?,
        signatures: vec![executor(ctx, "Довідку склав"), checked_by(&org)],
    });
    Ok(source(TEMPLATE, data, data::document_file_name(TITLE, doc)))
}

/// The signature of the chief accountant; an entrepreneur without one answers for the books alone
/// (ч. 2 ст. 9 Закону № 996-XIV: the persons responsible for the operation).
fn checked_by(org: &Party) -> Value {
    const ROLE: &str = "Перевірив";
    let accountant = Signature::accountant(ROLE, org);
    accountant
        .unwrap_or_else(|| Signature::head(ROLE, org))
        .to_json()
}

/// The address of the wages «було / стало». The item and the types of R that the document leaves
/// blank are the card's, as in the posting.
fn address_table(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    emp: &Employee,
    before: &Terms,
) -> Result<Value> {
    let address = doc.header.read(HrTransferHeader::F.expense)?;
    let given = address
        .as_ref()
        .map_or_else(Analytics::new, |a| a.analytics.clone());
    let of_card = Terms::of_card(emp);
    let card = Analytics::of([(ExpenseItem::CODE, of_card.expense_item)])?.over(&of_card.dims);
    let was = Analytics::of([(ExpenseItem::CODE, before.expense_item)])?.over(&before.dims);

    let mut t = Table::new(vec![
        Col::text("Куди відносять зарплату", 1),
        Col::text("Було", 2),
        Col::text("Стало", 2),
    ]);
    t.row(vec![
        "Рахунок витрат".to_string(),
        account_text(ctx, before.expense_account.as_deref())?,
        account_text(ctx, address.as_ref().map(|a| a.account.code()))?,
    ]);
    t.row(vec![
        "Стаття й аналітика витрат".to_string(),
        analytics_text(ctx, &was)?,
        analytics_text(ctx, &given.over(&card))?,
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}

/// «92 «Адміністративні витрати»»; empty for no account.
fn account_text(ctx: &PrintCtx<'_>, code: Option<&str>) -> Result<String> {
    let Some(code) = code.map(str::trim).filter(|c| !c.is_empty()) else {
        return Ok(String::new());
    };
    let chart = ctx.chart()?;
    Ok(format!("{code} «{}»", chart.require(code)?.name))
}

/// The names of the values, joined with commas.
fn analytics_text(ctx: &PrintCtx<'_>, analytics: &Analytics) -> Result<String> {
    let names = analytics
        .iter()
        .map(|(_, id)| item_name(ctx, Some(*id)))
        .collect::<Result<Vec<_>>>()?;
    Ok(names.join(", "))
}
