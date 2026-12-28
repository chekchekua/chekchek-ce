//! An offset of two contracts in one foreign currency: our debt to a nonresident supplier against its
//! debt to us as a buyer.
//!
//! Both debts are monetary items in the currency (НП(С)БО 21 п. 4). The offset is an operation of its
//! date: Дт 632 Кт 362 of the amount in the currency at the NBU rate of that day (п. 5), and the
//! exchange difference of the settled part of each debt is recognised on the same day (п. 8: «а
//! також на дату здійснення господарської операції в її межах»). The document only declares the
//! settlement on its movements ([`DebtValue::Rate`]); the calculator «Курсова різниця» books the
//! differences.
//!
//! The program does not net contracts in different currencies: the parties would have to agree on a
//! rate, and the law speaks of homogeneous claims (ЦКУ ст. 601).

use module_sdk_ledger::format;
use module_sdk_ledger::fx::debt::DebtValue;
use module_sdk_ledger::kernel::{CurAmount, Rounding, Valued};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementAccounts;
use module_sdk_ledger::typed::{FieldSet, Ref};

use super::F;
use super::model::{DebtOffsetHeader, OffsetForm, OffsetKind};
use crate::documents::common::party_change::balance_before;
use crate::documents::common::{Balance, Deal, Side};

/// The errors of the currencies of an offset: two different ones, and what an offset in a foreign
/// currency does not do (a notice of one party, a future supply).
pub(super) fn check(
    header: &<DebtOffsetHeader as FieldSet>::Draft,
    customer: &Deal,
    supplier: &Deal,
) -> Vec<FieldError> {
    if customer.currency != supplier.currency {
        return vec![F.supplier_contract.error(format!(
            "Договори в різних валютах ({} і {}): програма зараховує борги лише в одній валюті. Залік у різних валютах за курсом, який узгодили сторони, запишіть документом «Ручна операція»",
            customer.currency, supplier.currency
        ))];
    }
    let mut errors = Vec::new();
    if !customer.foreign() {
        return errors;
    }
    if header.offset_form == Some(OffsetForm::UnilateralNotice) {
        errors.push(F.offset_form.error(
            "Залік у валюті оформлюйте двостороннім актом: заяву однієї сторони програма проводить лише за гривневими договорами",
        ));
    }
    if header.offset_kind == Some(OffsetKind::FutureSupply) {
        errors.push(F.offset_kind.error(
            "Залік у рахунок майбутньої поставки програма проводить лише за гривневими договорами",
        ));
    }
    errors
}

/// The errors of an offset of `taken` above a debt of either contract.
fn above_debt(
    taken: CurAmount,
    code: &str,
    receivable: &Balance,
    payable: &Balance,
) -> Result<Vec<FieldError>> {
    let mut errors = Vec::new();
    for (balance, whose) in [
        (receivable, "борг покупця"),
        (payable, "нашу заборгованість постачальнику"),
    ] {
        let debt = balance.settleable_debt();
        if taken.checked_cmp(debt)?.is_gt() {
            errors.push(F.amount.error(format!(
                "Сума заліку {} {code} більша за {whose} за договором на дату документа ({} {code})",
                format::amount(taken.amount()),
                format::amount(debt.amount())
            )));
        }
    }
    Ok(errors)
}

/// The movements of an offset of `amount` in the one foreign currency of both contracts.
pub(super) fn post(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    accounts: &crate::model::accounts::TradeAccounts,
    customer: &Deal,
    supplier: &Deal,
    amount: Amount,
) -> Result<MovementSet> {
    let accounts: &SettlementAccounts = &accounts.settlements;
    let code = customer.currency.as_str();
    let contract = Ref::new(customer.contract);
    let currency = module_sdk_ledger::fx::contract_currency_strict(ctx, contract)?;
    let Some(rate) = module_sdk_ledger::fx::fx_rate_on(ctx, currency, doc.date)? else {
        return Err(Error::business(format!(
            "Немає курсу НБУ {code} на {}: завантажте курси валют",
            format::date(doc.date)
        )));
    };
    let taken = CurAmount::new(amount, currency);
    let receivable = balance_before(ctx, customer, Side::Customer)?;
    let payable = balance_before(ctx, supplier, Side::Supplier)?;
    Error::check(above_debt(taken, code, &receivable, &payable)?)?;
    let (entry, movements) = module_sdk_ledger::settlements::net(
        accounts,
        customer,
        supplier,
        Valued::at(taken, &rate)?,
        [
            vat_inside(&receivable, taken)?,
            vat_inside(&payable, taken)?,
        ],
        format!(
            "Взаємозалік заборгованостей, {}: {} {code} за курсом {}",
            doc.number,
            format::amount(amount),
            format::rate(rate.rate())
        ),
    );
    let mut set = MovementSet::new();
    set.entry(entry);
    for m in movements {
        set.movement(DebtValue::Rate.stamp(m));
    }
    Ok(set)
}

/// The VAT inside the part `taken` of a debt: in proportion to its book value in hryvnias.
fn vat_inside(balance: &Balance, taken: CurAmount) -> Result<Amount> {
    let debt = balance.settleable_debt();
    Ok(match taken.ratio(debt)? {
        Some(share) => balance.debt_vat_share(balance.debt().pro_rata(share, Rounding::Kopeck)),
        None => Amount::ZERO,
    })
}
