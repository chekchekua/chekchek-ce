//! What «Касова книга» (`cash.book`) and «Виписка банку» (`cash.bank_statement`) share: the book of
//! one money holder's movements.
//!
//! Both are built from the `cash` register: an opening balance, days with movements and a closing
//! balance. Each day is a group row with the day's opening balance, receipts, expenses and closing
//! balance, and its children are the documents, with drill-down to each. Amounts are in the
//! holder's currency, with hryvnia equivalents added for currency holders.
//!
//! Every movement of the `cash` register is shown, whatever module recorded it (the Z-report of
//! mod-retail receives the day's cash proceeds on the shop's cash desk), because under Положення
//! НБУ № 148 (п. 39 розд. IV) every receipt and expense of the cash desk is recorded in the cash
//! book. The «Номер документа» of such a document is the cash order number it reserved
//! ([`engine::cash::orders`]), otherwise its own number.

use module_sdk_ledger::cash::HolderRef;
use module_sdk_ledger::kernel;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::Account;
use std::collections::BTreeMap;

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{BankAccount, CashDesk, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{AccountCard, AccountCardParams, PeriodParams};
use module_sdk_ledger::report::{ColumnKey, ColumnKind, period_subtitle};
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, SubcontoValue, TypedRow};

use module_sdk_ledger::cash::{CashRecord, Holder, HolderKind, book_number};

use crate::documents::currency_purchase::model::CurrencyPurchaseHeader;
use crate::documents::money_common::shared::MoneyShared;

/// The movements of a document in the book: in the currency of the holder (hryvnias for a
/// hryvnia holder) and in hryvnias.
struct Line {
    doc: Id,
    moment: Moment,
    cur_in: CurAmount,
    cur_out: CurAmount,
    uah_in: Amount,
    uah_out: Amount,
}

/// The columns of a book (and the totals with the same keys): the cells that the print form
/// «Вкладний аркуш касової книги» reads back.
pub(super) static DATE: ColumnKey<Date> = ColumnKey::flow("date");
pub(super) static NUMBER: ColumnKey<String> = ColumnKey::flow("number");
pub(super) static DOCUMENT: ColumnKey<String> = ColumnKey::flow("document");
pub(super) static PARTNER: ColumnKey<String> = ColumnKey::flow("partner");
static PURPOSE: ColumnKey<String> = ColumnKey::flow("purpose");
pub(super) static CORR_ACCOUNT: ColumnKey<String> = ColumnKey::flow("corrAccount");
/// The labels of the columns the print form reads back (the errors of a cell name them).
pub(super) const NUMBER_LABEL: &str = "Номер документа";
pub(super) const CASH_PARTNER_LABEL: &str = "Від кого отримано / кому видано";
pub(super) const CORR_ACCOUNT_LABEL: &str = "Кор. рахунок";
pub(super) static RECEIPT: ColumnKey<Amount> = ColumnKey::flow("receipt");
pub(super) static EXPENSE: ColumnKey<Amount> = ColumnKey::flow("expense");
/// The balance after each document and at the end of each day: a state, shown at zero too.
pub(super) static BALANCE: ColumnKey<Amount> = ColumnKey::state("balance");
static RECEIPT_UAH: ColumnKey<Amount> = ColumnKey::flow("receiptUah");
static EXPENSE_UAH: ColumnKey<Amount> = ColumnKey::flow("expenseUah");
/// The totals without a column.
static OPENING: ColumnKey<Amount> = ColumnKey::state("opening");
static CLOSING: ColumnKey<Amount> = ColumnKey::state("closing");
static RECEIPT_DOCS: ColumnKey<i64> = ColumnKey::flow("receiptDocs");
static EXPENSE_DOCS: ColumnKey<i64> = ColumnKey::flow("expenseDocs");

/// The parameters of «Касова книга»: the organization, the cash desk and the period.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct CashBookParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "Каса", auto_fill)]
    pub cash_desk: Ref<CashDesk>,
    #[field(label = "Початок періоду")]
    pub from: Date,
    #[field(label = "Кінець періоду")]
    pub to: Date,
}

/// The parameters of «Виписка банку»: the organization, the bank account and the period.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct BankStatementParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "Банківський рахунок", auto_fill)]
    pub bank_account: Ref<BankAccount>,
    #[field(label = "Початок періоду")]
    pub from: Date,
    #[field(label = "Кінець періоду")]
    pub to: Date,
}

