//! The structural invariants of «Введення залишків», checked on posting with the generic checks.

use kernel::{Amount, Qty};

use super::{
    AccountLine, BLANK_BALANCE, CASH, CashKind, CashLine, CashLineDraft, OpeningBalanceTables,
    OpeningBalanceType, OpeningSide, SETTLEMENTS, STOCK, SettlementLine, SettlementLineDraft,
    StockLine, StockLineDraft, tables,
};
use crate::accounting::docs::opening_contributor::{AccountRow, account_rows, contributed_rows};
use crate::accounting::docs::{OPENING_ACCOUNT, path, row_msg};
use crate::accounting::tax_profile::{AccountingFloors, TaxProfileReadExt};
use crate::accounts::Chart;
use crate::core_catalogs::ContractData;
use crate::document::Document;
use crate::error::{FieldError, Result};
use crate::kinds::Contract;
use crate::posting::PostingReads;
use crate::register_side::RowProblem;
use crate::typed::{Currencies, FieldSet, Kind, TableSet, TypedRow};

/// Checks the invariants of [`super::OpeningBalance`].
pub(super) fn check_rows(
    ctx: &dyn PostingReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    check_first_day(ctx, doc, errors)?;
    let chart = ctx.chart()?;
    check_not_empty(ctx, doc, errors);

    // An earlier version of the program posted a money row whose currency is not that of its holder
    // and an account row with an amount in no named currency, so a document posted already is posted
    // and saved again, and only a new posting is refused. The checks of a posting read the version
    // being saved, so a change of a posted document is not refused either; the integrity check names
    // the balance of the money (`engine.currency_money_on_hryvnia_account`).
    let posted = ctx
        .document_opt(&doc.id)?
        .is_some_and(|stored| stored.is_posted());

    let mut all_zero = true;
    for row in account_rows(ctx, doc)? {
        all_zero &= check_account(ctx, &chart, &row, errors)?;
        if !posted {
            check_account_currency(ctx, &chart, &row, errors)?;
        }
    }
    let tables = tables(ctx, doc)?;
    // A document whose every balance is zero posts nothing: it is not needed.
    let all_zero = all_zero
        && tables.stock.iter().all(StockLineDraft::is_zero)
        && tables.settlements.iter().all(SettlementLineDraft::is_zero)
        && tables.cash.iter().all(CashLineDraft::is_zero);
    if all_zero && errors.is_empty() {
        errors.push(FieldError::new(
            "",
            "Усі залишки нульові: проводити нічого, документ не потрібен",
        ));
    }
    for (i, line) in tables.stock.iter().enumerate() {
        check_stock(&chart, i, line, errors);
    }
    for (i, line) in tables.settlements.iter().enumerate() {
        check_settlement(ctx, doc, i, line, errors)?;
    }
    for (i, line) in tables.cash.iter().enumerate() {
        check_cash(i, line, errors);
        super::currency::check_cash_amount(ctx, i, line, errors)?;
        if !posted {
            super::currency::check_cash(ctx, &chart, i, line, errors)?;
        }
    }

    errors.extend(
        OpeningBalanceType
            .account_row_problems(ctx, doc)?
            .into_iter()
            .filter_map(RowProblem::into_refusal),
    );
    Ok(())
}

/// The balances are as of the eve of the first accounting day. That day must not be earlier than
/// the program's limit for the tax system of the organization on that day (01.01.2011; the single
/// tax: 01.01.2012).
fn check_first_day(
    ctx: &dyn PostingReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if ctx.catalog_item_opt(&doc.org)?.is_none() {
        return Ok(());
    }
    let first_day = kernel::dates::next_day(doc.date);
    let system = ctx.tax_profile(&doc.org, first_day)?.tax_system;
    let floors = AccountingFloors::load(ctx)?;
    if first_day < floors.of(system) {
        errors.push(FieldError::new("date", floors.refusal(system)));
    }
    Ok(())
}

fn check_not_empty(ctx: &dyn PostingReads, doc: &Document, errors: &mut Vec<FieldError>) {
    let mut names = Vec::new();
    OpeningBalanceTables::names(&mut names);
    let own: usize = names.iter().map(|table| doc.rows(table).len()).sum();
    if own + contributed_rows(ctx.app(), doc) == 0 {
        errors.push(FieldError::new(
            "",
            "Документ не містить жодного рядка залишків",
        ));
    }
}

