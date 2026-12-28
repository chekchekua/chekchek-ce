//! The documents of a migration: one `opening_balance`, one `assets.opening` and one
//! [`PreStartTurnovers`] per (organization, date) among the documents of migrations. Items with
//! several batches need more documents `opening_balance`, one per batch (`run/stock_batches.rs`):
//! the layers, in the order of the moments of the documents. A new set of
//! rows is compared with the stored one by our accounts (by assets for `assets.opening`): new
//! accounts are added and equal ones kept, and different ones are replaced only with
//! `replaceBalances`, as a new version of the same document, never by deleting it; a document that
//! the replacement leaves without rows gets the deletion mark.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use indexmap::IndexMap;
use module_sdk_ledger::acc;
use module_sdk_ledger::assets::{FixedAsset, FixedAssetData};
use module_sdk_ledger::core_docs::{
    AccountLine as AccountRow, CashFlowLine, CashKind, CashLine, EquityChangeLine, EquityColumn,
    EquityLine, OpeningBalance, OpeningBalanceTables, OpeningSide, PreStartTurnovers,
    PreStartTurnoversTables, SettlementLine, StockLine, TurnoverLine,
};
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kinds::CashFlowItem;
use module_sdk_ledger::kinds::Currency as CurrencyCard;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::report::{MigrationNotice as N, Noticed};
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::typed::{FieldSet, Kind, TableId, TypedRow};

use super::{Run, stock_batches};
use crate::batches::{self, BatchDocument};
use crate::contract::{ASSET_OPENING_TABLE, AssetOpeningLine, DepreciationTerms};
use crate::report::{AccountTotal, CurrencyTotal, DocAccounts, DocReport, Issue, Place};

/// A table in the documents of a migration: the four tabs of «Введення залишків» (their structures
/// are in `module_sdk_ledger::core_docs`); the rows of the assets module's document of opening
/// balances of fixed assets (`Cap::AssetOpening`, [`AssetOpeningLine`]); and the tabs «Доходи й
/// витрати», «Рух коштів» і «Власний капітал» of «Обороти до початку обліку» (`run/turnovers.rs`,
/// `run/pre_start.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocTable {
    Accounts,
    Stock,
    Settlements,
    Cash,
    Assets,
    /// The turnovers of classes 7–9 from 1 January ([`TurnoverLine`]). They are data, not balances:
    /// they add nothing to the balances of the accounts ([`contribution`]).
    Turnovers,
    /// The cash flows by item from 1 January ([`CashFlowLine`]): data, no balances.
    CashFlows,
    /// The changes in equity from 1 January ([`EquityLine`]): data, not balances.
    Equity,
}

/// The key of a row of «Рух коштів»: the item (never an account, so the merge does not mix them).
pub(super) fn cash_flow_key(item: &Id) -> String {
    format!("{CASH_FLOW_KEY}{item}")
}

/// The key of a row of «Власний капітал»: the line and the column of form № 4.
pub(super) fn equity_key(line: EquityChangeLine, column: EquityColumn) -> String {
    format!("{EQUITY_KEY}{}/{}", line.line(), column.column())
}

const CASH_FLOW_KEY: &str = "cash_flow_item:";
const EQUITY_KEY: &str = "equity:";

impl DocTable {
    /// The tables of «Введення залишків».
    const OPENING: &'static [DocTable] = &[
        DocTable::Accounts,
        DocTable::Stock,
        DocTable::Settlements,
        DocTable::Cash,
    ];

    /// The tables of «Обороти до початку обліку».
    pub(super) const PRE_START: &'static [DocTable] =
        &[DocTable::Turnovers, DocTable::CashFlows, DocTable::Equity];

    /// The name of the table in the body of the document.
    pub fn name(self) -> &'static str {
        fn of<T>(t: TableId<T, impl Sized>) -> &'static str {
            t.name()
        }
        let f = OpeningBalanceTables::F;
        match self {
            DocTable::Accounts => of(f.accounts),
            DocTable::Stock => of(f.stock),
            DocTable::Settlements => of(f.settlements),
            DocTable::Cash => of(f.cash),
            DocTable::Assets => ASSET_OPENING_TABLE,
            DocTable::Turnovers => of(PreStartTurnoversTables::F.turnovers),
            DocTable::CashFlows => of(PreStartTurnoversTables::F.cash_flows),
            DocTable::Equity => of(PreStartTurnoversTables::F.equity),
        }
    }

    /// The tables of a migration's document type.
    fn of_type(app: &App, doc_type: &str) -> &'static [DocTable] {
        if app.document_has(doc_type, Cap::AssetOpening) {
            &[DocTable::Assets]
        } else if doc_type == PreStartTurnovers::CODE {
            DocTable::PRE_START
        } else {
            DocTable::OPENING
        }
    }
}

/// A row of a document with its key (our account, or the asset) and where it came from.
#[derive(Debug, Clone)]
pub struct DocRow {
    pub table: DocTable,
    pub key: String,
    pub row: Row,
    pub place: Place,
    /// Which of the documents of the type: 0 for every row but the later batches of an item.
    pub layer: usize,
}

impl DocRow {
    pub fn new(table: DocTable, key: &str, row: Row, place: Place) -> Self {
        DocRow {
            table,
            key: key.to_string(),
            row,
            place,
            layer: 0,
        }
    }

    pub(super) fn in_layer(self, layer: usize) -> Self {
        DocRow { layer, ..self }
    }
}

