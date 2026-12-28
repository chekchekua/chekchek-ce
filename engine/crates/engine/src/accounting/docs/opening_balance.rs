//! `opening_balance` — Введення залишків.
//!
//! The document is a struct: the tabs «Залишки по рахунках» ([`AccountLine`]), «Товари»
//! ([`StockLine`]), «Розрахунки з контрагентами» ([`SettlementLine`]) and «Грошові кошти»
//! ([`CashLine`]) are [`OpeningBalanceTables`]; the metadata of the form is generated from them.
//! The tabs that modules add for their registers ([`super::opening_contributor`]) are separate
//! table parts, which their contributors read as rows of «Залишки по рахунках».

use crate::InteractiveReads;
use kernel::{Amount, CurAmount, Qty};
use serde_json::json;

use super::opening_contributor::account_rows;
use super::{OPENING_ACCOUNT, STOCK_ACCOUNT_TEXT, leaf, path, row_msg};
use crate::accounting::cash::HolderKind;
use crate::accounting::settlements::Side as DebtSide;
use crate::analytics::Analytics;
use crate::core_catalogs::{PURCHASE_CONTRACTS, SALE_CONTRACTS, STOCK_ITEM_KINDS};
use crate::document::{DocChecks, Document, DocumentType, MovementSet, Phase};
use crate::error::{Error, FieldError, Result};
use crate::fields::Row;
use crate::kinds::{BankAccount, CashDesk, Contract, Counterparty, Currency, Item, Warehouse};
use crate::meta::{ChoiceParam, DocumentTypeMeta, FieldMeta, PartyMeta, PartyRole};
use crate::notice::{EngineRecordNotice, Notice};
use crate::posting::PostingCtx;
use crate::posting::PostingReads;
use crate::register_side::{
    Place, RegisterAccounts, RowProblem, Side, SideFields, fill_contract, row_subs, side_problems,
};
use crate::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldId,
    FieldSet, Kind, NoFields, Ref, SubcontoValue, TableId, TableSet, TypedRow,
};

mod checks;
pub(super) mod currency;
mod posting;

crate::document_kind!(
    /// «Введення залишків».
    pub OpeningBalance = super::opening_contributor::OPENING_BALANCE
);
crate::typed_document!(
    OpeningBalance => header = NoFields, tables = OpeningBalanceTables, totals = OpeningBalanceTotals
);

/// A row of «Залишки по рахунках»: an account with its subconto and its balance. The rows of the
/// module tabs have the same shape once their contributor reads them
/// (`OpeningContributor::account_row`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AccountLine {
    #[field(label = "Рахунок", choice(leaf()))]
    pub account: Account,
    #[field(label = "Аналітика 1", ctor = subconto(Self::F.account, 1))]
    pub sub1: Option<SubcontoValue>,
    #[field(label = "Аналітика 2", ctor = subconto(Self::F.account, 2))]
    pub sub2: Option<SubcontoValue>,
    #[field(label = "Аналітика 3", ctor = subconto(Self::F.account, 3))]
    pub sub3: Option<SubcontoValue>,
    #[field(label = "Сальдо Дт", default)]
    pub dr: Amount,
    #[field(label = "Сальдо Кт", default)]
    pub cr: Amount,
    #[field(label = "Кількість")]
    pub qty: Option<Qty>,
    #[field(
        label = "Валюта",
        derived(
            "opening.analyticsCurrency",
            &["account", "sub1", "sub2", "sub3", "curAmount"]
        )
    )]
    pub currency: Option<Ref<Currency>>,
    /// The balance in the currency of the row ([`AccountLine::currency`]).
    #[field(label = "Сума у валюті", currency_of = Self::F.currency)]
    pub cur_amount: Option<CurAmount>,
    /// The «Аналітика» block of the row: the work in progress on 23 by cost objects as of the date
    /// the books start (НП(С)БО 9 п. 6), and values of the organization's types where its rules
    /// allow them.
    #[field(label = "Аналітика", analytics_of(Self::F.account))]
    pub analytics: Option<Analytics>,
}

/// The prefix of the subconto fields of «Залишки по рахунках» (`sub1…3`: the platform names the
/// field of a problem of a side by it, `SideFields::prefix`).
const SUB_PREFIX: &str = "sub";

