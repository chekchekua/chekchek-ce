//! «Акт інвентаризації коштів на рахунках у банках», the print form of `closing.bank_count`: every
//! account with its balance on the books, by the statement of the bank and the difference
//! (Положення № 879, розд. III п. 6.3). The details of ст. 9 Закону № 996-XIV are the sheet's.

use module_sdk_ledger::cash::{Holder, HolderKind, HolderRef};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::{Currencies, FieldSet, TypedRow};

use crate::documents::bank_count::{BANK_COUNT, BankCountHeader, BankCountTables, BankCountTotals};
use crate::documents::count_common::opened;

/// Code of the form.
pub const BANK_COUNT_ACT: &str = "closing.bank_count_act";
const TITLE: &str = "Акт інвентаризації коштів на рахунках у банках";

/// «Акт інвентаризації коштів на рахунках у банках».
pub struct BankCountAct;

/// The accounts with their balances.
fn accounts(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Рахунок, банк", 3),
        Col::fixed("Валюта", 14, Align::Center),
        Col::number("За даними обліку"),
        Col::number("За випискою банку"),
        Col::number("Розбіжність"),
        Col::fixed("Дата виписки", 20, Align::Center),
        Col::text("Примітка", 2),
    ])
    .size(80);
    let rows = doc
        .table_draft_in(BankCountTables::F.bank_accounts, &Currencies::of(ctx))
        .strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let Some(account) = row.bank_account else {
            continue;
        };
        let holder = Holder::load(
            ctx,
            HolderKind::Bank,
            &doc.org,
            HolderRef::new(account.id()),
        )?;
        let amount = |a: Option<module_sdk_ledger::kernel::CurAmount>| {
            format::blank_or(a, |a| format::amount(a.amount()))
        };
        table.row(vec![
            (i + 1).to_string(),
            [holder.name, holder.iban]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
            holder.currency,
            amount(row.book_balance),
            amount(row.statement_balance),
            amount(row.deviation),
            format::blank_or(row.statement_date, format::date),
            format::blank_or(row.note, |note| note),
        ]);
    }
    Ok(table)
}

impl PrintForm for BankCountAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(BANK_COUNT_ACT, TITLE)
            .document(BANK_COUNT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт друкується з документа «Інвентаризація коштів у банку»",
            ));
        };
        let h = BankCountHeader::read_draft(&doc.header).strict()?;
        let t = BankCountTotals::F;
        let total = |a: Option<Amount>| format::blank_or(a, format::amount);

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        opened(
            ctx,
            doc,
            &mut sheet,
            &h.order,
            &doc.table(BankCountTables::F.commission)?,
            &format!(
                "звірила залишки коштів на рахунках у банках за даними обліку з виписками банків станом на {}.",
                format::date(doc.date)
            ),
        )?;
        sheet
            .approved()
            .lines(accounts(ctx, doc)?)
            .total(
                "За випискою більше, грн",
                total(doc.totals.read(t.above_books)?),
            )
            .total(
                "За випискою менше, грн",
                total(doc.totals.read(t.below_books)?),
            )
            .note("Акт складено у двох примірниках.")
            .accountant("Результат звірено з обліком");
        sheet.source(doc)
    }
}