/// Balances of a fixed asset on 10x–12x / 13x.
#[derive(Debug, Clone, Default)]
pub struct AssetBalance {
    pub cost: Amount,
    pub accumulated: Amount,
    pub cost_place: Option<Place>,
    pub acc_place: Option<Place>,
}

/// The rows of the documents of a migration.
#[derive(Debug, Default)]
pub struct Plan {
    pub opening: Vec<DocRow>,
    /// In the order of the files: the ids of new cards are random, and the report lists the assets.
    pub assets: IndexMap<Id, AssetBalance>,
    pub opening_assets: Vec<DocRow>,
    /// The rows of «Обороти до початку обліку» (`run/turnovers.rs`,
    /// `run/pre_start.rs`): the turnovers, the cash flows, the changes of equity.
    pub pre_start: Vec<DocRow>,
}

/// A draft value as the text used to compare rows (`""` if blank).
fn shown<T: ToString>(v: &Option<T>) -> String {
    // saturate: a blank draft value compares as blank
    v.as_ref().map(ToString::to_string).unwrap_or_default()
}

/// The default account of a settlement balance, as the posting of «Введення залишків» picks it: 361
/// / 362 and 681 for a customer, 631 / 632 and 371 for a supplier. `foreign` means a nonresident,
/// regardless of the currency (`module_sdk_ledger::settlements::foreign_accounts`).
pub(super) fn settlement_account(side: OpeningSide, owed: Owed, foreign: bool) -> &'static str {
    match (side, owed, foreign) {
        (OpeningSide::Customer, Owed::Debt, false) => acc::DOMESTIC_CUSTOMERS.code(),
        (OpeningSide::Customer, Owed::Debt, true) => acc::FOREIGN_CUSTOMERS.code(),
        (OpeningSide::Customer, Owed::Advance, _) => acc::ADVANCES_RECEIVED.code(),
        (OpeningSide::Supplier, Owed::Debt, false) => acc::SUPPLIERS.code(),
        (OpeningSide::Supplier, Owed::Debt, true) => acc::FOREIGN_SUPPLIERS.code(),
        (OpeningSide::Supplier, Owed::Advance, _) => acc::ADVANCES_ISSUED.code(),
    }
}

/// What a settlement balance is: a debt in the settlements with the counterparty (on debit for a
/// customer, on credit for a supplier) or an advance (an overpayment) on the opposite side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Owed {
    Debt,
    Advance,
}

/// Whether the currency of a row is foreign (neither blank nor the hryvnia).
fn foreign(
    currency: Option<module_sdk_ledger::typed::Ref<CurrencyCard>>,
    uah: Option<module_sdk_ledger::typed::Ref<CurrencyCard>>,
) -> bool {
    currency.is_some() && currency != uah
}

/// Our account of a stored row (with the defaults that the posting of `opening_balance` applies).
fn account_of(ctx: &ReadCtx<'_>, table: DocTable, row: &Row, uah: Option<Id>) -> Result<String> {
    match table {
        DocTable::Accounts => {
            let r = AccountRow::read_draft(row).strict()?;
            Ok(shown(&r.account.map(|a| a.code().to_string())))
        }
        DocTable::Stock => {
            let r = StockLine::read_draft(row).strict()?;
            Ok(r.account.map_or_else(
                || acc::GOODS_IN_WAREHOUSE.code().to_string(),
                |a| a.code().to_string(),
            ))
        }
        DocTable::Cash => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = CashLine::read_draft(row).value;
            if let Some(a) = r.account {
                return Ok(a.code().to_string());
            }
            let foreign = foreign(r.currency, uah.map(Ref::new));
            Ok(match (r.kind, foreign) {
                (Some(CashKind::Bank), false) => acc::BANK_UAH.code(),
                (Some(CashKind::Bank), true) => acc::BANK_FOREIGN.code(),
                (Some(CashKind::Cash) | None, false) => acc::CASH_UAH.code(),
                (Some(CashKind::Cash) | None, true) => acc::CASH_FOREIGN.code(),
            }
            .to_string())
        }
        DocTable::Settlements => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = SettlementLine::read_draft(row).value;
            if let Some(a) = r.account {
                return Ok(a.code().to_string());
            }
            // By the counterparty, not the currency: a nonresident defaults to 362 / 632 also in
            // hryvnias, a domestic party to 361 / 631 also in a currency.
            let party = match r.counterparty {
                Some(cp) => module_sdk_ledger::settlements::foreign_accounts(ctx, &cp.id())?,
                None => false,
            };
            let owed = if r.amount.is_some_and(|v| v.is_negative()) {
                Owed::Advance
            } else {
                Owed::Debt
            };
            Ok(match r.side {
                Some(side) => settlement_account(side, owed, party),
                // A row without its side: the account of an advance issued, as the posting.
                None => acc::ADVANCES_ISSUED.code(),
            }
            .to_string())
        }
        DocTable::Assets => {
            let r = AssetOpeningLine::read_draft(row).strict()?;
            Ok(shown(&r.asset.map(|a| a.id())))
        }
        DocTable::Turnovers => {
            let r = TurnoverLine::read_draft(row).strict()?;
            Ok(shown(&r.account.map(|a| a.code().to_string())))
        }
        DocTable::CashFlows => {
            let r = CashFlowLine::read_draft(row).strict()?;
            // A row without its item has no key (its validation names the field).
            Ok(match r.cash_flow_item {
                Some(i) => cash_flow_key(&i.id()),
                None => String::new(),
            })
        }
        DocTable::Equity => {
            let r = EquityLine::read_draft(row).strict()?;
            Ok(match (r.line, r.column) {
                (Some(l), Some(c)) => equity_key(l, c),
                _ => String::new(),
            })
        }
    }
}