impl AccountLineDraft {
    /// The account (`""` if blank).
    fn account_code(&self) -> &str {
        // saturate: a row without an account has a blank code (the row check rejects it)
        self.account.as_ref().map_or("", Account::code)
    }

    /// The subconto, as stored.
    fn subs(&self) -> [Option<String>; 3] {
        [&self.sub1, &self.sub2, &self.sub3].map(|v| v.as_ref().map(SubcontoValue::text))
    }
}

/// A row of «Товари».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct StockLine {
    #[field(label = "Склад")]
    pub warehouse: Ref<Warehouse>,
    #[field(
        label = "Номенклатура",
        choice(ChoiceParam::values("kind", STOCK_ITEM_KINDS).message(
            "Поле «{field}»: «{value}» — послуга, залишки вводяться лише для запасів",
        ))
    )]
    pub item: Ref<Item>,
    #[field(label = "Кількість", meta = balance_qty)]
    pub qty: Qty,
    #[field(label = "Сума", meta = balance_amount)]
    pub amount: Amount,
    /// Inventory is kept on quantitative sub-accounts (Інструкція № 291). A blank account takes the
    /// stock account of the item by the rule of the core (`stock::item_accounts`: its kind or its
    /// own account), filled in by `fill`; otherwise a «typical» 281 would stand in every row before
    /// the item is chosen, and materials and products would be posted to 281.
    #[field(
        label = "Рахунок",
        choice(ChoiceParam::value("$leaf", json!(true)).message(STOCK_ACCOUNT_TEXT)),
        choice(ChoiceParam::value("$quantitative", json!(true)).message(STOCK_ACCOUNT_TEXT)),
        fill_from(Self::F.item, "stockAccount")
    )]
    pub account: Option<Account>,
}

/// What a row of balances with no amount asks for: a blank amount is not «no balance», which is
/// entered as 0 (such a row posts nothing).
pub const BLANK_BALANCE: &str = "вкажіть суму або 0, якщо залишку немає";

/// [`BLANK_BALANCE`] of a row of the stock.
pub const BLANK_STOCK: &str = "вкажіть кількість і суму або 0, якщо залишку немає";

/// The amount of a balance: left blank, it asks for 0 where there is no balance.
fn balance_amount(f: FieldMeta) -> FieldMeta {
    f.when_blank(BLANK_BALANCE)
}

/// The quantity of a balance: left blank, it asks for 0 where there is no stock.
fn balance_qty(f: FieldMeta) -> FieldMeta {
    f.when_blank("вкажіть кількість або 0, якщо залишку немає")
}

/// Whether there is no balance in `amount` (blank or zero).
fn none(amount: Option<Amount>) -> bool {
    amount.is_none_or(|a| a.is_zero())
}

impl AccountLineDraft {
    /// Whether the row has no balance: nothing to post.
    fn is_zero(&self) -> bool {
        none(self.dr)
            && none(self.cr)
            && none(self.cur_amount.map(CurAmount::amount))
            && self.qty.is_none_or(|q| q.is_zero())
    }
}

impl StockLineDraft {
    /// Whether the row has no stock: nothing to post.
    fn is_zero(&self) -> bool {
        none(self.amount) && self.qty.is_none_or(|q| q.is_zero())
    }
}

impl SettlementLineDraft {
    /// Whether the row has neither a debt nor an advance: nothing to post.
    fn is_zero(&self) -> bool {
        none(self.amount) && none(self.vat_amount) && none(self.cur_amount.map(CurAmount::amount))
    }
}

impl CashLineDraft {
    /// Whether the row has no money: nothing to post.
    fn is_zero(&self) -> bool {
        none(self.amount) && none(self.cur_amount.map(CurAmount::amount))
    }
}

/// The side of a settlement balance: whether the counterparty is our customer (it owes us, 36x;
/// advances received, 681) or our supplier (we owe it, 63x; advances issued, 371). These are the
/// codes of the `side` dimension of `settlements` ([`DebtSide`]).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpeningSide {
    #[value(code = "CUSTOMER", label = "Покупець")]
    Customer,
    #[value(code = "SUPPLIER", label = "Постачальник")]
    Supplier,
}

