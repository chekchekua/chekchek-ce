//! Step 60 of `org.create`: the balances of the wizard → rows of the opening document.

use crate::acc;
use kernel::{Amount, CurAmount, Id, Qty};
use serde_json::{Value, json};

use super::draft::{balance_table_label, blank_balance};
use super::{cur_in, remap, rows};
use crate::accounting::catalogs::{CounterpartyData, ItemData, counterparty_with_code};
use crate::accounting::catalogs::{CounterpartyKind, ItemKind};
use crate::accounting::people::EmployeeData;
use crate::accounting::policy::PolicyReadExt;
use crate::accounting::settlements::Side;
use crate::accounting::vat::VatRates;
use crate::catalog::CatalogItemInput;
use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::fields::{Fields, Row};
use crate::platform::setup::{DraftPlace, OpeningRow, SetupDraft, SetupState, SetupStep};
use crate::typed::TypedRow;

use super::model::{
    AccountBalance, CashBalance, CashHolder, CurrencyGiven, PayrollBalance, StockBalance,
};
use settlements::SettlementTable;

mod settlements;

/// The foreign currency of a balances row, read once from the «Валюти» catalog: the card (`id`)
/// goes into the rows and the contract, the ISO code (`code`) into the НБУ rate and the contract
/// name. Hryvnia is `None`, never a `RowCurrency`.
#[derive(Debug, Clone, Copy)]
struct RowCurrency {
    id: Id,
    code: kernel::Currency,
}

/// Step 60: the wizard's balances become rows of the opening document. It also creates the
/// counterparties, contracts, items and employees named inline.
pub(super) struct BalancesStep;

