//! `vat.declarationSettings.set {org, period, seaAmount?, taxDebt?, refundToAccount?,
//! refundBankAccount?, refundPayments?: [{tax, treasuryAccount, amount}], seaFunds?: {money?,
//! toAccount?, toDebt?}, disabledShares?: {staff?, payroll?, processing?}, firstPeriod?}`: stores a
//! month's VAT return settings. All field errors are reported together (1001).
//!
//! The plain fields are replaced by every call: an absent one becomes blank. The sections
//! `seaFunds` and `disabledShares` came later, and a client that does not know them does not send
//! them, so an absent section keeps what is stored; a sent one replaces it whole, `{}` clears it. So
//! does `firstPeriod`, which `BY_RULE` clears.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::cash::BankAccountData;
use module_sdk_ledger::core_catalogs::TaxData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::vat_first_months;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DryRun, ErrorCode};

use crate::vat_return::queries::declaration::span_of;
use crate::vat_return::registers::settings::{
    self, DisabledShares, FirstPeriodWay, RefundPayment, ReturnSettings, SeaFunds,
};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ReturnSettingsSetInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
        seaAmount: "amount",
        taxDebt: "amount",
        refundToAccount: "amount",
        refundBankAccount: "uuid",
        refundPayments: {"list_of_objects": {
            tax: "uuid",
            treasuryAccount: "string",
            amount: "amount",
        }},
        seaFunds: {"nested_object": {
            money: "amount",
            toAccount: "amount",
            toDebt: "amount",
        }},
        disabledShares: {"nested_object": {
            staff: ["integer", {"number_between": [0, 100]}],
            payroll: ["integer", {"number_between": [0, 100]}],
            processing: ["integer", {"number_between": [0, 100]}],
        }},
        firstPeriod: {"one_of": FirstPeriodChoice},
    }
}

/// The way of the first period as sent (`firstPeriod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum FirstPeriodChoice {
    /// The program takes the way from what is filed.
    #[value(code = "BY_RULE")]
    ByRule,
    #[value(code = "WHOLE")]
    Whole,
    #[value(code = "APART")]
    Apart,
}

impl FirstPeriodChoice {
    /// The way to store; `None` clears it.
    fn way(self) -> Option<FirstPeriodWay> {
        match self {
            FirstPeriodChoice::ByRule => None,
            FirstPeriodChoice::Whole => Some(FirstPeriodWay::Whole),
            FirstPeriodChoice::Apart => Some(FirstPeriodWay::Apart),
        }
    }
}

pub struct DeclarationSettingsSet;

module_sdk_ledger::receipt! {
    /// What `vat.declarationSettings.set` wrote: `org`'s return settings for `period`.
    pub struct SettingsWritten {
        pub org: Id,
        pub period: Period,
    }
}

const LABELS: &[(&str, &str)] = &[
    ("seaAmount", "Сума за п. 200¹.3 ПКУ на момент подання"),
    ("taxDebt", "Податковий борг з ПДВ"),
    (
        "refundToAccount",
        "Бюджетне відшкодування на рахунок у банку",
    ),
    (
        "refundBankAccount",
        "Рахунок у банку для бюджетного відшкодування",
    ),
    (
        "refundPayments",
        "Бюджетне відшкодування в рахунок інших платежів",
    ),
    ("refundPayments.tax", "Податок"),
    ("refundPayments.treasuryAccount", "Рахунок у Казначействі"),
    ("refundPayments.amount", "Сума"),
    ("seaFunds", "Кошти на рахунку СЕА"),
    ("seaFunds.money", "Кошти на рахунку СЕА на момент подання"),
    (
        "seaFunds.toAccount",
        "Повернути з рахунку СЕА на рахунок у банку",
    ),
    (
        "seaFunds.toDebt",
        "Перерахувати з рахунку СЕА в рахунок податкового боргу",
    ),
    ("disabledShares", "Показники таблиці 3 додатка 4"),
    (
        "disabledShares.staff",
        "Особи з інвалідністю в середньообліковій чисельності, %",
    ),
    (
        "disabledShares.payroll",
        "Оплата праці осіб з інвалідністю у витратах на оплату праці, %",
    ),
    (
        "disabledShares.processing",
        "Витрати з переробки в ціні виготовлених товарів, %",
    ),
    ("firstPeriod", "Перший звітний період"),
];

fn non_negative(errors: &mut Vec<FieldError>, field: &str, a: Option<Amount>) -> Amount {
    check_non_negative(errors, field, a);
    // saturate: a blank amount means nothing is claimed (a period without settings claims nothing)
    a.unwrap_or(Amount::ZERO)
}

/// Adds an error if the amount of `field` is negative; a blank amount is not negative.
fn check_non_negative(errors: &mut Vec<FieldError>, field: &str, a: Option<Amount>) {
    if a.is_some_and(Amount::is_negative) {
        errors.push(FieldError::new(field, "Сума не може бути від'ємною"));
    }
}