/// The comparable content of a row (a damaged number in a currency is the error of its field).
fn signature(table: DocTable, row: &Row, uah: Option<Id>) -> Result<String> {
    let currency = |c: Option<module_sdk_ledger::typed::Ref<CurrencyCard>>| {
        c.map(|c| c.id()).filter(|c| Some(*c) != uah)
    };
    // saturate: a blank value in the file means none
    let amount = |v: Option<Amount>| v.unwrap_or(Amount::ZERO).to_string();
    // saturate: a blank value in the file means none
    let qty = |v: Option<Qty>| v.unwrap_or(Qty::ZERO).to_string();

    let parts: Vec<String> = match table {
        DocTable::Accounts => {
            let r = AccountRow::read_draft(row).strict()?;
            vec![
                shown(&r.sub1.map(|v| v.text())),
                shown(&r.sub2.map(|v| v.text())),
                shown(&r.sub3.map(|v| v.text())),
                amount(r.dr),
                amount(r.cr),
                qty(r.qty),
                shown(&currency(r.currency)),
                amount(cur_number(row, AccountRow::F.cur_amount)?),
            ]
        }
        DocTable::Stock => {
            let r = StockLine::read_draft(row).strict()?;
            vec![
                shown(&r.warehouse.map(|w| w.id())),
                shown(&r.item.map(|i| i.id())),
                qty(r.qty),
                amount(r.amount),
            ]
        }
        DocTable::Settlements => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = SettlementLine::read_draft(row).value;
            vec![
                shown(&r.counterparty.map(|c| c.id())),
                shown(&r.contract.map(|c| c.id())),
                shown(&r.side.map(|s| s.code())),
                amount(r.amount),
                amount(r.vat_amount),
                shown(&currency(r.currency)),
                amount(cur_number(row, SettlementLine::F.cur_amount)?.map(Amount::abs)),
            ]
        }
        DocTable::Cash => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = CashLine::read_draft(row).value;
            vec![
                shown(&r.kind.map(|k| k.code())),
                shown(&r.bank_account.map(|b| b.id())),
                shown(&r.cash_desk.map(|c| c.id())),
                amount(r.amount),
                shown(&currency(r.currency)),
                amount(cur_number(row, CashLine::F.cur_amount)?),
            ]
        }
        DocTable::Assets => {
            let r = AssetOpeningLine::read_draft(row).strict()?;
            vec![
                shown(&r.asset.map(|a| a.id())),
                shown(&r.commissioned_on),
                amount(r.cost),
                amount(r.accumulated),
                amount(r.tax_cost),
                amount(r.tax_accumulated),
                amount(r.prior_writedowns),
                amount(r.prior_impairment),
                qty(r.output),
            ]
        }
        DocTable::Turnovers => {
            let r = TurnoverLine::read_draft(row).strict()?;
            vec![
                shown(&r.sub1.map(|v| v.text())),
                shown(&r.sub2.map(|v| v.text())),
                shown(&r.sub3.map(|v| v.text())),
                shown(&r.dr),
                shown(&r.cr),
            ]
        }
        DocTable::CashFlows => {
            let r = CashFlowLine::read_draft(row).strict()?;
            vec![shown(&r.inflow), shown(&r.outflow)]
        }
        DocTable::Equity => {
            let r = EquityLine::read_draft(row).strict()?;
            vec![shown(&r.amount)]
        }
    };
    Ok(format!("{}|{}", table.name(), parts.join("|")))
}

/// What a row adds to the balance of one of our accounts: Dt, Ct, the quantity and the amount in a
/// foreign currency (signed by its side).
#[derive(Debug, Clone)]
pub(super) struct Contribution {
    pub account: String,
    pub dr: Amount,
    pub cr: Amount,
    pub qty: Option<Qty>,
    pub cur: Option<CurAmount>,
}

impl Contribution {
    fn of(account: String, dr: Amount, cr: Amount) -> Self {
        Contribution {
            account,
            dr,
            cr,
            qty: None,
            cur: None,
        }
    }
}

/// The number in a row's currency amount (`None` if blank). Rows are read without the database
/// (their currency comes from the run's cache, [`cur_of`]), so the number is read separately from
/// the typed row, whose currency amount needs the currency of its reference. A damaged number is an
/// error of the field.
fn cur_number(
    row: &Row,
    field: module_sdk_ledger::typed::FieldId<CurAmount, impl Sized>,
) -> Result<Option<Amount>> {
    row.read_number(field)
}

/// The currency amount of a row. It means something only together with its currency: there is none
/// if the currency is blank or the hryvnia.
fn cur_of(
    run: &Run<'_>,
    currency: Option<module_sdk_ledger::typed::Ref<CurrencyCard>>,
    number: Option<Amount>,
) -> Option<CurAmount> {
    let card = currency.map(|c| c.id())?;
    let code = run
        .get(CurrencyCard::CODE, &card)
        // saturate: a currency card whose code is not a currency counts as none: the row is in
        // hryvnias
        .and_then(|c| Currency::parse(&c.code).ok())
        .filter(|c| c.is_foreign())?;
    number.map(|a| CurAmount::new(a, code))
}

/// The currency amount with the sign of its side: positive for Dt, negative for Ct.
fn on_side(cur: Option<CurAmount>, debit: bool) -> Option<CurAmount> {
    cur.map(|c| {
        let c = c.abs();
        if debit {
            c
        } else {
            CurAmount::new(-c.amount(), c.currency())
        }
    })
}