impl BalancesStep {
    fn counterparty(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        v: &Value,
        path: &str,
        foreign_currency: bool,
        side: Side,
    ) -> Result<Id> {
        if let Some(s) = v.as_str() {
            let id = Id::parse(s)
                .map_err(|_| Error::field(path, "Некоректне посилання на контрагента"))?;
            ctx.catalog_item_of("counterparty", &id)
                .map_err(|_| Error::field(path, "Контрагента не знайдено"))?;
            return Ok(id);
        }
        let src = Self::fields_of(v);
        let name = src
            .text_of("name", crate::meta::NAME_LABEL)?
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(Error::field(
                format!("{path}.name"),
                "Не заповнено найменування контрагента",
            ));
        }
        let key = format!("counterparty:{}", name.to_lowercase());
        if let Some(id) = state.refs.get(&key) {
            return Ok(*id);
        }
        let code = src.text_at(CounterpartyData::F.edrpou)?.trim().to_string();
        if !code.is_empty()
            && let Some(existing) = counterparty_with_code(&ctx.read(), &code)?
        {
            state.refs.insert(key, existing.id);
            return Ok(existing.id);
        }
        let mut data = src.clone();
        data.remove("name");
        // A row whose country of registration is not Ukraine (ПК КС) is a nonresident: form 9-ЗЕЗ
        // takes the country from its card.
        let country = data
            .text_at(CounterpartyData::F.country)?
            .trim()
            .to_uppercase();
        if !country.is_empty() {
            data.insert("country".into(), json!(country));
        }
        let kind_field = CounterpartyData::F.kind;
        // An unknown kind of the row is an error naming the field (the wizard shows it).
        let kind = match data.read(kind_field)? {
            Some(kind) => kind,
            None => {
                // A foreign-currency debt of a party with no Ukrainian code is a nonresident's
                // debt, because a resident has its ЄДРПОУ / РНОКПП; otherwise a nonresident in USD
                // would become «Юридична особа» (our reading, not a norm; Закон № 2473-VIII ст. 1
                // defines residents and nonresidents).
                let nonresident = (!country.is_empty() && country != crate::core_catalogs::UKRAINE)
                    || (code.is_empty() && foreign_currency);
                // A 10-digit РНОКПП belongs to a natural person: a supplier with it is a ФОП (an
                // entrepreneur sells), a buyer is an individual (the students of a training centre
                // are not «ФОП»), unless the row's column «Вид» says otherwise.
                let kind = if nonresident {
                    CounterpartyKind::Nonresident
                } else if code.len() == 10 {
                    match side {
                        Side::Customer => CounterpartyKind::Person,
                        Side::Supplier => CounterpartyKind::Fop,
                    }
                } else {
                    CounterpartyKind::Legal
                };
                data.write(kind_field, kind);
                kind
            }
        };
        if !kind.is_nonresident() && !country.is_empty() {
            // The country is kept for a nonresident only (a resident is in Ukraine).
            data.remove("country");
        }
        let item = ctx
            .save_catalog_item(
                "counterparty",
                CatalogItemInput {
                    name: Some(name.clone()),
                    data: Some(data),
                    ..Default::default()
                },
            )
            .map_err(|e| remap(e, path))?;
        state.forward(path, ctx.catalog_item_warnings(&item)?);
        // Adds the check of the card field ([`crate::requisites::check_notice`]) if the card has
        // not reported it already.
        // The code of a nonresident is given by another country: it is neither a ЄДРПОУ nor a
        // РНОКПП.
        let at = format!("{path}.edrpou");
        if !kind.is_nonresident()
            && let Some(n) =
                crate::requisites::check_notice(crate::meta::FieldCheck::EdrpouOrRnokpp, &code)
            && !state.warnings.iter().any(|w| w.field == at)
        {
            state.notice(n.at(at));
        }
        state.refs.insert(key, item.id);
        state.record("catalog", "counterparty", item.id, &item.name);
        Ok(item.id)
    }

    /// The currency of a row, given as a code (`"USD"`) or an id (the row's «Валюта» field); `None`
    /// if it is hryvnia or absent. The card is read once: its id goes into the rows, its code into
    /// the rate and the name of the contract.
    fn row_currency(
        ctx: &ReadCtx<'_>,
        currency: Option<CurrencyGiven>,
        path: &str,
    ) -> Result<Option<RowCurrency>> {
        let Some(given) = currency else {
            return Ok(None);
        };
        let given = given.as_str();
        let field = format!("{path}.currency");
        let card = if let Ok(id) = Id::parse(given) {
            ctx.catalog_item_of("currency", &id)
                .map_err(|_| Error::field(field.as_str(), "Валюту не знайдено"))?
        } else {
            if given == crate::info::UAH {
                return Ok(None);
            }
            ctx.catalog_by_code("currency", given)?
                .ok_or_else(|| Error::field(field.as_str(), format!("Невідома валюта «{given}»")))?
        };
        if card.code == crate::info::UAH {
            return Ok(None);
        }
        let code = kernel::Currency::parse(&card.code)
            .map_err(|e| Error::field(field.as_str(), e.to_string()))?;
        Ok(Some(RowCurrency { id: card.id, code }))
    }

    /// The item of a row of «Запаси»: an existing card by its id, or a new one named inline. A new
    /// card without a kind takes it from the account of the row (`stock_account`), so that the
    /// account of the card matches the account of its opening balance: 20x gives «Сировина й
    /// матеріали», 26 «Готова продукція», 25 «Напівфабрикат», 22 «МШП», 28 «Товар» (Інструкція
    /// № 291). A row account that differs from the account the core rule gives the kind
    /// (`stock::kind_accounts`: 203 «Паливо», 282 «Товари в торгівлі») becomes the card's «Рахунок
    /// обліку запасу», so later documents credit the account that holds the balance. A row without
    /// an account uses the card's account by the same rule (the wizard keeps no separate table of
    /// accounts).
    fn item(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        v: &Value,
        path: &str,
        stock_account: Option<&str>,
        policy: &crate::info::AccountingPolicy,
    ) -> Result<Id> {
        if let Some(s) = v.as_str() {
            let id = Id::parse(s)
                .map_err(|_| Error::field(path, "Некоректне посилання на номенклатуру"))?;
            ctx.catalog_item_of("item", &id)
                .map_err(|_| Error::field(path, "Номенклатуру не знайдено"))?;
            return Ok(id);
        }
        let src = Self::fields_of(v);
        let name = src
            .text_of("name", crate::meta::NAME_LABEL)?
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(Error::field(
                format!("{path}.name"),
                "Не заповнено найменування номенклатури",
            ));
        }
        let key = format!("item:{}", name.to_lowercase());
        if let Some(id) = state.refs.get(&key) {
            return Ok(*id);
        }
        let mut data = src.clone();
        data.remove("name");
        let account = stock_account.map(str::trim).filter(|a| !a.is_empty());
        let kind = match src.opt_text_at(ItemData::F.kind)? {
            Some(code) => ItemKind::parse(&code),
            None => account.and_then(ItemKind::of_stock_account),
        };
        if let Some(kind) = kind {
            data.insert("kind".into(), json!(kind.code()));
        }
        if let Some(account) = account
            && src.text_at(ItemData::F.stock_account)?.is_empty()
        {
            let of_kind =
                // saturate: an item without a kind is goods (the default of the card)
                crate::stock::kind_accounts(kind.unwrap_or(ItemKind::Goods), policy)?.stock;
            if of_kind.as_ref().is_none_or(|a| a.code() != account) {
                data.insert("stockAccount".into(), json!(account));
            }
        }
        if let Some(unit) = src.opt_text_at(ItemData::F.unit)?
            && Id::parse(&unit).is_err()
        {
            let u = ctx.catalog_by_code("unit", &unit)?.ok_or_else(|| {
                Error::field(
                    format!("{path}.unit"),
                    format!("Невідома одиниця виміру «{unit}»"),
                )
            })?;
            data.insert("unit".into(), json!(u.id));
        }
        let item = ctx
            .save_catalog_item(
                "item",
                CatalogItemInput {
                    name: Some(name),
                    data: Some(data),
                    ..Default::default()
                },
            )
            .map_err(|e| remap(e, path))?;
        state.refs.insert(key, item.id);
        state.record("catalog", "item", item.id, &item.name);
        Ok(item.id)
    }

    /// The warehouse of a «Запаси» row (a production business keeps materials and products in
    /// different warehouses): an id, a new warehouse given by name (created once per name), or, if
    /// blank, the main one of the step «Склад».
    fn warehouse(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        v: Option<&Value>,
        path: &str,
    ) -> Result<Id> {
        use crate::typed::Kind;
        let code = crate::kinds::Warehouse::CODE;
        let name = match v {
            None | Some(Value::Null) => {
                return state
                    .refs
                    .get("warehouse")
                    .copied()
                    .ok_or_else(|| Error::field(path, "Не вказано склад"));
            }
            Some(Value::String(s)) => match Id::parse(s) {
                Ok(id) => {
                    ctx.catalog_item_of(code, &id)
                        .map_err(|_| Error::field(path, "Склад не знайдено"))?;
                    return Ok(id);
                }
                Err(_) => s.trim().to_string(),
            },
            Some(_) => return Err(Error::field(path, "Некоректне посилання на склад")),
        };
        if name.is_empty() {
            return Err(Error::field(path, "Не вказано склад"));
        }
        let key = format!("warehouse:{}", name.to_lowercase());
        if let Some(id) = state.refs.get(&key) {
            return Ok(*id);
        }
        // The main warehouse of the step «Склад» by its name.
        if let Some(main) = state.refs.get("warehouse").copied()
            && ctx.catalog_item_of(code, &main)?.name.to_lowercase() == name.to_lowercase()
        {
            state.refs.insert(key, main);
            return Ok(main);
        }
        let item = ctx
            .save_catalog_item(
                code,
                CatalogItemInput {
                    name: Some(name),
                    ..Default::default()
                },
            )
            .map_err(|e| remap(e, path))?;
        state.refs.insert(key, item.id);
        state.record("catalog", code, item.id, &item.name);
        Ok(item.id)
    }

    fn row(v: Value) -> Row {
        match v {
            Value::Object(m) => m,
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => Row::new(),
        }
    }

    /// The fields of a value of the wizard. A value that is not an object has none: the row then
    /// fails on its first required field.
    fn fields_of(v: &Value) -> Row {
        Self::row(v.clone())
    }

    /// The employee of a salary balance: an id, or `{name, rnokpp, hireDate?, salary?, …}`, from
    /// which a card of the new organization is created once per РНОКПП. The employees of a new
    /// organization cannot exist before it, and the analytics of 661 is kept per employee
    /// (Інструкція № 291 рах. 66), so the row needs the card before the opening document is posted.
    fn employee(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        org: Id,
        v: &Value,
        path: &str,
    ) -> Result<Id> {
        if let Some(s) = v.as_str() {
            let id = Id::parse(s)
                .map_err(|_| Error::field(path, "Некоректне посилання на працівника"))?;
            ctx.catalog_item_of(crate::accounting::people::employee::EMPLOYEE, &id)
                .map_err(|_| Error::field(path, "Працівника не знайдено"))?;
            return Ok(id);
        }
        let src = Self::fields_of(v);
        let name = src
            .text_of("name", crate::meta::NAME_LABEL)?
            .trim()
            .to_string();
        if name.is_empty() {
            return Err(Error::field(
                format!("{path}.name"),
                "Не заповнено ПІБ працівника",
            ));
        }
        let rnokpp = src.text_at(EmployeeData::F.rnokpp)?.trim().to_string();
        let key = format!(
            "employee:{}",
            if rnokpp.is_empty() {
                name.to_lowercase()
            } else {
                rnokpp.clone()
            }
        );
        if let Some(id) = state.refs.get(&key) {
            return Ok(*id);
        }
        let mut data = src.clone();
        data.remove("name");
        data.insert("org".into(), json!(org));
        // The kind of employment is a field of the personnel records (`mod-payroll`, «Вид
        // зайнятості»), not of the core card.
        if data.text_of("employmentType", "Вид зайнятості")?.is_empty() {
            data.insert("employmentType".into(), json!("MAIN"));
        }
        let item = ctx
            .save_catalog_item(
                crate::accounting::people::employee::EMPLOYEE,
                CatalogItemInput {
                    name: Some(name),
                    data: Some(data),
                    ..Default::default()
                },
            )
            .map_err(|e| remap(e, path))?;
        state.refs.insert(key, item.id);
        state.record(
            "catalog",
            crate::accounting::people::employee::EMPLOYEE,
            item.id,
            &item.name,
        );
        Ok(item.id)
    }
}