impl OpeningSide {
    /// The side of the register `settlements`.
    pub fn side(self) -> DebtSide {
        match self {
            OpeningSide::Customer => DebtSide::Customer,
            OpeningSide::Supplier => DebtSide::Supplier,
        }
    }
}

/// The counterparty of a settlement row: the deal party, the buyer of a customer row, the
/// supplier of a supplier row.
fn settlement_party(f: FieldMeta) -> FieldMeta {
    f.party(
        PartyMeta::by_row_field(SettlementLine::F.side.name())
            .on(OpeningSide::Customer.code(), PartyRole::BUYER)
            .on(OpeningSide::Supplier.code(), PartyRole::SUPPLIER)
            .settles(),
    )
}

/// A row of «Розрахунки з контрагентами».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SettlementLine {
    /// The deal party of the row: the buyer or the supplier by the side of the row
    /// (`PartyMeta::by_row_field`).
    #[field(
        label = "Контрагент",
        fill_from(Self::F.contract, "counterparty"),
        meta = settlement_party
    )]
    pub counterparty: Ref<Counterparty>,
    /// Договір — між сторонами (ЦКУ ст. 626): контрагент рядка, вид за стороною. Derived: the
    /// «Основний договір» of the counterparty on the side of the row until the accountant chooses
    /// another; never «the only contract» of the counterparty.
    #[field(
        label = "Договір",
        derived(
            crate::accounting::settlements::main_contract::MAIN_CONTRACT_OF_SIDE,
            &["counterparty", "side"]
        ),
        choice(
            ChoiceParam::field("counterparty", Self::F.counterparty.name())
                .message("Договір укладено з іншим контрагентом")
        ),
        choice(ChoiceParam::map(
            "kind",
            Self::F.side.name(),
            &[
                (OpeningSide::Customer.code(), SALE_CONTRACTS),
                (OpeningSide::Supplier.code(), PURCHASE_CONTRACTS),
            ],
        ))
    )]
    pub contract: Option<Ref<Contract>>,
    #[field(label = "Сторона")]
    pub side: OpeningSide,
    /// Positive for a debt, negative for an advance.
    #[field(
        label = "Сума, грн",
        hint = "Додатна — борг (нам винні / ми винні), від'ємна — аванс",
        meta = balance_amount
    )]
    pub amount: Amount,
    #[field(label = "ПДВ", default)]
    pub vat_amount: Amount,
    /// The day of the document of the settlements (the shipment, the act, the payment of an
    /// advance). Together with [`SettlementLine::due_date`] it gives the age of the debt
    /// (`settlements::opening_debts`): the day of the balances is not the day the debt arose.
    #[field(
        label = "Дата виникнення",
        hint = "Дата накладної чи акта, за яким виник борг, або оплати авансу. Від неї рахується строк оплати за договором і строк непогашення для резерву сумнівних боргів. Кілька неоплачених документів за договором — кілька рядків"
    )]
    pub arose_on: Option<kernel::Date>,
    /// The day a debt had to be paid by (ЦКУ ст. 530 ч. 1). An entered date is a date, not a term
    /// of days, so it is not moved from a day off (ст. 252, 254 ч. 5). An advance has none: the
    /// other side owes a supply.
    #[field(
        label = "Оплатити до",
        hint = "Лише для боргу: від цієї дати рахуються прострочення й позовна давність. Порожньо — дата виникнення і строк оплати договору. Введена дата з вихідного не переноситься (ЦК ст. 252, 254); якщо договір дає строк у днях, вкажіть його в картці договору"
    )]
    pub due_date: Option<kernel::Date>,
    /// The tax invoice on an advance received before the start of accounting, drawn up in the
    /// previous program (п. 187.1 «а», 201.1 ПКУ): its rate, date and number. A shipment that takes
    /// the advance at another rate needs a calculation of adjustment with the code 104 to it
    /// (п. 192.1 ПКУ; Порядок № 1307 п. 21, 23), which the program draws up from these details.
    /// Only an advance of a buyer (a negative amount of the side «Покупець»).
    #[field(
        label = "Ставка ПДВ авансу",
        hint = "Аванс покупця: ставка ПН на аванс, складеної в попередній програмі (20, 7, 14, «Звільнено» …). Порожньо — програма визначить 20 / 14 / 7 % за сумою ПДВ"
    )]
    pub advance_vat_rate: Option<crate::vat::VatRate>,
    #[field(
        label = "Номер ПН на аванс",
        hint = "Аванс покупця: порядковий номер ПН на аванс у ЄРПН (попередня програма) — для розрахунку коригування до неї"
    )]
    pub advance_invoice_number: Option<String>,
    #[field(
        label = "Дата ПН на аванс",
        hint = "Аванс покупця: дата складання ПН на аванс (попередня програма)"
    )]
    pub advance_invoice_date: Option<kernel::Date>,
    /// The columns of the row of that tax invoice that the adjustment takes out with «−» (Порядок
    /// № 1307 п. 23: «у кожній графі»): its number (1 by default), columns 2–7.
    #[field(
        label = "№ рядка ПН на аванс",
        plain,
        hint = "Аванс покупця: номер рядка ПН на аванс, що коригуватиметься (порожньо — 1)"
    )]
    pub advance_invoice_line: Option<i64>,
    #[field(
        label = "Опис рядка ПН на аванс",
        hint = "Аванс покупця: графа 2 ПН на аванс (опис попередньої оплати)"
    )]
    pub advance_invoice_description: Option<String>,
    #[field(
        label = "Код УКТ ЗЕД / ДКПП рядка ПН на аванс",
        hint = "Аванс покупця: код товару чи послуги в рядку ПН на аванс"
    )]
    pub advance_invoice_uktzed: Option<String>,
    #[field(label = "Одиниця рядка ПН на аванс")]
    pub advance_invoice_unit: Option<Ref<crate::core_catalogs::Unit>>,
    #[field(label = "Кількість у рядку ПН на аванс")]
    pub advance_invoice_qty: Option<Qty>,
    #[field(label = "Ціна без ПДВ у рядку ПН на аванс")]
    pub advance_invoice_price: Option<kernel::Price>,
    /// The currency of the settlements is that of the contract: the choice of the contract
    /// fills it, another one is refused by `validate`.
    #[field(label = "Валюта", fill_from(Self::F.contract, "currency"))]
    pub currency: Option<Ref<Currency>>,
    #[field(label = "Сума у валюті", currency_of = Self::F.currency)]
    pub cur_amount: Option<CurAmount>,
    #[field(
        label = "Рахунок",
        hint = "Порожньо — 361/362/681 або 631/632/371",
        choice(leaf())
    )]
    pub account: Option<Account>,
}

