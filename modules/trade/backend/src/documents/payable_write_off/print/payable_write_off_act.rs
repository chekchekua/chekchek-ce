//! «Акт списання кредиторської заборгованості», the default print form of «Списання кредиторської
//! заборгованості» (`trade.payable_write_off`): the act of inventory and the decision, every
//! creditor with the contract, the documents of the debt, the debt and what is written off, the
//! income account, the commission and the head (the mandatory details of ст. 9 Закону № 996-XIV,
//! `crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{commission, format, words};

use crate::documents::codes::PAYABLE_WRITE_OFF;
use crate::documents::payable_write_off::{
    DebtKind, DebtOrigin, PayableWriteOffHeader, PayableWriteOffTables,
};
use crate::print::common::printed_text;
use crate::print::party_change::{Act, ActParty, build_signed};

/// Code of the form.
pub const PAYABLE_WRITE_OFF_ACT: &str = "trade.payable_write_off_act";

/// Title of the form.
const TITLE: &str = "Акт списання кредиторської заборгованості";

/// «Акт списання кредиторської заборгованості».
pub struct PayableWriteOffAct;

impl PrintForm for PayableWriteOffAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(PAYABLE_WRITE_OFF_ACT, TITLE)
            .document(PAYABLE_WRITE_OFF)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Акт списання кредиторської заборгованості» друкується з документа",
            ));
        };
        let f = PayableWriteOffHeader::F;
        let act = printed_text(doc, f.inventory_act)?;
        let order = printed_text(doc, f.order)?;
        let basis: Vec<String> = [("акт інвентаризації", &act), ("рішення керівника", &order)]
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(what, text)| format!("{what}: {text}"))
            .collect();
        let (table, total) = written_off(ctx, doc)?;
        let members = commission::members_of(
            ctx,
            &doc.table(PayableWriteOffTables::F.commission)?,
            doc.date,
        )?;
        build_signed(
            ctx,
            doc,
            Act {
                title: TITLE,
                subtitle: "(борг, який не підлягає погашенню)",
                parties: vec![ActParty::Org("Організація")],
                basis: basis.join("; "),
                preamble: String::new(),
                points: grounds(),
                table,
                total: ("Разом списано".to_string(), total),
                words_label: "Разом списано",
            },
            words::words_uah(total),
            commission::signatures(&members),
        )
    }
}

/// The debts written off and their total.
fn written_off(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, Amount)> {
    let mut table = columns();
    let names = ctx.names();
    let name = |id: Option<Id>| names.opt(id.map(|i| i.to_string()).as_deref());
    let mut total = Amount::ZERO;
    for (i, row) in doc
        .table_draft(PayableWriteOffTables::F.payables)
        .strict()?
        .into_iter()
        .enumerate()
    {
        // A row of a draft without the amount or the contract prints zero.
        let amount: Amount = row.amount.into_iter().sum();
        let balance: Amount = row.debt_balance.into_iter().sum();
        total += amount;
        let mut ground = name(row.contract.map(|c| c.id()));
        if let Some(evidence) = row.evidence.filter(|e| !e.trim().is_empty()) {
            ground = format!("{ground}; {}", evidence.trim());
        }
        if row.kind == Some(DebtKind::Advance) {
            ground = format!("одержаний аванс: {ground}");
        }
        table.row(vec![
            (i + 1).to_string(),
            name(row.counterparty.map(|c| c.id())),
            ground,
            format::amount(balance),
            format::amount(amount),
            match row.debt_origin {
                Some(DebtOrigin::Other) => "746".to_string(),
                Some(DebtOrigin::Operating) | None => "717".to_string(),
            },
        ]);
    }
    Ok((table, total))
}

/// Why the debts are written off and where the income goes.
fn grounds() -> Vec<String> {
    vec![
                    "За наведеною заборгованістю минув строк позовної давності (стаття 257 Цивільного кодексу України) або зобов'язання не підлягає погашенню.".to_string(),
                    "Списану суму визнано доходом звітного періоду (пункт 5 НП(С)БО 11 «Зобов'язання»): заборгованість операційного циклу — на субрахунку 717, іншу — на субрахунку 746.".to_string(),
    ]
}

/// The columns of the written-off debts.
fn columns() -> Table {
    Table::new(vec![
        Col::center("№"),
        Col::text("Кредитор", 3),
        Col::text("Договір, документи боргу", 3),
        Col::number("Борг, грн"),
        Col::number("Списано, грн"),
        Col::center("Дохід, субрахунок"),
    ])
}