/// Contribution of a row to the balances of our accounts.
pub(super) fn contribution(
    run: &Run<'_>,
    table: DocTable,
    key: &str,
    row: &Row,
) -> Result<Vec<Contribution>> {
    let key = key.to_string();
    Ok(match table {
        DocTable::Accounts => {
            let r = AccountRow::read_draft(row).strict()?;
            // saturate: a blank value in the file means none
            let dr = r.dr.unwrap_or(Amount::ZERO);
            // saturate: a blank value in the file means none
            let cr = r.cr.unwrap_or(Amount::ZERO);
            vec![Contribution {
                qty: r
                    .qty
                    .or_else(|| (!row.blank_at(AccountRow::F.qty)).then_some(Qty::ZERO)),
                cur: on_side(
                    cur_of(run, r.currency, cur_number(row, AccountRow::F.cur_amount)?),
                    cr.is_zero(),
                ),
                ..Contribution::of(key, dr, cr)
            }]
        }
        DocTable::Stock => {
            let r = StockLine::read_draft(row).strict()?;
            vec![Contribution {
                // saturate: a blank value in the file means none
                qty: Some(r.qty.unwrap_or(Qty::ZERO)),
                // saturate: a blank value in the file means none
                ..Contribution::of(key, r.amount.unwrap_or(Amount::ZERO), Amount::ZERO)
            }]
        }
        DocTable::Cash => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = CashLine::read_draft(row).value;
            vec![Contribution {
                cur: cur_of(run, r.currency, cur_number(row, CashLine::F.cur_amount)?),
                // saturate: a blank value in the file means none
                ..Contribution::of(key, r.amount.unwrap_or(Amount::ZERO), Amount::ZERO)
            }]
        }
        DocTable::Settlements => {
            // saturate(own_value): this migration built the row from the file in this call; its
            // foreign-currency amount is read as a number (`cur_number`), not through the typed
            // structure, which is read here without the database
            let r = SettlementLine::read_draft(row).value;
            // saturate: a blank value in the file means none
            let a = r.amount.unwrap_or(Amount::ZERO);
            let customer = r.side == Some(OpeningSide::Customer);
            let debit = customer != a.is_negative();
            let cur = on_side(
                cur_of(
                    run,
                    r.currency,
                    cur_number(row, SettlementLine::F.cur_amount)?,
                ),
                debit,
            );
            let (dr, cr) = if debit {
                (a.abs(), Amount::ZERO)
            } else {
                (Amount::ZERO, a.abs())
            };
            vec![Contribution {
                cur,
                ..Contribution::of(key, dr, cr)
            }]
        }
        DocTable::Assets => {
            // An asset: Dt 10x (cost), Ct 13x (depreciation).
            let f = FixedAssetData::F;
            let card = run.asset_of_key(&key);
            // A blank account on the card means none; a damaged one is an error that names the
            // field.
            let acc = match card.map(|c| c.data.read(f.account)).transpose()?.flatten() {
                Some(a) => a.code().to_string(),
                None => String::new(),
            };
            let depreciation = match card {
                Some(c) => c
                    .data
                    .read(DepreciationTerms::F.depreciation_account)?
                    .map_or_else(String::new, |a| a.code().to_string()),
                None => acc::FIXED_ASSET_DEPRECIATION.code().into(),
            };
            let r = AssetOpeningLine::read_draft(row).strict()?;
            // saturate: a blank value in the file means none
            let cost = r.cost.unwrap_or(Amount::ZERO);
            // saturate: a blank value in the file means none
            let accumulated = r.accumulated.unwrap_or(Amount::ZERO);
            let mut out = vec![Contribution::of(acc, cost, Amount::ZERO)];
            if !accumulated.is_zero() {
                out.push(Contribution::of(depreciation, Amount::ZERO, accumulated));
            }
            out
        }
        // Data from before the start is not balances, so no account gets a balance.
        DocTable::Turnovers | DocTable::CashFlows | DocTable::Equity => Vec::new(),
    })
}

/// The rows of a stored document merged with the new ones.
#[derive(Default)]
pub(super) struct Merge {
    pub(super) rows: Vec<DocRow>,
    pub(super) accounts: DocAccounts,
    pub(super) changed: bool,
    pub(super) blocked: bool,
}

/// A document of the migration before it is written.
pub(super) struct MergedDocument {
    pub(super) doc_type: String,
    pub(super) merge: Merge,
    /// The place among the documents of the type ([`DocRow::layer`]).
    layer: usize,
    /// The stored document and its version when the migration last wrote it.
    stored: Option<StoredDocument>,
}

/// A stored document and its version when the migration last wrote it.
type StoredDocument = (Document, i64);

impl MergedDocument {
    fn action(&self) -> DocAction {
        match &self.stored {
            None => DocAction::Create,
            Some(_) if !self.merge.changed => DocAction::Unchanged,
            // The replacement has fewer batches than the document was made for.
            Some(_) if self.merge.rows.is_empty() => DocAction::Withdraw,
            Some(_) => DocAction::Update,
        }
    }
}

/// What a migration does with a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocAction {
    Create,
    Update,
    Unchanged,
    /// The deletion mark.
    Withdraw,
}

impl DocAction {
    fn code(self) -> &'static str {
        match self {
            DocAction::Create => "create",
            DocAction::Update => "update",
            DocAction::Unchanged => "unchanged",
            DocAction::Withdraw => "withdraw",
        }
    }
}