/// The kind of a money row: a bank account or a cash desk (the dimension `kind` of `cash`,
/// [`HolderKind`]).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CashKind {
    #[value(code = "BANK", label = "Банківський рахунок")]
    Bank,
    #[value(code = "CASH", label = "Каса")]
    Cash,
}

impl CashKind {
    pub fn holder(self) -> HolderKind {
        match self {
            CashKind::Bank => HolderKind::Bank,
            CashKind::Cash => HolderKind::Cash,
        }
    }
}

/// A row of «Грошові кошти».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CashLine {
    #[field(label = "Вид")]
    pub kind: CashKind,
    #[field(label = "Банківський рахунок")]
    pub bank_account: Option<Ref<BankAccount>>,
    #[field(label = "Каса")]
    pub cash_desk: Option<Ref<CashDesk>>,
    /// The currency of the holder: another one is refused.
    #[field(
        label = "Валюта",
        hint = "З картки банківського рахунку чи каси",
        derived("opening.holderCurrency", &["kind", "bankAccount", "cashDesk"])
    )]
    pub currency: Option<Ref<Currency>>,
    #[field(label = "Сума, грн", meta = balance_amount)]
    pub amount: Amount,
    #[field(label = "Сума у валюті", currency_of = Self::F.currency)]
    pub cur_amount: Option<CurAmount>,
    #[field(
        label = "Рахунок",
        hint = "Порожньо — 311/312 або 301/302",
        choice(leaf())
    )]
    pub account: Option<Account>,
}

/// The table parts of «Введення залишків» (the tabs of the modules follow them,
/// `opening_contributor::add_tabs`).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct OpeningBalanceTables {
    #[table(label = "Залишки на рахунках")]
    pub accounts: Vec<AccountLine>,
    #[table(label = "Товари")]
    pub stock: Vec<StockLine>,
    #[table(label = "Розрахунки з контрагентами")]
    pub settlements: Vec<SettlementLine>,
    #[table(label = "Грошові кошти")]
    pub cash: Vec<CashLine>,
}