impl SetupStep for BalancesStep {
    fn code(&self) -> &str {
        "balances"
    }
    fn order(&self) -> u32 {
        60
    }
    fn run(
        &self,
        ctx: &mut WriteCtx<'_>,
        draft: &SetupDraft,
        state: &mut SetupState,
    ) -> Result<()> {
        let org = state.org()?;
        let balances = draft.part("balances");
        let table = |code: &'static str| WizardRow::all(code, balances.and_then(|b| b.get(code)));

        for row in table("cash") {
            Self::cash_row(ctx, draft, state, &row)?;
        }

        let vat_rate = VatRates::on(&ctx.read(), draft.opening)?.standard_percent()?;
        for side in [Side::Customer, Side::Supplier] {
            let settlements = SettlementTable {
                org,
                side,
                opening: draft.opening,
                vat_payer: draft.vat_payer,
                vat_rate,
            };
            for row in table(settlements.code()) {
                Self::settlement_row(ctx, draft, state, &settlements, &row)?;
            }
        }

        Self::stock_rows(ctx, draft, state, org, &table("stock"))?;
        for row in table("payroll") {
            Self::payroll_row(ctx, state, org, &row)?;
        }
        Self::account_rows(ctx, state, table("accounts"))
    }
}

/// One row of a table of the wizard's «Залишки».
struct WizardRow {
    /// The code of its table (`cash`).
    table: &'static str,
    fields: Row,
    /// Its place in the draft: `draft.balances.cash[0]`.
    path: String,
    index: usize,
}