/// The balances of our accounts by the rows of the documents.
#[derive(Default)]
struct Totals {
    accounts: BTreeMap<String, AccountTotal>,
    /// The amounts of each account per currency. Amounts in different currencies are never added
    /// together (НП(С)БО 21 п. 4, 7; Закон № 996-XIV ст. 9 ч. 2).
    currencies: BTreeMap<(String, module_sdk_ledger::kernel::Currency), Turnover>,
}

/// The hryvnias of both sides and the net amount in a currency.
struct Turnover {
    dr: Amount,
    cr: Amount,
    cur: CurAmount,
}

impl Totals {
    fn add(&mut self, c: Contribution) -> Result<()> {
        if let Some(cur) = c.cur {
            let sum = self
                .currencies
                .entry((c.account.clone(), cur.currency()))
                .or_insert(Turnover {
                    dr: Amount::ZERO,
                    cr: Amount::ZERO,
                    cur: CurAmount::zero(cur.currency()),
                });
            sum.dr += c.dr;
            sum.cr += c.cr;
            sum.cur = sum.cur.checked_add(cur)?;
        }
        let total = self
            .accounts
            .entry(c.account.clone())
            .or_insert(AccountTotal {
                account: c.account,
                dr: Amount::ZERO,
                cr: Amount::ZERO,
                qty: None,
                currencies: Vec::new(),
            });
        total.dr += c.dr;
        total.cr += c.cr;
        if let Some(q) = c.qty {
            // saturate: the first quantity of the account starts the sum
            total.qty = Some(total.qty.unwrap_or(Qty::ZERO) + q);
        }
        Ok(())
    }

    fn report(mut self, balances: &mut crate::report::Balances) {
        balances.dr = self.accounts.values().map(|t| t.dr).sum();
        balances.cr = self.accounts.values().map(|t| t.cr).sum();
        balances.difference = balances.dr - balances.cr;
        for ((account, currency), sum) in self.currencies {
            if let Some(total) = self.accounts.get_mut(&account) {
                total.currencies.push(CurrencyTotal {
                    currency: currency.to_string(),
                    dr: sum.dr,
                    cr: sum.cr,
                    cur_amount: sum.cur,
                });
            }
        }
        balances.accounts = self.accounts.into_values().collect();
    }
}

/// The rows of a stored document with their keys.
fn stored_rows(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    tables: &[DocTable],
    uah: Option<Id>,
) -> Result<Vec<DocRow>> {
    let mut rows = Vec::new();
    for table in tables {
        for row in doc.rows(table.name()) {
            let key = account_of(ctx, *table, row, uah)?;
            rows.push(DocRow::new(*table, &key, row.clone(), Place::default()));
        }
    }
    Ok(rows)
}

/// How many documents the rows need.
fn layers(rows: &[DocRow]) -> usize {
    rows.iter().fold(0, |n, r| n.max(r.layer + 1))
}

/// Puts the rows of a key into their documents and names the key in the list `list` of each.
fn put(
    out: &mut [Merge],
    rows: Vec<DocRow>,
    label: &str,
    list: fn(&mut DocAccounts) -> &mut Vec<String>,
) {
    for r in rows {
        if let Some(merge) = out.get_mut(r.layer) {
            let labels = list(&mut merge.accounts);
            if labels.last().is_none_or(|l| l != label) {
                labels.push(label.to_string());
            }
            merge.rows.push(r);
        }
    }
}

/// The keys of the rows, each once, in their order.
fn keys(rows: &[DocRow]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for r in rows {
        if !keys.contains(&r.key) {
            keys.push(r.key.clone());
        }
    }
    keys
}

fn of_key<'r>(rows: &'r [DocRow], key: &'r str) -> impl Iterator<Item = DocRow> + 'r {
    rows.iter().filter(move |r| r.key == key).cloned()
}

/// The content of the rows of a document, whatever their order.
fn signatures(rows: &[DocRow], layer: usize, uah: Option<Id>) -> Result<Vec<String>> {
    let of_layer = rows.iter().filter(|r| r.layer == layer);
    let mut signatures = of_layer
        .map(|r| signature(r.table, &r.row, uah))
        .collect::<Result<Vec<_>>>()?;
    signatures.sort();
    Ok(signatures)
}