/// The totals of «Введення залишків»: the turnovers of 00 (informative, `recalc`) and the
/// turnover of the document (`total`, the larger of them).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct OpeningBalanceTotals {
    #[field(no_meta)]
    pub dr: Option<Amount>,
    #[field(no_meta)]
    pub cr: Option<Amount>,
    #[field(no_meta)]
    pub difference: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

const ACCOUNTS: TableId<AccountLine, OpeningBalanceTables> = OpeningBalanceTables::F.accounts;
const STOCK: TableId<StockLine, OpeningBalanceTables> = OpeningBalanceTables::F.stock;
const SETTLEMENTS: TableId<SettlementLine, OpeningBalanceTables> =
    OpeningBalanceTables::F.settlements;
const CASH: TableId<CashLine, OpeningBalanceTables> = OpeningBalanceTables::F.cash;

impl SettlementLineDraft {
    /// The contract, as an identifier.
    fn contract_id(&self) -> Option<kernel::Id> {
        self.contract.map(|c| c.id())
    }

    /// The currency code of the settlement: the currency of its contract (a contract without a
    /// currency is in hryvnias; the register reads `curAmount` in it, `settlements::register`), or
    /// the currency of the row if there is no contract.
    fn currency_code(&self, ctx: &dyn crate::posting::BoundedReads) -> Result<String> {
        match self.contract_id() {
            Some(contract) => crate::accounting::fx::contract_currency(ctx, &contract),
            None => crate::accounting::fx::currency_code(ctx, self.currency.map(|c| c.id())),
        }
    }

    /// The problems with the currency of the row (`(field, text)`): the currency of the row is that
    /// of its contract, a currency row has its amount in the currency with the same sign, and a
    /// hryvnia row has no currency amount that differs from the hryvnia one (Закон № 996-XIV ст. 9
    /// ч. 3; НП(С)БО 21 п. 5, 7 «а», 8 for the same rule of the money holders).
    fn currency_problems(&self, ctx: &dyn PostingReads) -> Result<Vec<(&'static str, String)>> {
        let f = SettlementLine::F;
        let mut out = Vec::new();
        // saturate: a blank row amount counts as zero (the row check rejects it)
        let amount = self.amount.unwrap_or(Amount::ZERO);
        // The number in the currency of the row (`currency_of`).
        // saturate: a blank row currency amount counts as zero (the row check names a currency
        // without one)
        let cur = self.cur_amount.map_or(Amount::ZERO, CurAmount::amount);
        let row_currency = match self.currency {
            Some(c) => Some(crate::accounting::fx::currency_code(ctx, Some(c.id()))?),
            None => None,
        };
        let contract = match self.contract_id() {
            Some(id) => ctx.catalog_item_opt(&id)?,
            None => None,
        };
        let currency = match &contract {
            Some(c) => {
                let code = crate::accounting::fx::currency_of(ctx, c)?;
                if let Some(r) = &row_currency
                    && *r != code
                {
                    out.push((
                        f.currency.name(),
                        format!(
                            "валюта рядка {r} не збігається з валютою договору «{}» ({code})",
                            c.name
                        ),
                    ));
                }
                code
            }
            None => row_currency.unwrap_or_else(|| crate::info::UAH.to_string()),
        };
        if currency != crate::info::UAH {
            if contract.is_none() {
                out.push((
                    f.contract.name(),
                    format!(
                        "розрахунки у валюті {currency} ведуться за договором: вкажіть договір у цій валюті"
                    ),
                ));
            }
            if cur.is_zero() && !amount.is_zero() {
                out.push((f.cur_amount.name(), "вкажіть суму у валюті".to_string()));
            } else if !cur.is_zero() && cur.is_negative() != amount.is_negative() {
                out.push((
                    f.cur_amount.name(),
                    "сума у валюті має той самий знак, що й сума в гривні: додатна — борг, від'ємна — аванс"
                        .to_string(),
                ));
            }
        } else if !cur.is_zero() && cur.abs() != amount.abs() {
            out.push((
                f.cur_amount.name(),
                match &contract {
                    Some(c) => {
                        format!("договір «{}» — у гривні, суму у валюті не вказують", c.name)
                    }
                    None => "розрахунки в гривні: суму у валюті не вказують".to_string(),
                },
            ));
        }
        Ok(out)
    }
}

