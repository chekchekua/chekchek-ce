//! «Інвентаризація коштів у банку» (`closing.bank_count`): the act in which the commission compares
//! the balances of the bank accounts on the books with the statements of the banks (Положення про
//! інвентаризацію № 879, розд. II п. 15, розд. III п. 6.3).
//!
//! The act posts no entries: a difference is an operation of the statement that is missing in the
//! books or entered in them by mistake, and the document of that operation corrects it.

pub mod print {
    pub mod bank_count_act;
}

use std::collections::BTreeMap;

use module_sdk_ledger::cash::{BankAccountData, CashRecord, Holder, HolderKind, HolderRef};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::BankAccount;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{CountKey, CountObject, CountRecord, CountSubject};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Currencies, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, Ref, TypedRow,
};

use super::common::{form_rows, form_rows_in};
use super::count_common::{CountOrder, Difference, in_hryvnias, posted_within};
use crate::domain::format::cur;
use crate::rules::notices::ClosingDocNotice;

module_sdk_ledger::document_kind!(
    /// «Інвентаризація коштів у банку».
    pub BankCount = "closing.bank_count"
);
module_sdk_ledger::typed_document!(
    BankCount => header = BankCountHeader, tables = BankCountTables, totals = BankCountTotals
);

/// Code of the document type.
pub const BANK_COUNT: &str = BankCount::CODE;
/// The command «Заповнити рахунками» of the form.
pub const FILL_BANK_COUNT: &str = "closing.bankCount.fill";

/// The header: the order of the count.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BankCountHeader {
    #[field(flatten)]
    pub order: CountOrder,
}

/// A row: a bank account, its balance on the books and by the statement of the bank.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BankCountRow {
    #[field(key, label = "Банківський рахунок")]
    pub bank_account: Ref<BankAccount>,
    #[field(
        label = "Залишок за обліком",
        read_only,
        skip_on_tab,
        currency_of = Self::F.bank_account,
        hint = "Залишок рахунку на кінець дати інвентаризації, у валюті рахунку"
    )]
    pub book_balance: Option<CurAmount>,
    #[field(
        label = "Залишок за випискою банку",
        currency_of = Self::F.bank_account,
        hint = "Вихідний залишок виписки на дату інвентаризації, у валюті рахунку"
    )]
    pub statement_balance: CurAmount,
    #[field(
        label = "Розбіжність",
        read_only,
        skip_on_tab,
        currency_of = Self::F.bank_account,
        hint = "Залишок за випискою мінус залишок за обліком"
    )]
    pub deviation: Option<CurAmount>,
    #[field(label = "Дата виписки")]
    pub statement_date: Option<Date>,
    #[field(label = "Примітка", hint = "Чим пояснюється розбіжність")]
    pub note: Option<String>,
}

/// The table parts of the act: the accounts and the commission.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct BankCountTables {
    #[table(label = "Банківські рахунки")]
    pub bank_accounts: Vec<BankCountRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals in hryvnias at the NBU rate of the date of the count; blank when a rate is missing.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct BankCountTotals {
    #[field(label = "За випискою більше, грн")]
    pub above_books: Option<Amount>,
    #[field(label = "За випискою менше, грн")]
    pub below_books: Option<Amount>,
}

/// The balance of a bank account of `org` on the books at the end of `on`.
pub(crate) fn book_balance(
    ctx: &dyn BoundedReads,
    org: &Id,
    account: &Holder,
    on: Date,
) -> Result<CurAmount> {
    let key = RegKey::of(HolderKind::Bank.code()).eq(CashRecord::F.account.name(), account.id);
    let at = MomentBound::end_of_day(on);
    let row = ctx.key_balance_total(CashRecord::CODE, org, at, &key)?;
    let amount = row.amount(CashRecord::F.cur_amount.name())?;
    Ok(CurAmount::new(amount, account.iso_currency()?))
}

