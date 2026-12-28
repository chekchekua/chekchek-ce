//! The module's parts of the demo templates (`module_sdk_ledger::demo`): the bank and cash
//! documents of every template, that is, the payments from customers and to suppliers, the taxes
//! due paid to the budget (to the payees of the tax cards, the real accounts for the demo address's
//! district, [`payees`]) and the February bank statement of `demo_trade`.

mod fop3;
mod it_diia;
pub(crate) mod payees;
mod production;
pub mod statement;
mod trade;
mod volume;

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::IncomeTaxBudget;
use module_sdk_ledger::demo::{Demo, DemoPart, TaxDue};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{BankAccount, CashDesk};
use module_sdk_ledger::kinds::{Contract, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, FieldId, Kind, NumForm, Ref};

use crate::documents::bank_payment::income_tax::Owed;
use crate::documents::bank_payment::model::{
    BankPayment, BankPaymentHeader, BankPaymentOp, BankPaymentOpKind,
};
use crate::documents::bank_receipt::model::{BankReceipt, BankReceiptHeader};
use crate::documents::money_common::model::BankRequisites;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    payees::register(m);
    fop3::register(m);
    production::register(m);
    it_diia::register(m);
    trade::register(m);
    volume::register(m);
}

/// Registers the part in each of the templates, in their order: the same part with its template
/// set.
pub(crate) fn demo_of(m: &mut ModuleBuilder<'_>, templates: &[&'static str], part: DemoPart) {
    for &template in templates {
        m.demo(DemoPart { template, ..part });
    }
}

/// A document `K` of a bank account: `header`, then the account (`field`), which is the order of
/// the keys in the seeded body.
pub(crate) fn bank_doc<K: Kind>(
    demo: &mut Demo<'_, '_>,
    date: NaiveDate,
    field: FieldId<Ref<BankAccount>, impl Sized>,
    account: Id,
    header: Body,
) -> Result<Value> {
    let h = header.set(field, Ref::new(account));
    demo.post(K::CODE, date, h.into(), Body::new().into())
}

/// A cash order `K` of a cash desk: `header` and the desk (`field`) after it.
pub(crate) fn cash_doc<K: Kind>(
    demo: &mut Demo<'_, '_>,
    date: NaiveDate,
    field: FieldId<Ref<CashDesk>, impl Sized>,
    desk: Id,
    header: Body,
) -> Result<Value> {
    let h = header.set(field, Ref::new(desk));
    demo.post(K::CODE, date, h.into(), Body::new().into())
}

/// «Списання з банківського рахунку» of a bank account: `header` and the account after it.
pub(crate) fn bank_payment(
    demo: &mut Demo<'_, '_>,
    date: NaiveDate,
    account: Id,
    header: Body,
) -> Result<Value> {
    bank_doc::<BankPayment>(
        demo,
        date,
        BankPaymentHeader::F.bank_account,
        account,
        header,
    )
}

/// «Надходження на банківський рахунок» of a bank account: `header` and the account after it.
pub(crate) fn bank_receipt(
    demo: &mut Demo<'_, '_>,
    date: NaiveDate,
    account: Id,
    header: Body,
) -> Result<Value> {
    bank_doc::<BankReceipt>(
        demo,
        date,
        BankReceiptHeader::F.bank_account,
        account,
        header,
    )
}