/// A row of «Залишки по рахунках» or of the tab of a module: a leaf account, not 00, with one side
/// that is not negative, an off-balance account by debit. Returns whether the row has no balance: it
/// posts nothing.
fn check_account(
    ctx: &dyn PostingReads,
    chart: &Chart,
    r: &AccountRow,
    errors: &mut Vec<FieldError>,
) -> Result<bool> {
    let (row, i, label) = (&r.row, r.index, r.label.as_str());
    let at = |field: &str| path(&r.table, i, &r.field(ctx, field));
    let line = AccountLine::read_draft_in(row, &Currencies::of(ctx)).strict()?;
    let f = AccountLine::F;
    let account = line.account_code();
    // saturate: a blank row debit counts as zero (a row has either the debit or the credit)
    let dr = line.dr.unwrap_or(Amount::ZERO);
    // saturate: a blank row credit counts as zero (a row has either the debit or the credit)
    let cr = line.cr.unwrap_or(Amount::ZERO);
    if account == OPENING_ACCOUNT {
        errors.push(FieldError::new(
            at(f.account.name()),
            row_msg(label, i, "рахунок 00 є допоміжним"),
        ));
    } else if !chart.is_leaf(account) {
        errors.push(FieldError::new(
            at(f.account.name()),
            row_msg(
                label,
                i,
                &format!("рахунок {account} має субрахунки, вкажіть субрахунок"),
            ),
        ));
    }
    if line.dr.is_none() && line.cr.is_none() {
        errors.push(FieldError::new(
            at(f.dr.name()),
            row_msg(label, i, BLANK_BALANCE),
        ));
    } else if line.is_zero() {
        // No balance: the row posts nothing.
    } else if dr.is_zero() == cr.is_zero() {
        errors.push(FieldError::new(
            at(f.dr.name()),
            row_msg(label, i, "вкажіть суму або в Дт, або в Кт"),
        ));
    } else if !cr.is_zero() && chart.get(account).is_some_and(|a| a.off_balance) {
        // Off-balance accounts are kept by debit only (Інструкція № 291, клас 0).
        errors.push(FieldError::new(
            at(f.cr.name()),
            row_msg(
                label,
                i,
                &format!("залишок позабалансового рахунку {account} вводиться за дебетом"),
            ),
        ));
    }
    for (side, value) in [(f.dr, dr), (f.cr, cr)] {
        if value.is_negative() {
            errors.push(FieldError::new(
                at(side.name()),
                row_msg(label, i, "сума не може бути від'ємною"),
            ));
        }
    }
    Ok(line.is_zero())
}

/// An amount in a currency of an account row names its currency.
fn check_account_currency(
    ctx: &dyn PostingReads,
    chart: &Chart,
    r: &AccountRow,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let line = AccountLine::read_draft_in(&r.row, &Currencies::of(ctx)).strict()?;
    if let Some((field, text)) = super::currency::lost_in_account_row(ctx, chart, &line)? {
        errors.push(FieldError::new(
            path(&r.table, r.index, &r.field(ctx, field)),
            row_msg(&r.label, r.index, &text),
        ));
    }
    Ok(())
}

fn check_stock(chart: &Chart, i: usize, line: &StockLineDraft, errors: &mut Vec<FieldError>) {
    let (sf, stock_label) = (StockLine::F, STOCK.label());
    let at = |field: &str| path(STOCK.name(), i, field);
    // saturate: a blank quantity is not positive, so it is rejected here
    if !line.is_zero() && !line.qty.unwrap_or(Qty::ZERO).is_positive() {
        errors.push(FieldError::new(
            at(sf.qty.name()),
            row_msg(stock_label, i, "кількість має бути більшою за нуль"),
        ));
    }
    // saturate: a blank amount is not negative; its own check judges the amount
    if line.amount.unwrap_or(Amount::ZERO).is_negative() {
        errors.push(FieldError::new(
            at(sf.amount.name()),
            row_msg(stock_label, i, "сума не може бути від'ємною"),
        ));
    }
    if let Some(a) = &line.account
        && chart
            .get(a.code())
            .is_none_or(|acc| !acc.quantitative || !chart.is_leaf(a.code()))
    {
        errors.push(FieldError::new(
            at(sf.account.name()),
            row_msg(
                stock_label,
                i,
                "рахунок має бути кількісним субрахунком обліку запасів",
            ),
        ));
    }
}

fn check_settlement(
    ctx: &dyn PostingReads,
    doc: &Document,
    i: usize,
    line: &SettlementLineDraft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (f, settlements_label) = (SettlementLine::F, SETTLEMENTS.label());
    let at = |field: &str| path(SETTLEMENTS.name(), i, field);
    // saturate: a blank row amount counts as zero (rejected below)
    let amount = line.amount.unwrap_or(Amount::ZERO);
    if amount.is_zero() && !line.is_zero() {
        errors.push(FieldError::new(
            at(f.amount.name()),
            row_msg(settlements_label, i, "сума не може бути нульовою"),
        ));
    }
    // The VAT inside a debt or an advance is a part of it (ПКУ п. 193.1; the same rule as the
    // wizard «Нове підприємство» and `engine.settlements_vat_within_amount`).
    // saturate: a blank row VAT counts as zero: a balance without VAT
    if line.vat_amount.unwrap_or(Amount::ZERO).abs() > amount.abs() {
        errors.push(FieldError::new(
            at(f.vat_amount.name()),
            row_msg(
                settlements_label,
                i,
                "ПДВ не може перевищувати суму боргу чи авансу",
            ),
        ));
    }
    if let (Some(contract), Some(cp)) = (line.contract, line.counterparty) {
        let c = ctx.catalog_item_of(Contract::CODE, &contract.id())?;
        if c.data.read(ContractData::F.counterparty)?.map(|r| r.id()) != Some(cp.id()) {
            errors.push(FieldError::new(
                at(f.contract.name()),
                row_msg(
                    settlements_label,
                    i,
                    "договір укладено з іншим контрагентом",
                ),
            ));
        }
    }
    check_debt_dates(i, line, amount, doc.date, errors);
    check_advance_invoice(i, line, amount, errors);
    for (field, text) in line.currency_problems(ctx)? {
        errors.push(FieldError::new(
            at(field),
            row_msg(settlements_label, i, &text),
        ));
    }
    Ok(())
}