impl Run<'_> {
    /// The card of the hryvnia.
    fn uah(&mut self, ctx: &ReadCtx<'_>) -> Result<Option<Id>> {
        Ok(self
            .find(ctx, CurrencyCard::CODE, |c| {
                c.code == CurrencyCard::UAH.code()
            })?
            .first()
            .copied())
    }

    /// Merges the new rows into the rows of the stored documents of a type by keys: a result per
    /// document, in the order of the layers.
    fn merge(
        &mut self,
        ctx: &ReadCtx<'_>,
        existing: &[StoredDocument],
        new: Vec<DocRow>,
        tables: &[DocTable],
        date: NaiveDate,
    ) -> Result<Vec<Merge>> {
        let uah = self.uah(ctx)?;
        let mut old = Vec::new();
        for (layer, (doc, _)) in existing.iter().enumerate() {
            let rows = stored_rows(ctx, doc, tables, uah)?;
            old.extend(rows.into_iter().map(|r| r.in_layer(layer)));
        }
        let count = existing.len().max(layers(&new));
        let mut out: Vec<Merge> = std::iter::repeat_with(Merge::default).take(count).collect();
        let (old_keys, new_keys) = (keys(&old), keys(&new));
        for key in &old_keys {
            let label = self.key_label(key);
            let was: Vec<DocRow> = of_key(&old, key).collect();
            let is: Vec<DocRow> = of_key(&new, key).collect();
            let mut changed = Vec::new();
            for layer in 0..count {
                if signatures(&was, layer, uah)? != signatures(&is, layer, uah)? {
                    changed.push(layer);
                }
            }
            if is.is_empty() || changed.is_empty() {
                put(&mut out, was, &label, |a| &mut a.kept);
            } else if self.req.options.replace_balances {
                for (_, merge) in (0..)
                    .zip(&mut out)
                    .filter(|(layer, _)| changed.contains(layer))
                {
                    merge.changed = true;
                    merge.accounts.replaced.push(label.clone());
                }
                let (replaced, kept) = is.into_iter().partition(|r| changed.contains(&r.layer));
                put(&mut out, kept, &label, |a| &mut a.kept);
                put(&mut out, replaced, &label, |a| &mut a.replaced);
            } else if stock_batches::same_together(&was, &is)? {
                self.kept_together(key, &is);
                put(&mut out, was, &label, |a| &mut a.kept);
            } else {
                // The document that holds the balance now.
                let holder = was.first().and_then(|r| existing.get(r.layer));
                let message = self.changed_message(key, tables, holder.map(|(d, _)| d), date);
                // saturate: a key with new rows has the place of the first
                let place = is.first().map(|r| r.place.clone()).unwrap_or_default();
                let mut e = place.issue("balances_changed", message);
                e.account = Some(key.clone());
                self.report.error(e);
                for merge in &mut out {
                    merge.blocked = true;
                }
                put(&mut out, was, &label, |a| &mut a.kept);
            }
        }
        for key in new_keys.iter().filter(|k| !old_keys.contains(k)) {
            let rows: Vec<DocRow> = of_key(&new, key).collect();
            for r in &rows {
                if let Some(merge) = out.get_mut(r.layer) {
                    merge.changed = true;
                }
            }
            let label = self.key_label(key);
            put(&mut out, rows, &label, |a| &mut a.added);
        }
        Ok(out)
    }

    /// Reports the batches of an account that were put together by an earlier migration: the balance
    /// is the same, so nothing changes until the accountant asks to replace it.
    fn kept_together(&mut self, key: &str, new: &[DocRow]) {
        let Some(batch) = new.iter().find(|r| r.layer > 0) else {
            return;
        };
        let mut notice = batch.place.notice_at(
            N::BatchesMerged,
            format!(
                "Запаси рахунку {key} уже перенесено однією партією за середньою ціною — суми збігаються з файлом, тож документ не змінено. Щоб записати партії окремо, увімкніть «Замінити залишки»: собівартість уже проведених продажів перерахується"
            ),
        );
        notice.account = Some(key.to_string());
        self.report.notice(notice);
    }

    /// What the key names, for the accountant: the account, the asset, or the data from 1 January.
    fn key_label(&self, key: &str) -> String {
        if key.starts_with(CASH_FLOW_KEY) || key.starts_with(EQUITY_KEY) {
            return pre_start_label(self, key);
        }
        match self.asset_of_key(key) {
            Some(asset) => asset.name.clone(),
            None => key.to_string(),
        }
    }

    /// The asset the key names (the rows of the opening balances of fixed assets).
    fn asset_of_key(&self, key: &str) -> Option<&CatalogItem> {
        Id::parse(key)
            // saturate(own_value): the keys this migration run built itself: the id of a card it
            // created or the key of a pre-start balance, which names no card
            .ok()
            .and_then(|id| self.get(FixedAsset::CODE, &id))
    }

    /// The error of a balance that is already transferred with other amounts.
    fn changed_message(
        &self,
        key: &str,
        tables: &[DocTable],
        existing: Option<&Document>,
        date: NaiveDate,
    ) -> String {
        // saturate: a balance of a card has no document: its number is blank in the message
        let number = existing.map_or("", |d| d.number.as_str());
        let date = module_sdk_ledger::kernel::format_date_ua(date);
        if tables == DocTable::PRE_START {
            return format!(
                "{} з 1 січня до {date} уже перенесено ({number}) і відрізняються від файлу; щоб замінити їх, увімкніть «Замінити залишки»",
                pre_start_label(self, key)
            );
        }
        let what = match self.asset_of_key(key) {
            Some(asset) => format!("необоротного активу «{}»", asset.name),
            None => format!("рахунку {key}"),
        };
        format!(
            "Залишки {what} на {date} уже перенесено ({number}) і вони відрізняються від файлу; щоб замінити їх, увімкніть «Замінити залишки»"
        )
    }

    /// The stored documents of the migrations of this type on the date, by their moments.
    fn stored(
        &mut self,
        ctx: &ReadCtx<'_>,
        doc_type: &str,
        date: NaiveDate,
    ) -> Result<Vec<StoredDocument>> {
        let mut found = Vec::new();
        for d in batches::documents_on(ctx, &self.org_id, date)? {
            if d.doc_type != doc_type {
                continue;
            }
            if let Some(doc) = ctx.document_opt(&d.id)?
                && !doc.deletion_mark
                && doc.date == date
                && doc.org == self.org_id
            {
                found.push((doc, d.version));
            }
        }
        found.sort_by_key(|(doc, _)| doc.moment());
        Ok(found)
    }

    pub(super) fn write_documents(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        plan: Plan,
        date: NaiveDate,
    ) -> Result<()> {
        self.class_7_9(&plan.opening, date);
        self.items(&ctx.read(), FixedAsset::CODE)?;
        // The currencies of the rows are read by code (`contribution`).
        self.items(&ctx.read(), CurrencyCard::CODE)?;

        let mut documents = self.merged(&ctx.read(), plan, date)?;
        // For a ФОП, the difference between the balances of both documents is the entrepreneur's
        // own funds (run/fop.rs).
        if self.org_fop() {
            self.fop_own_funds(&mut documents)?;
        }

        let mut totals = Totals::default();
        let mut ours = Vec::new();
        for document in documents {
            if document.merge.rows.is_empty() && document.stored.is_none() {
                continue;
            }
            for r in &document.merge.rows {
                for c in contribution(self, r.table, &r.key, &r.row)? {
                    if self.on_balance(&c.account) {
                        totals.add(c)?;
                    }
                }
            }
            self.write_document(ctx, document, date, &mut ours)?;
        }
        totals.report(&mut self.report.balances);
        if !self.report.balances.documents.is_empty() {
            self.controls(&ctx.read(), date, &ours)?;
        }
        Ok(())
    }

    /// The documents of the migration with their rows merged into the stored ones.
    fn merged(
        &mut self,
        ctx: &ReadCtx<'_>,
        plan: Plan,
        date: NaiveDate,
    ) -> Result<Vec<MergedDocument>> {
        // The turnovers of classes 7–9 from 1 January go to «Обороти до початку обліку», dated like
        // the balances, on the day before the start.
        let mut specs: Vec<(String, &[DocTable], Vec<DocRow>)> = vec![
            (
                OpeningBalance::CODE.to_string(),
                DocTable::OPENING,
                plan.opening,
            ),
            (
                PreStartTurnovers::CODE.to_string(),
                DocTable::PRE_START,
                plan.pre_start,
            ),
        ];
        // The opening balances of fixed assets: the document of the assets module
        // (`Cap::AssetOpening`), when the application has one.
        match asset_opening_type(ctx.app()) {
            Some(t) => specs.push((t, &[DocTable::Assets], plan.opening_assets)),
            None if !plan.opening_assets.is_empty() => self.report.error(Issue {
                code: "assets_module".into(),
                message: "Залишки необоротних активів не перенесено: модуль «Необоротні активи» не підключено".into(),
                ..Default::default()
            }),
            None => {}
        }

        let mut documents = Vec::new();
        for (doc_type, tables, rows) in specs {
            let stored = self.stored(ctx, &doc_type, date)?;
            if rows.is_empty() && stored.is_empty() {
                continue;
            }
            let merges = self.merge(ctx, &stored, rows, tables, date)?;
            let mut stored = stored.into_iter();
            for (layer, merge) in merges.into_iter().enumerate() {
                documents.push(MergedDocument {
                    doc_type: doc_type.clone(),
                    merge,
                    layer,
                    stored: stored.next(),
                });
            }
        }
        Ok(documents)
    }

    /// Whether the balance of the account is in the totals: the off-balance accounts are not.
    pub(super) fn on_balance(&self, account: &str) -> bool {
        !account.is_empty() && self.chart.get(account).is_none_or(|a| !a.off_balance)
    }

    /// Writes one document if the file changes it, and reports it. `ours` collects the documents of
    /// the migration, stored and new.
    fn write_document(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        document: MergedDocument,
        date: NaiveDate,
        ours: &mut Vec<Id>,
    ) -> Result<()> {
        let action = document.action();
        let MergedDocument {
            doc_type,
            merge,
            layer,
            stored,
        } = document;
        let existing = stored.as_ref().map(|(d, _)| d);
        ours.extend(existing.map(|d| d.id));
        let changed = action != DocAction::Unchanged;
        let mut report = DocReport {
            doc_type: doc_type.clone(),
            action: action.code().to_string(),
            id: existing.map(|d| d.id),
            number: existing.map(|d| d.number.clone()),
            accounts: merge.accounts,
        };
        if let Some((d, recorded)) = &stored
            && changed
            && d.version > *recorded
        {
            self.report.notice(Noticed::of(N::DocumentEdited, Issue {
                message: format!(
                    "Документ {} змінено вручну після перенесення — заміна рахунків запише нову версію поверх цих змін",
                    d.number
                ),
                ..Default::default()
            }));
        }

        if !changed || merge.blocked {
            if let Some(d) = existing {
                self.documents.push(BatchDocument::of(d));
            }
        } else if !self.period_locked(&ctx.read(), date)? {
            let written = match existing {
                Some(d) if action == DocAction::Withdraw => {
                    self.withdraw(ctx, &d.id)?.map(|_| None)
                }
                _ => {
                    let target = Target {
                        doc_type: &doc_type,
                        layer,
                        existing,
                        date,
                    };
                    self.save_document(ctx, target, &merge.rows)?.map(Some)
                }
            };
            match written {
                Ok(None) => {}
                Ok(Some(saved)) => {
                    ours.push(saved.id);
                    report.id = self.shown_doc(existing.is_none(), saved.id);
                    report.number =
                        (!self.req.preview || existing.is_some()).then(|| saved.number.clone());
                    self.documents.push(BatchDocument::of(&saved));
                }
                Err(issues) => {
                    for i in issues {
                        self.report.error(i);
                    }
                }
            }
        }
        self.report.balances.documents.push(report);
        Ok(())
    }

    /// Reports that the date of the balances is in a locked period: an error of the report and the
    /// refusal of the import.
    fn period_locked(&mut self, ctx: &ReadCtx<'_>, date: NaiveDate) -> Result<bool> {
        let Some(lock_date) = ctx.lock_date(&self.org_id)?.filter(|l| date <= *l) else {
            return Ok(false);
        };
        self.report.error(Issue {
            code: "period_locked".into(),
            message: format!(
                "Дата залишків {} у закритому періоді (дата заборони змін {}) — зніміть заборону в «Закритті»",
                module_sdk_ledger::kernel::format_date_ua(date),
                module_sdk_ledger::kernel::format_date_ua(lock_date)
            ),
            ..Default::default()
        });
        self.report.period_lock.get_or_insert(Error::PeriodLocked {
            date,
            lock_date,
            by: None,
            hint: None,
        });
        Ok(true)
    }

    fn shown_doc(&self, created: bool, id: Id) -> Option<Id> {
        (!(self.req.preview && created)).then_some(id)
    }

    /// Puts the deletion mark on a document that the replacement leaves without rows.
    fn withdraw(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        id: &Id,
    ) -> Result<std::result::Result<Document, Vec<Issue>>> {
        // A lost transaction ends the migration (the outer `?`), a refusal is an issue.
        let result = ctx.try_savepoint(|c| c.mark_document_deleted(id, true))?;
        Ok(result.map_err(|e| {
            vec![Issue {
                code: "document_error".into(),
                message: e.to_string(),
                ..Default::default()
            }]
        }))
    }

    /// Writes and posts the document in a savepoint; errors of the engine and of the module
    /// become errors of the rows they came from.
    fn save_document(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        target: Target<'_>,
        rows: &[DocRow],
    ) -> Result<std::result::Result<Document, Vec<Issue>>> {
        let Target {
            doc_type,
            layer,
            existing,
            date,
        } = target;
        let mut doc = match existing {
            Some(d) => d.clone(),
            None => {
                let mut d = Document::new(doc_type, self.org_id, date);
                let files: Vec<&str> = self.req.files.iter().map(|f| f.name.as_str()).collect();
                d.comment = format!("Перенесення з BAS / 1С: {}", files.join(", "));
                if layer > 0 {
                    // The numbers of the batches count from 1.
                    d.comment += &format!(". Запаси: партія № {} за датою надходження", layer + 1);
                }
                d
            }
        };
        let tables = DocTable::of_type(ctx.app(), doc_type);
        let mut origin: HashMap<String, Place> = HashMap::new();
        for t in tables {
            let mut list = Vec::new();
            for (i, r) in rows.iter().filter(|r| r.table == *t).enumerate() {
                list.push(r.row.clone());
                if !r.place.file.is_empty() {
                    origin.insert(format!("{}[{i}]", t.name()), r.place.clone());
                }
            }
            doc.tables.insert(t.name().to_string(), list);
        }
        // A lost transaction ends the migration (the outer `?`); a rejection of the document itself
        // becomes an issue of that document.
        let result = ctx.try_savepoint(|c| c.save_document(doc, true))?;
        Ok(match result {
            Ok(d) => Ok(d),
            Err(Error::Validation { messages }) => Err(messages
                .into_iter()
                .map(|m| {
                    // saturate: a field without its table is blank
                    let table_row = m.field.split('.').next().unwrap_or("").to_string();
                    match origin.get(&table_row) {
                        Some(p) => p.at("document_error", &m.message),
                        None => Issue {
                            code: "document_error".into(),
                            message: m.message,
                            ..Default::default()
                        },
                    }
                })
                .collect()),
            Err(e) => {
                if let Error::PeriodLocked { .. } = &e
                    && self.report.period_lock.is_none()
                {
                    self.report.period_lock = Some(e.clone());
                }
                Err(vec![Issue {
                    code: if matches!(e, Error::PeriodLocked { .. }) {
                        "period_locked".into()
                    } else {
                        "document_error".into()
                    },
                    message: e.to_string(),
                    ..Default::default()
                }])
            }
        })
    }
}