impl WizardRow {
    /// The rows of the table `code`, without those where nothing is entered.
    fn all(code: &'static str, table: Option<&Value>) -> Vec<WizardRow> {
        rows(table)
            .iter()
            .enumerate()
            .map(|(index, row)| WizardRow {
                table: code,
                fields: BalancesStep::fields_of(row),
                path: format!("draft.balances.{code}[{index}]"),
                index,
            })
            .filter(|row| !blank_balance(code, &row.fields))
            .collect()
    }

    /// The row `row` of the opening document made of this one; `fields` are the fields that the
    /// document names otherwise (`(document, draft)`).
    fn opening(&self, row: Row, fields: &'static [(&'static str, &'static str)]) -> OpeningRow {
        OpeningRow {
            row,
            from: DraftPlace {
                path: self.path.clone(),
                label: match balance_table_label(self.table) {
                    Some(label) => format!("{label}, рядок {}", self.number()),
                    None => format!("рядок {}", self.number()),
                },
                fields,
            },
        }
    }

    /// The number of the row as the accountant counts it.
    fn number(&self) -> usize {
        self.index + 1
    }

    /// The path of a field of the row.
    fn at(&self, field: &str) -> String {
        format!("{}.{field}", self.path)
    }

    /// A value that is a reference or a new card (`null` if the row has none: the card reports the
    /// blank name).
    fn value(&self, field: &str) -> &Value {
        match self.fields.get(field) {
            Some(v) => v,
            None => &Value::Null,
        }
    }
}