/// The day a debt arose is not after the day of the balances, and it is not to be paid before it
/// arose. An advance has no «Оплатити до»: the other side owes a supply, not money.
fn check_debt_dates(
    i: usize,
    line: &SettlementLineDraft,
    amount: Amount,
    balances: kernel::Date,
    errors: &mut Vec<FieldError>,
) {
    let f = SettlementLine::F;
    let mut refuse = |field: &str, text: &str| {
        errors.push(FieldError::new(
            path(SETTLEMENTS.name(), i, field),
            row_msg(SETTLEMENTS.label(), i, text),
        ));
    };

    if line.arose_on.is_some_and(|arose| arose > balances) {
        refuse(
            f.arose_on.name(),
            &format!(
                "дата виникнення не може бути пізнішою за дату залишків {}",
                kernel::format_date_ua(balances)
            ),
        );
    }
    let Some(due) = line.due_date else {
        return;
    };
    if amount.is_negative() {
        refuse(
            f.due_date.name(),
            "«Оплатити до» вказують лише для боргу (додатна сума); для авансу — дата виникнення",
        );
    } else if line.arose_on.is_some_and(|arose| due < arose) {
        refuse(
            f.due_date.name(),
            "«Оплатити до» не може бути раніше за дату виникнення",
        );
    }
}

/// The details of a tax invoice on an advance belong to a buyer's advance only; with a rate without
/// VAT, there is no VAT inside the advance (ст. 195, 197 ПКУ).
fn check_advance_invoice(
    i: usize,
    line: &SettlementLineDraft,
    amount: Amount,
    errors: &mut Vec<FieldError>,
) {
    let (f, settlements_label) = (SettlementLine::F, SETTLEMENTS.label());
    let at = |field: &str| path(SETTLEMENTS.name(), i, field);
    let invoice_given = line.advance_vat_rate.is_some()
        || line.advance_invoice_number.is_some()
        || line.advance_invoice_date.is_some()
        || line.advance_invoice_line.is_some()
        || line.advance_invoice_description.is_some()
        || line.advance_invoice_uktzed.is_some()
        || line.advance_invoice_unit.is_some()
        || line.advance_invoice_qty.is_some()
        || line.advance_invoice_price.is_some();
    if line.advance_invoice_line.is_some_and(|n| n < 1) {
        errors.push(FieldError::new(
            at(f.advance_invoice_line.name()),
            row_msg(settlements_label, i, "номер рядка ПН — від 1"),
        ));
    }
    if invoice_given && !(amount.is_negative() && line.side == Some(OpeningSide::Customer)) {
        errors.push(FieldError::new(
            at(f.advance_vat_rate.name()),
            row_msg(
                settlements_label,
                i,
                "ставку, номер і дату ПН на аванс вказують лише для авансу покупця (від'ємна сума, сторона «Покупець»)",
            ),
        ));
    }
    if let Some(rate) = line.advance_vat_rate
        && !rate.is_taxed()
        && line.vat_amount.is_some_and(|v| !v.is_zero())
    {
        errors.push(FieldError::new(
            at(f.vat_amount.name()),
            row_msg(
                settlements_label,
                i,
                &format!(
                    "аванс за ставкою «{}» ПДВ не містить — ПДВ має бути 0",
                    rate.label()
                ),
            ),
        ));
    }
}

fn check_cash(i: usize, line: &CashLineDraft, errors: &mut Vec<FieldError>) {
    let (cf, cash_label) = (CashLine::F, CASH.label());
    let at = |field: &str| path(CASH.name(), i, field);
    match line.kind {
        Some(CashKind::Bank) if line.bank_account.is_none() => {
            errors.push(FieldError::new(
                at(cf.bank_account.name()),
                row_msg(cash_label, i, "не вказано банківський рахунок"),
            ));
        }
        Some(CashKind::Cash) if line.cash_desk.is_none() => {
            errors.push(FieldError::new(
                at(cf.cash_desk.name()),
                row_msg(cash_label, i, "не вказано касу"),
            ));
        }
        Some(CashKind::Bank | CashKind::Cash) | None => {}
    }
    // saturate: a blank amount is not positive, so it is rejected here
    if !line.is_zero() && !line.amount.unwrap_or(Amount::ZERO).is_positive() {
        errors.push(FieldError::new(
            at(cf.amount.name()),
            row_msg(cash_label, i, "сума має бути більшою за нуль"),
        ));
    }
}