impl DocumentType for BankCount {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            BANK_COUNT,
            "Інвентаризація коштів у банку",
            "Інвентаризації коштів у банку",
        )
        .number_prefix("ІБ-")
        .command(DocumentCommand::new(FILL_BANK_COUNT, "Заповнити рахунками").hint(
            "Додає всі банківські рахунки організації, відкриті на дату інвентаризації, і ті, що мають залишок",
        ))
        .totals_of::<BankCountTotals>()
        .header_of::<BankCountHeader>()
        .tables_of::<BankCountTables>()
    }

    /// The balances on the books and the differences of the rows, and the totals in hryvnias.
    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let table = BankCountTables::F.bank_accounts;
        let f = BankCountRow::F;
        let rows = form_rows_in(doc, table, &Currencies::of(ctx));
        let mut shown = Vec::with_capacity(rows.len());
        let mut totals = Some((Amount::ZERO, Amount::ZERO));
        for row in &rows {
            let Some(account) = row.bank_account else {
                shown.push((None, None));
                continue;
            };
            let account = Holder::load(
                ctx,
                HolderKind::Bank,
                &doc.org,
                HolderRef::new(account.id()),
            )?;
            let book = book_balance(ctx, &doc.org, &account, doc.date)?;
            let Some(statement) = row.statement_balance else {
                shown.push((Some(book), None));
                continue;
            };
            let deviation = CurAmount::new(statement.amount() - book.amount(), book.currency());
            shown.push((Some(book), Some(deviation)));
            totals = match (totals, in_hryvnias(ctx, deviation, doc.date)?) {
                (Some((surplus, shortage)), Some(uah)) => {
                    let found = Difference::of(uah, Amount::ZERO);
                    Some((surplus + found.surplus, shortage + found.shortage))
                }
                _ => None,
            };
        }

        for (row, (book, deviation)) in doc.rows_mut(table.name()).iter_mut().zip(shown) {
            row.write_cur_opt(f.book_balance, book);
            row.write_cur_opt(f.deviation, deviation);
        }
        let t = BankCountTotals::F;
        doc.totals.write_opt(t.above_books, totals.map(|t| t.0));
        doc.totals.write_opt(t.below_books, totals.map(|t| t.1));
        Ok(())
    }

    /// The rows whose balance differs from the statement ([`Phase::Edit`]).
    fn check(
        &self,
        ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let table = BankCountTables::F.bank_accounts;
        let rows = form_rows_in(doc, table, &Currencies::of(ctx));
        for (i, row) in rows.iter().enumerate() {
            let Some(deviation) = row.deviation.filter(|d| !d.amount().is_zero()) else {
                continue;
            };
            out.notice(Notice::on(
                ClosingDocNotice::BankCountDifference,
                table.row_error(
                    i,
                    BankCountRow::F.statement_balance,
                    format!(
                        "залишок за випискою відрізняється від облікового на {}: звірте операції виписки з документами банку й внесіть пропущені або виправте помилкові (Положення № 879, розд. III п. 6.3)",
                        cur(deviation)
                    ),
                ),
            ));
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The documents of the missing operations correct the books.
        Ok(MovementSet::new())
    }
}

impl DocInvariants for BankCount {
    type Reading = DocDraft<BankCount>;

    fn check_reads(
        doc: &Self::Reading,
        _ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            BankCountTables::F.commission,
            &doc.tables.commission,
            // Nobody answers for the money in a bank materially.
            None,
            errors,
        );
        let table = BankCountTables::F.bank_accounts;
        if doc.tables.bank_accounts.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте хоча б один банківський рахунок",
            ));
        }
        let mut seen: BTreeMap<Id, usize> = BTreeMap::new();
        for (i, row) in doc.tables.bank_accounts.iter().enumerate() {
            let Some(account) = row.bank_account else {
                continue;
            };
            if let Some(first) = seen.get(&account.id()) {
                errors.push(table.row_error(
                    i,
                    BankCountRow::F.bank_account,
                    format!("цей рахунок уже вказано в рядку {}", first + 1),
                ));
                continue;
            }
            seen.insert(account.id(), i);
        }
        Ok(())
    }
}

/// «Заповнити рахунками»: adds the accounts of the organization that were open on the date of the
/// count or have a balance, after the rows entered already, by code.
pub(crate) fn fill_accounts(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let table = BankCountTables::F.bank_accounts;
    let present: Vec<Id> = form_rows(doc, table)
        .iter()
        .filter_map(|r| r.bank_account.map(|a| a.id()))
        .collect();
    let mut cards = ctx.catalog_items(HolderKind::Bank.catalog(), Some(&doc.org))?;
    cards.sort_by(|a, b| a.code.cmp(&b.code));
    let f = BankAccountData::F;
    let mut missing = Vec::new();
    for card in cards {
        if card.is_group || present.contains(&card.id) {
            continue;
        }
        let opened = card.data.read(f.opened_on)?;
        let closed = card.data.read(f.closed_on)?;
        let open = opened.is_none_or(|d| d <= doc.date) && closed.is_none_or(|d| d >= doc.date);
        let holder = Holder::from_item(ctx, HolderKind::Bank, &card)?;
        if (open && !card.deletion_mark)
            || !book_balance(ctx, &doc.org, &holder, doc.date)?
                .amount()
                .is_zero()
        {
            missing.push(card.id);
        }
    }

    let rows = doc.tables.entry(table.name().to_string()).or_default();
    for account in missing {
        let mut row = Row::new();
        row.write(BankCountRow::F.bank_account, Ref::new(account));
        rows.push(row);
    }
    Ok(())
}

/// The bank account as an object of the counts.
pub(crate) fn object(account: Id) -> CountObject {
    CountObject {
        subject: CountSubject::BankMoney,
        key: CountKey::of(HolderKind::Bank.code(), account),
        item: Some(account),
    }
}

/// The posted counts of the bank accounts dated `from..=to`.
pub(crate) fn counts(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<CountRecord>> {
    let t = BankCountTotals::F;
    let mut out = Vec::new();
    for doc in posted_within(ctx, org, BANK_COUNT, from, to)? {
        let covers = doc
            .table_draft_in(BankCountTables::F.bank_accounts, &Currencies::of(ctx))
            .strict()?
            .iter()
            .filter_map(|r| r.bank_account.map(|a| object(a.id())))
            .collect();
        out.push(CountRecord {
            document: doc.id,
            date: doc.date,
            covers,
            shortage: doc.totals.read(t.below_books)?,
            surplus: doc.totals.read(t.above_books)?,
            findings: None,
        });
    }
    Ok(out)
}

/// Registers the document type with its invariants and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(BankCount)
        .print(print::bank_count_act::BankCountAct)
        .typed::<BankCount>()
        .invariants();
}