impl BalancesStep {
    /// «Гроші»: Дт 301/311/312 Кт 00, register `cash`.
    fn cash_row(
        ctx: &mut WriteCtx<'_>,
        draft: &SetupDraft,
        state: &mut SetupState,
        given: &WizardRow,
    ) -> Result<()> {
        let f = CashBalance::F;
        let fields = &given.fields;
        let currency_code = fields.read(f.currency)?;
        let currency = Self::row_currency(&ctx.read(), currency_code.clone(), &given.path)?;
        // The amount in the currency of the row (only a currency row has one).
        let cur_amount = match currency {
            Some(c) => cur_in(fields, f.cur_amount, c.code)?,
            None => None,
        };
        let mut amount = fields.read(f.amount)?;
        let kind = fields.read(f.kind)?;
        if let (None, Some(c)) = (amount, cur_amount.filter(|c| !c.amount().is_zero())) {
            let field = given.at("amount");
            let (uah, note) = uah_of(ctx, c, draft.opening, &field)?;
            state.derive(field, uah, note);
            amount = Some(uah);
        }

        let mut row = Self::row(json!({
            // saturate: the opening document rejects a row without a kind or an amount
            "kind": kind.map_or("", CashHolder::code), "amount": amount.unwrap_or(Amount::ZERO),
        }));
        if let Some(cur) = currency {
            row.insert("currency".into(), json!(cur.id));
            row.insert(
                "curAmount".into(),
                // saturate: the opening document rejects a currency row without its amount
                json!(cur_amount.map_or(Amount::ZERO, CurAmount::amount)),
            );
        }
        if kind == Some(CashHolder::Bank) {
            let holder = Self::bank_of(state, given, currency_code.as_ref())?;
            row.insert("bankAccount".into(), json!(holder));
        } else {
            let holder = match fields.read(f.cash_desk)? {
                Some(desk) => desk.id(),
                None => *state.refs.get("cashDesk").ok_or_else(|| {
                    Error::field(given.at("cashDesk"), "Не створено касу для залишку готівки")
                })?,
            };
            row.insert("cashDesk".into(), json!(holder));
        }
        if let Some(account) = fields.read(f.account)? {
            row.insert("account".into(), json!(account));
        }
        // No money: the account and its holder are created, and there is nothing to enter.
        if amount.is_none_or(|a| a.is_zero()) && cur_amount.is_none_or(|c| c.amount().is_zero()) {
            return Ok(());
        }
        state.opening.cash.push(given.opening(row, &[]));
        Ok(())
    }