/// Whether nothing is entered in a row (the «0» of a new row is not entered).
fn blank_row(row: &Row) -> bool {
    row.iter().all(|(name, value)| match value {
        serde_json::Value::Null => true,
        serde_json::Value::String(s) => {
            let s = s.trim();
            let amount = [AccountLine::F.dr.name(), AccountLine::F.cr.name()];
            s.is_empty()
                || (amount.contains(&name.as_str())
                    && s.parse::<Amount>().is_ok_and(|a| a.is_zero()))
        }
        serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::Array(_)
        | serde_json::Value::Object(_) => false,
    })
}

/// The tables of the document read as a draft, a malformed value an error (as the getters read
/// them, `?`).
fn tables(ctx: &dyn engine::BoundedReads, doc: &Document) -> Result<OpeningBalanceTablesDraft> {
    OpeningBalanceTables::read_draft_in(
        &doc.tables,
        &crate::typed::Currencies::of(ctx).with_header(&doc.header),
    )
    .strict()
}

/// Введення залишків: GL balances through account `00`, plus stock (with batches),
/// settlements (with their first-event VAT state, see [`opening_vat_event`]) and cash register
/// balances.
pub struct OpeningBalanceType;

/// The rows of «Товари» whose account is not the stock account of their item by the rule of the
/// core (`stock::item_accounts`: the kind of the card or its own account). This is a warning, not
/// an error: the accountant may knowingly keep a balance on another account.
fn stock_account_problems(
    ctx: &dyn crate::posting::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let mut rule: Option<crate::stock::StockAccounts> = None;
    let line = StockLine::F;
    for (i, row) in doc.rows(STOCK.name()).iter().enumerate() {
        // Row validation reports a malformed value.
        let (Ok(Some(account)), Ok(Some(item))) = (row.read(line.account), row.read(line.item))
        else {
            continue;
        };
        let rule = match &rule {
            Some(r) => r,
            None => rule.insert(crate::stock::StockAccounts::new(
                crate::accounting::policy::PolicyReadExt::policy(ctx, &doc.org, doc.date)?,
            )),
        };
        let expected = rule.of(ctx, &item.id())?;
        if expected.code() != account.code() {
            // Row validation reports a missing card.
            let Some(card) = ctx.catalog_item_opt(&item.id())? else {
                continue;
            };
            let name = card.name;
            out.push(Notice::on(
                EngineRecordNotice::OpeningStockAccountDiffers,
                FieldError::new(
                    format!("{}[{i}].{}", STOCK.name(), line.account.name()),
                    format!(
                        "Товари, рядок {}: рахунок {}, а за карткою «{name}» (вид або рахунок обліку) — {}",
                        i + 1,
                        account.code(),
                        expected.code()
                    ),
                ),
            ));
        }
    }
    Ok(out)
}

/// The debts of «Розрахунки з контрагентами» without either date: their age is counted from the day
/// of the balances (`settlements::opening_debts`), so a debt overdue before the start of accounting
/// looks younger than it is. The books of the previous program may not have the dates, so this is a
/// warning, one for the table. An advance is not overdue by a date of payment.
fn undated_debts(doc: &Document) -> Result<Option<Notice>> {
    let f = SettlementLine::F;
    let mut undated = Vec::new();
    for (i, row) in doc.rows(SETTLEMENTS.name()).iter().enumerate() {
        // Row validation reports a malformed value.
        let (Ok(Some(amount)), Ok(None), Ok(None)) = (
            row.read(f.amount),
            row.read(f.arose_on),
            row.read(f.due_date),
        ) else {
            continue;
        };
        if amount.is_positive() {
            undated.push(i);
        }
    }

    let Some(first) = undated.first() else {
        return Ok(None);
    };
    let rows: Vec<String> = undated.iter().map(|i| (i + 1).to_string()).collect();
    let which = if rows.len() == 1 {
        "рядок"
    } else {
        "рядки"
    };
    Ok(Some(Notice::on(
        EngineRecordNotice::OpeningDebtWithoutDate,
        FieldError::new(
            path(SETTLEMENTS.name(), *first, f.arose_on.name()),
            format!(
                "Розрахунки з контрагентами, {which} {}: не вказано дату боргу — прострочення, позовна давність і резерв сумнівних боргів рахуватимуться від дати залишків",
                rows.join(", ")
            ),
        ),
    )))
}