/// The purpose that a customer writes in its payment instruction and the bank receipt shows (a
/// statement always has one): «Оплата за товари (роботи, послуги) згідно з договором № П-1 від
/// 15.12.2025, у т. ч. ПДВ 20 % — 20 000,00 грн»; «…, без ПДВ» when the organization is not a VAT
/// payer on `date` or the contract is without VAT; for a payment in a currency (from a
/// nonresident), the English text of its bank. The VAT is the payer's: `amount × 20 / 120`
/// (п. 193.1 ПКУ).
pub(crate) fn customer_purpose(
    demo: &Demo<'_, '_>,
    date: NaiveDate,
    contract: Id,
    amount: CurAmount,
) -> Result<String> {
    use module_sdk_ledger::core_catalogs::{ContractData, ContractVatMode};
    let read = demo.ctx.read();
    let item = read.catalog_item_of(Contract::CODE, &contract)?;
    let card = item.data_draft::<ContractData>().strict()?;
    // saturate: a contract without a number leaves it blank, and the purpose then names the
    // contract
    let number = card.number.unwrap_or_default();
    let number = number.trim();
    if !amount.currency().is_uah() {
        let under = if number.is_empty() {
            item.name.clone()
        } else {
            format!("No. {number}")
        };
        return Ok(format!(
            "Payment for goods (services) under contract {under}"
        ));
    }
    let contract_text = match (number.is_empty(), card.date) {
        (true, _) => format!("«{}»", item.name),
        (false, Some(d)) => format!("№ {number} від {}", kernel::format_date_ua(d)),
        (false, None) => format!("№ {number}"),
    };
    let without_vat = matches!(
        card.vat_mode,
        Some(ContractVatMode::None | ContractVatMode::Export)
    );
    let vat = if without_vat || !read.is_vat_payer(&demo.org, date)? {
        "без ПДВ".to_string()
    } else {
        let rate = kernel::Percent::from_int(20);
        let vat = kernel::GrossAmount::from_amount(amount.amount())
            .split_vat(rate, kernel::Rounding::Kopeck)
            .vat();
        format!("у т. ч. ПДВ 20 % — {} грн", kernel::format_amount_ua(vat))
    };
    Ok(format!(
        "Оплата за товари (роботи, послуги) згідно з договором {contract_text}, {vat}"
    ))
}

/// Hryvnias of a bank account or a cash desk in hryvnias (the amount of a money document).
pub(crate) fn uah(units: i64) -> CurAmount {
    CurAmount::uah(Amount::from_int(units))
}

/// Hryvnias of a decimal literal of a template (`"12345.67"`).
pub(crate) fn uah_text(text: &str) -> Result<CurAmount> {
    text.parse::<Amount>()
        .map(CurAmount::uah)
        .map_err(|e| Error::internal(format!("сума «{text}» шаблону: {e}")))
}

/// Reads an amount kept in the session as a JSON value (a string or a number; blank is zero).
pub(crate) fn amount_in(v: &Value) -> Result<Amount> {
    match v {
        Value::Null => Ok(Amount::ZERO),
        Value::String(s) if s.is_empty() => Ok(Amount::ZERO),
        Value::String(s) => s
            .parse()
            .map_err(|_| Error::internal(format!("некоректна сума «{s}»"))),
        Value::Number(n) => n
            .to_string()
            .parse()
            .map_err(|_| Error::internal(format!("некоректна сума {n}"))),
        other @ (Value::Bool(_) | Value::Array(_) | Value::Object(_)) => {
            Err(Error::internal(format!("некоректна сума {other}")))
        }
    }
}

/// The header of a document of a response (`doc.new`, «на підставі») as a body to set fields of.
pub(crate) fn header_of(doc: &mut Value) -> Body {
    match doc["header"].take() {
        Value::Object(row) => Body::from_row(row),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            Body::new()
        }
    }
}

/// Pays the taxes the other parts left due (`TaxDue`), in their order: one payment order to the
/// budget for each (to `recipient` when the template pays its taxes to a separate budget account).
/// With the volume on, the dues of the story and of the volume layer are paid as one payment per
/// `(date, account, tax)` (`module_sdk_ledger::demo::aggregate_dues`).
pub(crate) fn pay_dues(demo: &mut Demo<'_, '_>, recipient: Option<Id>) -> Result<()> {
    let dues = demo.take_dues();
    pay_these(demo, dues, recipient)
}

/// Pays `dues` as [`pay_dues`] does.
pub(crate) fn pay_these(
    demo: &mut Demo<'_, '_>,
    dues: Vec<TaxDue>,
    recipient: Option<Id>,
) -> Result<()> {
    let dues = if demo.volume().is_on() {
        module_sdk_ledger::demo::aggregate_dues(dues)?
    } else {
        dues
    };
    for due in by_income(demo, dues)? {
        // The amount in the form the part that computed it gave it (`TaxDue::amount`).
        let amount = CurAmount::uah(due.amount_value()?);
        let h = Body::new()
            .set(
                BankPaymentHeader::F.operation,
                BankPaymentOpKind::TaxPayment,
            )
            .set(BankPaymentOp::F.tax, Ref::new(due.tax))
            .cur_form(
                BankPaymentHeader::F.amount,
                amount,
                NumForm::of(&due.amount),
            )
            .opt(BankRequisites::F.purpose, due.purpose)
            .opt(BankPaymentOp::F.counterparty, recipient.map(Ref::new));
        bank_payment(demo, due.date, due.account, h)?;
    }
    Ok(())
}