impl Command for DeclarationSettingsSet {
    const NAME: &'static str = "vat.declarationSettings.set";
    /// Writes the settings of the processor «Декларація з ПДВ»: `RUN`.
    const ACCESS: Access = Access::processor("vat.declaration.get", ProcAction::Run);
    const DESCRIPTION: &'static str = "Записати налаштування декларації з ПДВ за місяць (податковий борг, бюджетне відшкодування)";
    const DETAILS: &'static str = "Розділи «Кошти на рахунку СЕА» й «Показники таблиці 3 додатка 4», яких у запиті немає, лишаються записаними; порожній розділ `{}` стирається. «Перший звітний період», якщо декларацію за неповний місяць реєстрації вже подано окремо: `WHOLE` — увесь період, `APART` — лише перший повний місяць, `BY_RULE` — вирішує програма.";
    const LABELS: &'static [(&'static str, &'static str)] = LABELS;
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// It writes the month's return settings.
    const EFFECT: WriteEffect = WriteEffect::Data;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = ReturnSettingsSetInput;
    /// The organization and the month written; the answer is the settings read again.
    type Output = SettingsWritten;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<ReturnSettings>()
    }

    fn respond(&self, done: &SettingsWritten, ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(settings::load(
            ctx,
            &done.org,
            done.period,
        )?)?)
    }

    fn execute(
        &self,
        input: ReturnSettingsSetInput,
        ctx: &mut WriteCtx<'_>,
    ) -> Result<SettingsWritten> {
        super::require_org(ctx, &input.org)?;
        let mut errors = Vec::new();
        let sea_amount = input.sea_amount.map(|a| *a);
        check_non_negative(&mut errors, "seaAmount", sea_amount);
        let tax_debt = non_negative(&mut errors, "taxDebt", input.tax_debt.map(|a| *a));
        let refund_to_account = non_negative(
            &mut errors,
            "refundToAccount",
            input.refund_to_account.map(|a| *a),
        );
        let stored = settings::load(ctx, &input.org, *input.period)?;
        let sea_funds = match input.sea_funds {
            Some(sent) => sea_funds_of(&sent),
            None => stored.sea_funds,
        };
        let disabled_shares = match input.disabled_shares {
            Some(sent) => disabled_shares_of(&sent)?,
            None => stored.disabled_shares,
        };
        let first_period = match input.first_period.map(|c| c.get()) {
            Some(choice) => {
                check_first_period(ctx, &input.org, *input.period, choice, &mut errors)?;
                choice.way()
            }
            None => stored.first_period,
        };
        if let Some(funds) = &sea_funds {
            check_sea_funds(funds, tax_debt, &mut errors);
        }
        let sea_to_account = sea_funds.as_ref().and_then(|f| f.to_account);
        let to_account =
            refund_to_account.is_positive() || sea_to_account.is_some_and(Amount::is_positive);
        let refund_bank_account = input.refund_bank_account.map(|a| *a);
        match refund_bank_account {
            Some(id) => check_refund_account(ctx, &id, &mut errors)?,
            None if to_account => errors.push(FieldError::new(
                "refundBankAccount",
                "Вкажіть рахунок у банку для бюджетного відшкодування",
            )),
            None => {}
        }
        let refund_payments = refund_payments_of(ctx, input.refund_payments, &mut errors)?;
        Error::check(errors)?;
        let s = ReturnSettings {
            sea_amount,
            tax_debt,
            refund_to_account,
            refund_bank_account,
            refund_payments,
            sea_funds,
            disabled_shares,
            first_period,
        };
        settings::save(ctx, &input.org, *input.period, &s)?;
        Ok(SettingsWritten {
            org: *input.org,
            period: *input.period,
        })
    }
}

/// The way of the first period is chosen only in the return of its last month, and only when the
/// period takes in more than that month (пп. «а» п. 202.1 ПКУ).
fn check_first_period(
    ctx: &WriteCtx<'_>,
    org: &Id,
    period: Period,
    choice: FirstPeriodChoice,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if choice.way().is_none() {
        return Ok(());
    }
    let reads = ctx.read();
    let span = span_of(&reads, org, period)?;
    if vat_first_months(&reads, org, &span)?.is_none() {
        errors.push(FieldError::new(
            "firstPeriod",
            format!(
                "{} — не останній місяць першого звітного періоду: спосіб обирають лише в декларації платника, зареєстрованого не з 1 числа, за перший повний місяць (пп. «а» п. 202.1 ПКУ)",
                period.label_ua()
            ),
        ));
    }
    Ok(())
}

/// The section `seaFunds` as sent; `None` when nothing is entered in it.
fn sea_funds_of(sent: &ReturnSettingsSetInputSeaFunds) -> Option<SeaFunds> {
    let funds = SeaFunds {
        money: sent.money.as_deref().copied(),
        to_account: sent.to_account.as_deref().copied(),
        to_debt: sent.to_debt.as_deref().copied(),
    };
    (funds != SeaFunds::default()).then_some(funds)
}

