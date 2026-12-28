//! «Акт інвентаризації розрахунків з дебіторами і кредиторами», the default print form of
//! `closing.settlement_count`, with the note to it on the debts past the limitation period: whom
//! each is with, where they are, what the debt arose for, since when and by which document
//! (Положення № 879, розд. III п. 7.5). The details of ст. 9 Закону № 996-XIV are the sheet's.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use crate::documents::count_common::opened;
use crate::documents::settlement_count::{
    SETTLEMENT_COUNT, SettlementHeader, SettlementRow, SettlementTables, SettlementTotals,
};

/// Code of the form.
pub const SETTLEMENT_COUNT_ACT: &str = "closing.settlement_count_act";
const TITLE: &str = "Акт інвентаризації розрахунків з дебіторами і кредиторами";

/// «Акт інвентаризації розрахунків з дебіторами і кредиторами».
pub struct SettlementCountAct;

type Debt = <SettlementRow as FieldSet>::Draft;

/// An amount of the table: blank when there is none.
fn amount(a: Option<Amount>) -> String {
    format::blank_or(a.filter(|a| !a.is_zero()), format::amount)
}

/// The account of a debt.
pub(super) fn account(debt: &Debt) -> String {
    format::blank_or(debt.account.as_ref(), |a| a.code().to_string())
}

/// The debts with what the counterparties confirmed, and the totals.
fn debts(ctx: &PrintCtx<'_>, doc: &Document, rows: &[Debt]) -> Result<Table> {
    let names = ctx.names();
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::fixed("Рахунок", 15, Align::Center),
        Col::text("Контрагент", 3),
        Col::text("Договір", 2),
        Col::number("Дебіторська, грн"),
        Col::number("Кредиторська, грн"),
        Col::number("Узгоджено, грн"),
        Col::number("Не узгоджено, грн"),
        Col::number("Позовна давність минула, грн"),
        Col::number("Безнадійна, грн"),
    ])
    .size(80);
    for (i, row) in rows.iter().enumerate() {
        let name = |id: Option<Id>| names.opt(id.map(|i| i.to_string()).as_deref());
        table.row(vec![
            (i + 1).to_string(),
            account(row),
            name(row.counterparty.map(|c| c.id())),
            name(row.contract.map(|c| c.id())),
            amount(row.receivable_amount),
            amount(row.payable_amount),
            amount(row.agreed_amount),
            amount(row.disagreed_amount),
            amount(row.expired_amount),
            amount(row.hopeless_amount),
        ]);
    }

    let t = SettlementTotals::F;
    let agreed: Amount = rows.iter().filter_map(|r| r.agreed_amount).sum();
    let mut total = vec![
        String::new(),
        String::new(),
        "Разом".to_string(),
        String::new(),
    ];
    for sum in [
        doc.totals.read(t.receivable_amount)?,
        doc.totals.read(t.payable_amount)?,
        Some(agreed),
        doc.totals.read(t.disagreed_amount)?,
        doc.totals.read(t.expired_amount)?,
        doc.totals.read(t.hopeless_amount)?,
    ] {
        total.push(amount(sum));
    }
    table.bold_row(total);
    Ok(table)
}

/// The debts past the limitation period, of either side, each with that part of it alone.
pub(super) fn expired(debts: Vec<Debt>) -> Vec<Debt> {
    let is_positive = |a: Option<Amount>| a.is_some_and(|a| a.is_positive());
    let mut out = Vec::new();
    for mut debt in debts {
        if !is_positive(debt.expired_amount) {
            continue;
        }
        if is_positive(debt.receivable_amount) {
            debt.receivable_amount = debt.expired_amount;
        }
        if is_positive(debt.payable_amount) {
            debt.payable_amount = debt.expired_amount;
        }
        out.push(debt);
    }
    out
}

/// The debts with the address of the counterparty and their origin.
pub(super) fn origins(ctx: &PrintCtx<'_>, doc: &Document, rows: &[Debt]) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Найменування і місцезнаходження дебітора, кредитора", 4),
        Col::number("Сума заборгованості, грн"),
        Col::text("За що виникла", 2),
        Col::fixed("З якого часу", 20, Align::Center),
        Col::text("На підставі яких документів", 2),
    ])
    .size(80);
    for (i, row) in rows.iter().enumerate() {
        let party = match row.counterparty {
            Some(c) => {
                let party = ctx.party(&c.id(), doc.date)?;
                [party.full_name, party.address]
                    .into_iter()
                    .filter(|s| !s.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            None => String::new(),
        };
        let debt = [row.receivable_amount, row.payable_amount]
            .into_iter()
            .flatten()
            .sum();
        table.row(vec![
            (i + 1).to_string(),
            party,
            format::amount(debt),
            format::blank_or(row.debt_subject.as_deref(), str::to_string),
            format::blank_or(row.debt_since, format::date),
            format::blank_or(row.evidence.as_deref(), str::to_string),
        ]);
    }
    Ok(table)
}

impl PrintForm for SettlementCountAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(SETTLEMENT_COUNT_ACT, TITLE)
            .document(SETTLEMENT_COUNT)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт друкується з документа «Інвентаризація розрахунків з контрагентами»",
            ));
        };
        let h = SettlementHeader::read_draft(&doc.header).strict()?;
        let rows = doc
            .table_draft(SettlementTables::F.counted_debts)
            .strict()?;

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet.landscape().approved();
        opened(
            ctx,
            doc,
            &mut sheet,
            &h.order,
            &doc.table(SettlementTables::F.commission)?,
            &format!(
                "звірила розрахунки з дебіторами і кредиторами станом на {}.",
                format::date(doc.date)
            ),
        )?;
        sheet.lines(debts(ctx, doc, &rows)?);
        let past = expired(rows);
        if !past.is_empty() {
            sheet.appendix(
                "Довідка до акта інвентаризації розрахунків: заборгованість, строк позовної давності якої минув",
                origins(ctx, doc, &past)?,
            );
        }
        sheet
            .note("Акт складено у двох примірниках.")
            .accountant("Результат звірено з обліком");
        sheet.source(doc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn debt(receivable: &str, payable: &str, expired: Option<&str>) -> Debt {
        let f = SettlementRow::F;
        let amount = |s: &str| s.parse::<Amount>().expect("amount");
        let mut row = Row::new();
        row.write(f.receivable_amount, amount(receivable));
        row.write(f.payable_amount, amount(payable));
        row.write_opt(f.expired_amount, expired.map(amount));
        SettlementRow::read_draft(&row).strict().expect("row")
    }

    #[test]
    fn the_note_names_only_the_debts_past_the_limitation_period() {
        // Of 10 000,00 the period is over for 6 000,00; the debt of 1 000,00 is still in it.
        let rows = expired(vec![
            debt("10000", "0", Some("6000")),
            debt("0", "1000", None),
            debt("0", "3600", Some("3600")),
        ]);
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (amount(r.receivable_amount), amount(r.payable_amount)))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    format::amount("6000".parse().expect("amount")),
                    String::new()
                ),
                (
                    String::new(),
                    format::amount("3600".parse().expect("amount"))
                ),
            ]
        );
    }

    #[test]
    fn no_note_without_such_debts() {
        assert!(expired(vec![debt("10000", "0", None), debt("0", "1000", Some("0"))]).is_empty());
    }
}