/// The document a migration writes: its type, its place among the documents of the type, the stored
/// one if there is one, and the date of the balances.
#[derive(Clone, Copy)]
struct Target<'d> {
    doc_type: &'d str,
    layer: usize,
    existing: Option<&'d Document>,
    date: NaiveDate,
}

/// The document type of the opening balances of fixed assets (`Cap::AssetOpening`), none
/// without the assets module.
pub(crate) fn asset_opening_type(app: &App) -> Option<String> {
    app.documents_with(Cap::AssetOpening).into_iter().next()
}

/// The posted documents of the opening balances: of the accounts (`opening_balance` of the
/// core) and of fixed assets.
pub(crate) fn opening_types(app: &App) -> Vec<String> {
    let mut types = vec![OpeningBalance::CODE.to_string()];
    types.extend(asset_opening_type(app));
    types
}

/// What a key of a row of «Обороти до початку обліку» names, for the accountant: «Обороти рахунку
/// 702», «Рух коштів за статтею «…»», «Зміни капіталу в рядку 4200, графі 7».
fn pre_start_label(run: &Run<'_>, key: &str) -> String {
    if let Some(id) = key.strip_prefix(CASH_FLOW_KEY) {
        let Ok(item) = Id::parse(id) else {
            return format!("Рух коштів за статтею {id}");
        };
        return match run.get(CashFlowItem::CODE, &item) {
            Some(c) => format!("Рух коштів за статтею «{}»", c.name),
            None => format!("Рух коштів за статтею {id}"),
        };
    }
    if let Some(rest) = key.strip_prefix(EQUITY_KEY) {
        return match rest.split_once('/') {
            Some((line, column)) => format!("Зміни капіталу в рядку {line}, графі {column}"),
            None => format!("Зміни капіталу {rest}"),
        };
    }
    format!("Обороти рахунку {key}")
}