/// «Не заповнено поле «…»» of a field of a row (the text of `Fields::req_id`).
fn required(field: &str, label: &str) -> Error {
    Error::field(field, format!("Не заповнено поле «{label}»"))
}

impl OpeningBalanceType {
    /// Problems with rows of «Залишки по рахунках» on accounts that a shared register keeps
    /// ([`side_problems`]).
    fn account_row_problems(
        &self,
        ctx: &dyn crate::posting::BoundedReads,
        doc: &Document,
    ) -> Result<Vec<RowProblem>> {
        let accounts = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
        let mut out = Vec::new();
        for r in account_rows(ctx, doc)? {
            let (row, i) = (&r.row, r.index);
            // saturate(input): `account_row_problems` reads the input of a form, a card or a draft
            // before it is saved; the generic save check names a malformed field
            let line = AccountLine::read_draft_in(row, &crate::typed::Currencies::of(ctx)).value;
            // A row without a balance posts nothing, so its analytics are not asked for.
            if line.is_zero() {
                continue;
            }
            let subs = line.subs();
            // saturate: a blank row debit or credit counts as zero (a row has one of them)
            let net = line.dr.unwrap_or(Amount::ZERO) - line.cr.unwrap_or(Amount::ZERO);
            let side = Side {
                account: line.account_code(),
                subs: &subs,
                row: Some(row),
                net,
                qty: line.qty,
                cur: crate::platform::integrity::SideCur::of(line.cur_amount),
            };
            let fields = SideFields {
                account: AccountLine::F.account.name(),
                prefix: SUB_PREFIX,
                label: "",
            };
            for p in side_problems(
                ctx,
                &accounts,
                Place::Opening,
                fields,
                side,
                line.currency.map(|c| c.id()),
                Some(OPENING_ACCOUNT),
            )? {
                let at = path(&r.table, i, &r.field(ctx, &p.field));
                out.push(RowProblem::at(p, at, |m| row_msg(&r.label, i, m)));
            }
        }
        Ok(out)
    }
}

/// Structural invariants of «Введення залишків» (the pipeline runs them on posting with the generic
/// checks): at least one row; the rows of «Залишки по рахунках» and of the module tabs (a leaf
/// account, not 00, one side, not negative, an off-balance account by debit, the register sides),
/// of the stock, the settlements and the money.
impl DocInvariants for OpeningBalance {
    type Reading = DocDraft<OpeningBalance>;

    fn check_reads(
        draft: &Self::Reading,
        r: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        // A malformed value of a row stops the checks with its error alone (`strict()?`): the
        // messages found before it are dropped, as they were.
        let mut own = Vec::new();
        checks::check_rows(r, &draft.doc, &mut own)?;
        errors.extend(own);
        Ok(())
    }
}

impl DocumentType for OpeningBalanceType {
    fn meta(&self) -> DocumentTypeMeta {
        let mut meta = DocumentTypeMeta::of(
            OpeningBalance::CODE,
            "Введення залишків",
            "Введення залишків",
        )
        .total_labels(&[
            ("dr", "Дебет"),
            ("cr", "Кредит"),
            ("difference", "Різниця Дт − Кт"),
        ])
        .total_labels(&[("total", "Оборот")])
        .moves(&["stock", "settlements", "cash", "vat_events"])
        .number_prefix("ВЗ-")
        .tables_of::<OpeningBalanceTables>();
        for table in &mut meta.tables {
            table.skips_blank_rows = true;
        }
        meta
    }