/// What a book reads of its parameters: the period (checked: it does not start after it ends)
/// and the holder.
pub(super) struct BookOf {
    pub period: PeriodParams,
    pub from: Date,
    pub to: Date,
    pub holder: Id,
}

impl BookOf {
    fn new(org: Ref<Organization>, holder: Id, from: Date, to: Date) -> Result<Self> {
        let period = PeriodParams { org, from, to };
        let (from, to) = period.range()?;
        Ok(BookOf {
            period,
            from,
            to,
            holder,
        })
    }

    /// The parameters of «Касова книга».
    pub fn cash(params: &Value) -> Result<Self> {
        let p = CashBookParams::from_params(params)?;
        Self::new(p.org, p.cash_desk.id(), p.from, p.to)
    }

    /// The parameters of «Виписка банку».
    pub fn bank(params: &Value) -> Result<Self> {
        let p = BankStatementParams::from_params(params)?;
        Self::new(p.org, p.bank_account.id(), p.from, p.to)
    }

    pub fn org(&self) -> Id {
        self.period.org()
    }
}

/// Movements of a holder in a period, merged per document.
fn lines(ctx: &ReadCtx<'_>, org: &Id, h: &Holder, from: Date, to: Date) -> Result<Vec<Line>> {
    let q = MovementQuery::new(module_sdk_ledger::cash::REGISTER, *org)
        .filter(h.cash_filter())
        .after(MomentBound::start_of_day(from))
        .through(MomentBound::end_of_day(to));
    let currency = kernel::Currency::parse(&h.currency).map_err(|e| {
        Error::internal(format!("валюта «{}» картки «{}»: {e}", h.currency, h.name))
    })?;
    let mut by_doc: BTreeMap<(Moment, Id), Line> = BTreeMap::new();
    for m in ctx.movements(&q)? {
        let line = by_doc.entry((m.moment, m.recorder_id)).or_insert(Line {
            doc: m.recorder_id,
            moment: m.moment,
            cur_in: CurAmount::zero(currency),
            cur_out: CurAmount::zero(currency),
            uah_in: Amount::ZERO,
            uah_out: Amount::ZERO,
        });
        let (cur, uah) = (
            CurAmount::new(m.row.amount(CashRecord::F.cur_amount.name())?, currency),
            m.row.amount(CashRecord::F.amount.name())?,
        );
        let add = |a: CurAmount| {
            a.checked_add(cur)
                .map_err(|e| Error::internal(e.to_string()))
        };
        if m.sign > 0 {
            line.cur_in = add(line.cur_in)?;
            line.uah_in += uah;
        } else {
            line.cur_out = add(line.cur_out)?;
            line.uah_out += uah;
        }
    }
    Ok(by_doc.into_values().collect())
}

/// Accounts corresponding to the holder's account in a document's entries.
fn corr_accounts(ctx: &ReadCtx<'_>, doc: &Id, h: &Holder) -> Result<String> {
    let mut out: Vec<String> = Vec::new();
    let holder_id = h.id.to_string();
    for e in ctx.recorder_entries(doc)? {
        let e = e.entry;
        let corr: String = if e.dr == h.gl && e.dr_sub[0].as_deref() == Some(holder_id.as_str()) {
            e.cr.into()
        } else if e.cr == h.gl && e.cr_sub[0].as_deref() == Some(holder_id.as_str()) {
            e.dr.into()
        } else {
            continue;
        };
        if !out.contains(&corr) {
            out.push(corr);
        }
    }
    Ok(out.join(", "))
}

/// Who the money came from or went to, as the document records it: the person of a cash order,
/// otherwise the party of the module's money documents. The fields with the same keys in another
/// module's document that moves `cash` (the deal party) count too.
fn partner(ctx: &ReadCtx<'_>, doc: &Document) -> Result<String> {
    let f = MoneyShared::F;
    for field in [f.received_from, f.issued_to] {
        if let Some(s) = doc.header.opt_text_at(field)? {
            return Ok(s);
        }
    }
    for (key, label) in [
        (f.counterparty.name(), f.counterparty.label()),
        (f.employee.name(), f.employee.label()),
        (f.target_bank_account.name(), f.target_bank_account.label()),
        (f.tax.name(), f.tax.label()),
        (
            CurrencyPurchaseHeader::F.currency_account.name(),
            CurrencyPurchaseHeader::F.currency_account.label(),
        ),
    ] {
        if let Some(id) = doc.header.opt_text_of(key, label)? {
            return ctx.repr(&id);
        }
    }
    Ok(String::new())
}