    /// The bank account of a money row: its number among those of the step «Реквізити», its id, its
    /// IBAN, or, if the row is blank, the only one.
    fn bank_of(
        state: &SetupState,
        given: &WizardRow,
        currency: Option<&CurrencyGiven>,
    ) -> Result<Id> {
        let refs = &state.refs;
        let holder = match given.fields.get("bankAccount") {
            Some(Value::Number(n)) => n
                .as_u64()
                .and_then(|n| refs.get(&format!("bank#{n}")).copied()),
            Some(Value::String(s)) => match Id::parse(s) {
                Ok(id) => Some(id),
                // A bank account is the pair (IBAN, currency): the row's currency picks the account
                // of a multi-currency IBAN.
                Err(_) => {
                    let iban = kernel::requisites::normalize_iban(s);
                    let code = currency.map_or_else(
                        || crate::info::UAH.to_string(),
                        |c| c.as_str().trim().to_uppercase(),
                    );
                    refs.get(&format!("bank:{iban}:{code}"))
                        .or_else(|| refs.get(&format!("bank:{iban}")))
                        .copied()
                }
            },
            _ if refs.contains_key("bank#1") => None,
            _ => refs.get("bank#0").copied(),
        };
        holder.ok_or_else(|| {
            Error::field(
                given.at("bankAccount"),
                format!(
                    "Гроші, рядок {}: не знайдено банківський рахунок — вкажіть його IBAN з кроку «Реквізити»",
                    given.number()
                ),
            )
        })
    }

    /// «Запаси»: Дт 20x/22/25/26/28x Кт 00 by the account rule of the items, register `stock` (the
    /// batch is the opening balances document).
    fn stock_rows(
        ctx: &mut WriteCtx<'_>,
        draft: &SetupDraft,
        state: &mut SetupState,
        org: Id,
        table: &[WizardRow],
    ) -> Result<()> {
        if table.is_empty() {
            return Ok(());
        }
        let policy = PolicyReadExt::policy(&ctx.read(), &org, draft.opening)?;
        let f = StockBalance::F;
        for given in table {
            let account = given.fields.read(f.account)?;
            let item = Self::item(
                ctx,
                state,
                given.value("item"),
                &given.at("item"),
                account.as_deref(),
                &policy,
            )?;
            let warehouse = Self::warehouse(
                ctx,
                state,
                given.fields.get("warehouse"),
                &given.at("warehouse"),
            )?;
            // saturate: a row without a quantity has none (the check of the draft names it)
            let qty = given.fields.read(f.qty)?.unwrap_or(Qty::ZERO);
            // saturate: a row without an amount has none (the check of the draft names it)
            let amount = given.fields.read(f.amount)?.unwrap_or(Amount::ZERO);
            // No stock: the card of the item is created, and there is nothing to enter.
            if qty.is_zero() && amount.is_zero() {
                continue;
            }
            let mut row = Self::row(json!({
                "warehouse": warehouse, "item": item, "qty": qty, "amount": amount,
            }));
            if let Some(account) = account {
                row.insert("account".into(), json!(account));
            }
            state.opening.stock.push(given.opening(row, &[]));
        }
        Ok(())
    }