    /// A row left blank at the end of a table (the one Ins adds) is not stored
    /// ([`crate::meta::TableMeta::skips_blank_rows`]).
    fn fill_on_save(&self, _ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
        for rows in doc.tables.values_mut() {
            while rows.last().is_some_and(blank_row) {
                rows.pop();
            }
        }
        Ok(())
    }

    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        // A blank contract of a settlement row gets the «Основний договір» of the counterparty.
        let accounts = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
        let org = doc.org;
        let subs: [FieldId<SubcontoValue, AccountLine>; 3] = [
            AccountLine::F.sub1,
            AccountLine::F.sub2,
            AccountLine::F.sub3,
        ];
        let chart = ctx.chart()?;
        for row in doc.rows_mut(ACCOUNTS.name()) {
            // saturate(input): a damaged account of the draft counts as blank here (the row check
            // rejects it)
            let code = row.read(AccountLine::F.account).ok().flatten();
            // saturate: a row without an account has a blank code (the row check rejects it)
            let code = code.as_ref().map_or("", Account::code).to_string();
            let mut values = row_subs(row, SUB_PREFIX)?;
            let contract = fill_contract(ctx, &org, &accounts, &code, &mut values)?;
            // A blank kind of 643 gets the typical one («ПДВ авансу»; for a contract with a
            // commission agent, «товари в комісіонера»), which the accountant may change.
            // saturate(input): row validation reports a damaged amount
            let cr: Option<Amount> = row.read(AccountLine::F.cr).ok().flatten();
            // A row with a credit amount is a credit balance.
            let debit = !cr.is_some_and(|a| !a.is_zero());
            let kind = crate::accounting::vat::balance_kind::fill_default(
                ctx,
                &chart,
                &code,
                debit,
                OPENING_ACCOUNT,
                &mut values,
            )?;
            if contract || kind {
                for (field, v) in subs.into_iter().zip(values) {
                    if let Some(v) = v {
                        row.write(field, super::subconto_value(v));
                    }
                }
            }
        }
        // A blank account of a «Товари» row gets the stock account of its item by the rule of the
        // core (not a «typical» 281).
        let mut stock_accounts: Option<crate::stock::StockAccounts> = None;
        let date = doc.date;
        for row in doc.rows_mut(STOCK.name()) {
            let line = StockLine::F;
            if !row.blank_at(line.account) {
                continue;
            }
            // saturate(input): row validation reports a damaged item
            let Ok(Some(item)) = row.read(line.item) else {
                continue;
            };
            let rule = match &stock_accounts {
                Some(r) => r,
                None => stock_accounts.insert(crate::stock::StockAccounts::new(
                    crate::accounting::policy::PolicyReadExt::policy(ctx, &org, date)?,
                )),
            };
            let account = rule.of(ctx, &item.id())?;
            row.write(line.account, account.account().clone());
        }
        // Totals are informative; incomplete rows are ignored here and reported by validation.
        let mut dr = Amount::ZERO;
        let mut cr = Amount::ZERO;
        if let Some(set) = crate::unless_refused(posting::movements(ctx, doc))? {
            // Only the entries through 00: single-sided balances of off-balance accounts are
            // outside the balance of the opening.
            for e in &set.gl {
                if e.cr == OPENING_ACCOUNT {
                    dr += e.amount;
                } else if e.dr == OPENING_ACCOUNT {
                    cr += e.amount;
                }
            }
        }
        OpeningBalanceTotals {
            dr: Some(dr),
            cr: Some(cr),
            difference: Some(dr - cr),
            // The amount of the document in the journal is its turnover through 00, the larger side
            // (otherwise a document with the single entry Дт 00 Кт 401 would show 0,00, and the
            // accountant would take it for an empty one); when balanced, it equals both the debit
            // and the credit.
            total: Some(dr.max(cr)),
        }
        .write(&mut doc.totals);
        Ok(())
    }

    /// Warnings about rows of «Залишки по рахунках» (a currency money account without a currency
    /// amount); a draft also gets what posting rejects ([`Phase::Edit`]). The rules of posting are
    /// the invariants of the structure, so there is nothing to check on withdrawal.
    fn check(
        &self,
        ctx: &dyn crate::posting::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let draft = !doc.is_posted();
        for p in self.account_row_problems(ctx, doc)? {
            if draft || !p.refuses() {
                p.report(out);
            }
        }
        out.notices(stock_account_problems(ctx, doc)?);
        out.notices(undated_debts(doc)?);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        // The rows of a posted document have every required field (`read`).
        OpeningBalanceTables::read_in(
            &doc.tables,
            &crate::typed::Currencies::of(ctx).with_header(&doc.header),
        )?;
        posting::movements(ctx, doc)
    }
}