/// The dues with the ПДФО divided by the budget accounts of the income it was withheld from
/// ([`IncomeTaxBudget`]): the payroll leaves it due as one sum.
fn by_income(demo: &Demo<'_, '_>, dues: Vec<TaxDue>) -> Result<Vec<TaxDue>> {
    let pdfo = demo.by_code(Tax::CODE, Tax::PDFO.code())?;
    let mut out = Vec::new();
    for due in dues {
        if due.tax == pdfo {
            divide(demo, due, &mut out)?;
        } else {
            out.push(due);
        }
    }
    Ok(out)
}

/// Divides one due of the ПДФО. What no other income explains is of the staff: the wages, or the
/// income of the specialists of a Дія Сіті resident.
fn divide(demo: &Demo<'_, '_>, mut due: TaxDue, out: &mut Vec<TaxDue>) -> Result<()> {
    let read = demo.ctx.read();
    let staff = if read.tax_regime(&demo.org, due.date)?.is_resident() {
        IncomeTaxBudget::DiiaCity
    } else {
        IncomeTaxBudget::Wages
    };
    let owed = Owed::on(&read, &demo.org, due.date, None)?;

    let whole = due.amount_value()?;
    let mut rest = whole;
    for budget in IncomeTaxBudget::ALL.into_iter().filter(|b| *b != staff) {
        let part = owed.of(budget).min_of(rest);
        if !part.is_positive() {
            continue;
        }
        rest -= part;
        let mut other = due.clone();
        other.tax = payees::income_tax(demo, budget)?;
        other.amount = serde_json::to_value(part)?;
        out.push(other);
    }

    if rest.is_positive() {
        due.tax = payees::income_tax(demo, staff)?;
        // The whole due keeps the amount in the form the payroll gave it.
        if rest != whole {
            due.amount = serde_json::to_value(rest)?;
        }
        out.push(due);
    }
    Ok(())
}

/// A payment «на підставі» a document of a supplier (`payable.<role>`: `{doc, amount}`), on
/// `date` from `account`.
pub(crate) fn pay_payable(
    demo: &mut Demo<'_, '_>,
    payable: &Value,
    date: NaiveDate,
    account: Id,
) -> Result<()> {
    pay_payable_in(demo, payable, date, account, kernel::Currency::UAH)
}

/// [`pay_payable`] from an account in `currency`.
pub(crate) fn pay_payable_in(
    demo: &mut Demo<'_, '_>,
    payable: &Value,
    date: NaiveDate,
    account: Id,
    currency: kernel::Currency,
) -> Result<()> {
    let doc = module_sdk_ledger::demo::id_in(&payable["doc"])?;
    let amount = module_sdk_ledger::demo::amount_of(payable, "amount")?;
    let mut pay = demo.based_on(BankPayment::CODE, doc)?;
    pay["date"] = json!(date);
    // The amount in the form the part that left it gave it; the currency is the account's.
    let h = header_of(&mut pay)
        .set(BankPaymentHeader::F.bank_account, Ref::new(account))
        .cur_form(
            BankPaymentHeader::F.amount,
            CurAmount::new(amount, currency),
            NumForm::of(&payable["amount"]),
        );
    pay["header"] = h.into();
    demo.post_json(pay)?;
    Ok(())
}

/// Tops up СЕА by the VAT payable the VAT part left ([`module_sdk_ledger::demo::VatTopup`]), when
/// there is any, from the current account.
pub(crate) fn vat_topup(demo: &mut Demo<'_, '_>, date: NaiveDate) -> Result<()> {
    let Some(module_sdk_ledger::demo::VatTopup { amount }) = demo.take_handover()? else {
        return Ok(());
    };
    if !amount.is_positive() {
        return Ok(());
    }
    let (bank, sea) = (demo.r("bank.current")?, demo.r("bank.sea")?);
    let label = demo.period(demo.month)?.label_ua();
    let h = Body::new()
        .set(
            BankPaymentHeader::F.operation,
            BankPaymentOpKind::VatAccountTopup,
        )
        .set(BankPaymentOp::F.target_bank_account, Ref::new(sea))
        .cur_form(
            BankPaymentHeader::F.amount,
            CurAmount::uah(amount),
            NumForm::of(&serde_json::to_value(amount)?),
        )
        .set(
            BankRequisites::F.purpose,
            format!("Поповнення електронного рахунку ПДВ за {label}"),
        );
    bank_payment(demo, date, bank, h)?;
    Ok(())
}