    /// «Зарплата»: Кт 661 (or another account 66) by employee, whose card is created here
    /// (Інструкція № 291 рах. 66: analytical accounting for each employee).
    fn payroll_row(
        ctx: &mut WriteCtx<'_>,
        state: &mut SetupState,
        org: Id,
        given: &WizardRow,
    ) -> Result<()> {
        let f = PayrollBalance::F;
        let employee = Self::employee(
            ctx,
            state,
            org,
            given.value("employee"),
            &given.at("employee"),
        )?;
        // No debt: the card of the employee is created, and there is nothing to enter.
        let Some(amount) = given.fields.read(f.amount)?.filter(|a| !a.is_zero()) else {
            return Ok(());
        };
        let account = given
            .fields
            .read(f.account)?
            .unwrap_or_else(|| acc::WAGES.code().to_string());
        // A salary debt is a credit balance; a negative amount is an overpayment (debit).
        let (side, value) = if amount.is_negative() {
            ("dr", -amount)
        } else {
            ("cr", amount)
        };
        let row = Self::row(json!({
            "account": account, side: value, "sub1": employee,
        }));
        state.opening.accounts.push(given.opening(
            row,
            &[("dr", "amount"), ("cr", "amount"), ("sub1", "employee")],
        ));
        Ok(())
    }

    /// Capital, taxes and other accounts. An account whose balance a module keeps split by its own
    /// analytics (471: vacation pay and ЄСВ) gets the module's rows
    /// (`SetupStep::opening_account_rows`).
    fn account_rows(
        ctx: &WriteCtx<'_>,
        state: &mut SetupState,
        table: Vec<WizardRow>,
    ) -> Result<()> {
        let steps = ctx.app().setup_steps().to_vec();
        let f = AccountBalance::F;
        let none = |a: Option<Amount>| a.is_none_or(|a| a.is_zero());
        'rows: for given in table {
            for step in &steps {
                if let Some(parts) =
                    step.opening_account_rows(&ctx.read(), &given.fields, &given.path)?
                {
                    let parts = parts.into_iter().map(|row| given.opening(row, &[]));
                    state.opening.accounts.extend(parts);
                    continue 'rows;
                }
            }
            // A balance of zero: there is nothing to enter.
            if none(given.fields.read(f.dr)?) && none(given.fields.read(f.cr)?) {
                continue;
            }
            let mut row = given.fields.clone();
            row.retain(|field, _| ACCOUNT_ROW_FIELDS.contains(&field.as_str()));
            state.opening.accounts.push(given.opening(row, &[]));
        }
        Ok(())
    }
}

/// The fields of «Залишки по рахунках» that a row of the wizard may set.
const ACCOUNT_ROW_FIELDS: [&str; 9] = [
    "account",
    "dr",
    "cr",
    "sub1",
    "sub2",
    "sub3",
    "qty",
    "currency",
    "curAmount",
];

/// Converts an amount in a currency to hryvnias at the НБУ rate on `on` (НП(С)БО 21 п. 7 «а»: a
/// monetary item at the date of the balance sheet is measured at the rate of that date, here the
/// money and debts of the opening balances). This is the only place where the wizard converts a
/// currency into hryvnias. If there is no rate on that date, the field `field` is rejected (the
/// accountant may enter the hryvnias instead); any other error is passed through as it is.
fn uah_of(
    ctx: &WriteCtx<'_>,
    cur: CurAmount,
    on: chrono::NaiveDate,
    field: &str,
) -> Result<(Amount, String)> {
    let currency = cur.currency();
    let code = currency.as_str();
    let refused = |e: Error| {
        if let Error::Business(m) = e {
            Error::field(field, m)
        } else {
            e
        }
    };
    let rate = ctx.rate(code, on).map_err(refused)?;
    let uah = ctx.to_uah(code, cur.amount(), on).map_err(refused)?;
    Ok((
        uah,
        format!(
            "за курсом НБУ {} грн за 1 {code} на {}",
            rate.to_string().replace('.', ","),
            kernel::format_date_ua(on)
        ),
    ))
}