/// The section `disabledShares` as sent; `None` when nothing is entered in it.
fn disabled_shares_of(
    sent: &ReturnSettingsSetInputDisabledShares,
) -> Result<Option<DisabledShares>> {
    let shares = DisabledShares {
        staff: percent(sent.staff)?,
        payroll: percent(sent.payroll)?,
        processing: percent(sent.processing)?,
    };
    Ok((shares != DisabledShares::default()).then_some(shares))
}

/// Checks the signs, and that no more than the debt goes to repay it.
fn check_sea_funds(funds: &SeaFunds, tax_debt: Amount, errors: &mut Vec<FieldError>) {
    check_non_negative(errors, "seaFunds.money", funds.money);
    check_non_negative(errors, "seaFunds.toAccount", funds.to_account);
    check_non_negative(errors, "seaFunds.toDebt", funds.to_debt);
    if funds.to_debt.is_some_and(|a| a > tax_debt) {
        errors.push(FieldError::new(
            "seaFunds.toDebt",
            "Сума не може перевищувати податковий борг з ПДВ (додаток 3, графа 3 таблиці 2)",
        ));
    }
}

/// A whole percent; the input admits only 0–100.
fn percent(entered: Option<i64>) -> Result<Option<u32>> {
    entered
        .map(u32::try_from)
        .transpose()
        .map_err(|e| Error::internal(e.to_string()))
}

/// Reads the payments of the refund (line 20.2.2), each with its errors.
fn refund_payments_of(
    ctx: &WriteCtx<'_>,
    entered: Option<Vec<ReturnSettingsSetInputRefundPaymentsItem>>,
    errors: &mut Vec<FieldError>,
) -> Result<Vec<RefundPayment>> {
    let mut refund_payments = Vec::new();
    for (i, p) in entered
        // saturate: no payments of the refund listed: none
        .unwrap_or_default()
        .into_iter()
        .enumerate()
    {
        let path = |f: &str| format!("refundPayments[{i}].{f}");
        // saturate: the check above reports a blank payment amount; zero here
        let amount = p.amount.map(|a| *a).unwrap_or(Amount::ZERO);
        if !amount.is_positive() {
            errors.push(FieldError::new(
                path("amount"),
                "Сума має бути більшою за нуль",
            ));
        }
        // saturate: the field check reports a blank treasury account
        let account = p.treasury_account.unwrap_or_default();
        let account = account.trim().replace(' ', "");
        if account.is_empty() {
            errors.push(FieldError::new(
                path("treasuryAccount"),
                "Вкажіть рахунок у Казначействі (IBAN)",
            ));
        }
        let tax = tax_of_payment(ctx, p.tax.map(|t| *t), &path("tax"), errors)?;
        if let Some(tax) = tax {
            refund_payments.push(RefundPayment {
                tax,
                treasury_account: account,
                amount,
            });
        }
    }
    Ok(refund_payments)
}

/// Checks the bank account the refund is paid to.
fn check_refund_account(
    ctx: &WriteCtx<'_>,
    account: &Id,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let card = ctx.catalog_item_opt(account)?;
    let problem = match card.filter(|c| c.catalog_type == "bank_account") {
        None => Some("Оберіть рахунок у банку з довідника «Банківські рахунки»"),
        Some(card) if crate::sea::is_sea_account(&card.data)? => Some(
            "Бюджетне відшкодування перераховується на поточний рахунок у банку, а не на рахунок СЕА ПДВ (Д3, пп. «а»)",
        ),
        Some(card) => {
            let iban = card.data.read(BankAccountData::F.iban)?;
            iban.is_none_or(|i| i.trim().is_empty())
                .then_some("У картці рахунку немає IBAN")
        }
    };
    errors.extend(problem.map(|text| FieldError::new("refundBankAccount", text)));
    Ok(())
}

/// The tax a payment of the refund is offset against; `None` when it is blank or not a tax.
fn tax_of_payment(
    ctx: &WriteCtx<'_>,
    tax: Option<Id>,
    path: &str,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Id>> {
    let Some(id) = tax else {
        errors.push(FieldError::new(
            path,
            "Вкажіть податок, у рахунок якого зараховується відшкодування",
        ));
        return Ok(None);
    };
    let card = ctx.catalog_item_opt(&id)?;
    let Some(card) = card.filter(|c| c.catalog_type == "tax") else {
        errors.push(FieldError::new(
            path,
            "Оберіть податок з довідника «Податки»",
        ));
        return Ok(None);
    };
    let budget_code = card.data.read(TaxData::F.budget_code)?;
    if budget_code.is_none_or(|c| c.trim().is_empty()) {
        errors.push(FieldError::new(
            path,
            "У довіднику «Податки» не заповнено код бюджетної класифікації",
        ));
    }
    Ok(Some(id))
}