/// A book: its title and the kind of its holder.
pub(super) struct Book {
    pub title: &'static str,
    pub kind: HolderKind,
}

/// Builds a holder's book for a period.
pub(super) fn run_book(ctx: &ReadCtx<'_>, p: &BookOf, book: &Book) -> Result<ReportResult> {
    let org = p.org();
    let holder = Holder::load(ctx, book.kind, &org, HolderRef::new(p.holder))?;
    let mut result = ReportResult::new(book.title, subtitle(p, &holder), columns(&holder));
    let opening = ctx
        .balance_total(
            module_sdk_ledger::cash::REGISTER,
            &org,
            MomentBound::start_of_day(p.from),
            &holder.cash_filter(),
        )?
        .amount(CashRecord::F.cur_amount.name())?;
    let account = account_drill(ctx, p, &holder)?;
    result
        .rows
        .push(balance_row("Залишок на початок періоду", opening, &account));

    let mut days: BTreeMap<Date, Vec<Line>> = BTreeMap::new();
    for line in lines(ctx, &org, &holder, p.from, p.to)? {
        days.entry(line.moment.date).or_default().push(line);
    }
    let mut balance = opening;
    let mut period = Turnover::default();
    for (day, lines) in days {
        let row = day_row(ctx, &holder, day, &lines, &mut balance)?;
        result.rows.push(row);
        for line in &lines {
            period.add(line);
        }
    }

    result.rows.push(
        ReportRow::new(0)
            .style(RowStyle::Total)
            .put(&DOCUMENT, &"Обороти за період".to_string())
            .put(&RECEIPT, &period.receipt)
            .put(&EXPENSE, &period.expense),
    );
    result
        .rows
        .push(balance_row("Залишок на кінець періоду", balance, &account));
    result.totals.put(OPENING.key(), opening);
    result.totals.put(RECEIPT.key(), period.receipt);
    result.totals.put(EXPENSE.key(), period.expense);
    result.totals.put(CLOSING.key(), balance);
    result.totals.put(RECEIPT_DOCS.key(), period.receipt_docs);
    result.totals.put(EXPENSE_DOCS.key(), period.expense_docs);
    if holder.is_foreign() {
        result.totals.put(RECEIPT_UAH.key(), period.receipt_uah);
        result.totals.put(EXPENSE_UAH.key(), period.expense_uah);
    }
    Ok(result)
}

/// The columns of the book of `holder`: the purpose of a payment for a bank account, the hryvnias
/// for a currency holder.
fn columns(holder: &Holder) -> Vec<Column> {
    let partner = match holder.kind {
        HolderKind::Cash => CASH_PARTNER_LABEL,
        HolderKind::Bank => "Контрагент",
    };
    let mut columns = vec![
        DATE.column("Дата"),
        NUMBER.column(NUMBER_LABEL),
        DOCUMENT.column("Документ"),
        PARTNER.column(partner),
    ];
    if holder.kind == HolderKind::Bank {
        columns.push(Column::of_kind(
            PURPOSE.key(),
            "Призначення платежу",
            ColumnKind::Text,
        ));
    }
    columns.extend([
        CORR_ACCOUNT.column(CORR_ACCOUNT_LABEL),
        RECEIPT.column("Надходження"),
        EXPENSE.column("Видаток"),
        BALANCE.column("Залишок"),
    ]);
    if holder.is_foreign() {
        columns.extend([
            RECEIPT_UAH.column("Надходження, грн"),
            EXPENSE_UAH.column("Видаток, грн"),
        ]);
    }
    columns
}

/// The holder, the period and the currency of a currency holder.
fn subtitle(p: &BookOf, holder: &Holder) -> String {
    let currency = if holder.is_foreign() {
        format!(", валюта {}", holder.currency)
    } else {
        String::new()
    };
    format!(
        "{} — {}{currency}",
        holder.name,
        period_subtitle(p.from, p.to)
    )
}

/// The drill-down to «Картка рахунку» of the holder's account, with the holder as its first
/// subconto.
fn account_drill(ctx: &ReadCtx<'_>, p: &BookOf, holder: &Holder) -> Result<Drill> {
    let mut row = Row::new();
    p.period.write(&mut row);
    row.write(
        AccountCardParams::F.account,
        Account::parse(&holder.gl, &ctx.chart()?)?,
    );
    row.write(AccountCardParams::F.sub1, SubcontoValue::Ref(holder.id));
    Ok(Drill::report(AccountCard::CODE, Value::Object(row)))
}

/// A row of the balance at the start or at the end of the period.
fn balance_row(label: &str, balance: Amount, account: &Drill) -> ReportRow {
    ReportRow::new(0)
        .style(RowStyle::Total)
        .put(&DOCUMENT, &label.to_string())
        .put(&BALANCE, &balance)
        .drill(&BALANCE, account.clone())
}

/// The receipts and the expenses of a day or of the period.
#[derive(Default)]
struct Turnover {
    receipt: Amount,
    expense: Amount,
    receipt_uah: Amount,
    expense_uah: Amount,
    receipt_docs: i64,
    expense_docs: i64,
}

impl Turnover {
    fn add(&mut self, line: &Line) {
        self.receipt += line.cur_in.amount();
        self.expense += line.cur_out.amount();
        self.receipt_uah += line.uah_in;
        self.expense_uah += line.uah_out;
        if line.cur_in.is_positive() {
            self.receipt_docs += 1;
        }
        if line.cur_out.is_positive() {
            self.expense_docs += 1;
        }
    }
}

/// The group row of a day with its documents; `balance` moves to the end of the day.
fn day_row(
    ctx: &ReadCtx<'_>,
    holder: &Holder,
    day: Date,
    lines: &[Line],
    balance: &mut Amount,
) -> Result<ReportRow> {
    let opening = *balance;
    let mut group = ReportRow::new(0).style(RowStyle::Group).put(&DATE, &day);
    let mut turnover = Turnover::default();
    for line in lines {
        turnover.add(line);
        *balance += line.cur_in.amount() - line.cur_out.amount();
        group = group.child(document_row(ctx, holder, line, *balance)?);
    }
    let label = format!(
        "{}: залишок на початок дня {}",
        kernel::format_date_ua(day),
        format::amount(opening)
    );
    Ok(group
        .put(&DOCUMENT, &label)
        .put(&RECEIPT, &turnover.receipt)
        .put(&EXPENSE, &turnover.expense)
        .put(&BALANCE, balance))
}

/// The row of a document with the balance after it.
fn document_row(
    ctx: &ReadCtx<'_>,
    holder: &Holder,
    line: &Line,
    balance: Amount,
) -> Result<ReportRow> {
    let doc = ctx.document(&line.doc)?;
    let label = match ctx.app().document_meta(&doc.doc_type) {
        Some(meta) => meta.label.clone(),
        None => doc.doc_type.clone(),
    };
    let mut row = ReportRow::new(1)
        .put(&DATE, &doc.date)
        .put(&NUMBER, &book_number(&doc)?)
        .put(&DOCUMENT, &label)
        .put(&PARTNER, &partner(ctx, &doc)?)
        .put(&CORR_ACCOUNT, &corr_accounts(ctx, &doc.id, holder)?)
        .put(&RECEIPT, &line.cur_in.amount())
        .put(&EXPENSE, &line.cur_out.amount())
        .put(&BALANCE, &balance)
        .drill_row(
            &DOCUMENT,
            &[NUMBER.key(), PARTNER.key(), RECEIPT.key(), EXPENSE.key()],
            &Drill::document(doc.id),
        );
    if holder.kind == HolderKind::Bank {
        // The purpose of a money document of any module that moves `cash` (under the key of this
        // module's money documents).
        let purpose = doc.header.read(MoneyShared::F.purpose)?;
        // saturate: a document without a purpose has a blank cell
        row = row.put(&PURPOSE, &purpose.unwrap_or_default());
    }
    if holder.is_foreign() {
        row = row
            .put(&RECEIPT_UAH, &line.uah_in)
            .put(&EXPENSE_UAH, &line.uah_out);
    }
    Ok(row)
}
