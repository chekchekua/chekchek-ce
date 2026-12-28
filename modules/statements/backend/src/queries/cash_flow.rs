//! Cash flow statement (forms № 3 and № 3-н).
//!
//! **Direct method.** Every ledger entry of the year with exactly one side on a cash account (CASH
//! = the accounts of balance sheet line 1165: 30, 31, 333, 334, 335, 351) is a receipt (debit of
//! CASH) or a payment (credit of CASH); entries between two cash accounts are internal and left
//! out. The line comes from the cash flow item (subconto `cash_flow_item` on the cash side, its
//! `f3LineIn` / `f3LineOut`), except:
//! * the revaluation of foreign currency cash by the closing step `fx_revaluation` (or an entry
//!   whose item is of kind `fx`) → line 3410;
//! * an item of kind `internal` against a non-cash account → `cash_flow_internal_mismatch`;
//! * payments of an operating item under a contract of investing activity → 3260 / 3205 («Пункт 3 …
//!   обирається через договір»). A contract marked operating (or not marked) whose settlements
//!   correspond only with non-current assets (10–12, 14–16, 286, 712 «реалізація необоротних
//!   активів», 741) is investing in substance (НП(С)БО 1, розд. I: інвестиційна діяльність —
//!   придбання та реалізація необоротних активів; рядки 3205, 3260):
//!   `cash_flow_contract_investing`; a contract that mixes non-current assets with other supplies
//!   stays operating with `cash_flow_contract_mixed`;
//! * no item (imported statements, 33x, old entries) → the line is inferred from the corresponding
//!   account (`cash_flow_item_inferred`), otherwise 3095 / 3190 (`cash_flow_item_missing`).
//!
//! An overdraft (a credit balance of 31 by bank account) is not cash in line 1165: its increase is
//! shown as a borrowing (3305) and its decrease as a repayment (3350), so that line 3415 equals
//! line 1165 (the practice is unverified).
//!
//! **Indirect method.** Section I starts from the result before tax (Ф2 2290) and adjusts it for
//! the non-cash items and the changes of the working capital lines of the balance sheet, leaving
//! out the non-cash non-operating entries (corresponding accounts 10–19, 40–46, 50–55, 60, 61, 671,
//! 684, the sale of non-current assets 712 / 741, contracts of investing and financing activity).
//! Sections II and III are those of the direct method, which is always computed as a control (C2);
//! line 3415 must equal line 1165 of the balance sheet (наказ Мінфіну від 11.04.2013 № 476: ф. 3-н
//! р. 3415 = ф. 1 р. 1165), otherwise `cash_flow_balance_mismatch`.

mod direct;
mod indirect;

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::closing::gl::acc;
use module_sdk_ledger::core_catalogs::{
    CashFlowActivity, CashFlowItemData, CashFlowKind, ContractData, F3_MEMO_LINES,
};
use module_sdk_ledger::kinds::{CashFlowItem, Contract};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::year_frame::{PreStartData, PreStartPart};

use crate::extensions::loan_use::ContractLoanUse;
use crate::model::policy::InterestActivity;
use crate::queries::compute::{StatementColumn, SubCodes};
use module_sdk_ledger::notice::Notice;

use crate::rules::notices::StatementsNotice as N;

pub use direct::{DirectInputs, direct};
pub use indirect::{IndirectInputs, indirect};

/// Cash accounts (balance sheet line 1165: «Грошові кошти та еквіваленти»).
pub const CASH: &[&str] = &[
    module_sdk_ledger::acc::CASH.code(),
    module_sdk_ledger::acc::BANK_ACCOUNTS.code(),
    module_sdk_ledger::acc::CASH_IN_TRANSIT_UAH.code(),
    module_sdk_ledger::acc::CASH_IN_TRANSIT_FOREIGN.code(),
    module_sdk_ledger::acc::ELECTRONIC_MONEY_UAH.code(),
    module_sdk_ledger::acc::CASH_EQUIVALENTS.code(),
];

pub fn is_cash(account: &str) -> bool {
    CASH.iter().any(|p| account.starts_with(p))
}

/// Accounts of the exchange differences (П(С)БО 21): operating 714/945, non-operating 744/974.
const FX_ACCOUNTS: &[&str] = &[
    module_sdk_ledger::acc::OPERATING_EXCHANGE_GAINS.code(),
    module_sdk_ledger::acc::NON_OPERATING_EXCHANGE_GAINS.code(),
    module_sdk_ledger::acc::OPERATING_EXCHANGE_LOSSES.code(),
    module_sdk_ledger::acc::NON_OPERATING_EXCHANGE_LOSSES.code(),
];

/// Settlement accounts with the subconto `contract` (Наказ 291 у програмі: [counterparty,
/// contract]): the settlements of a contract are their entries.
const CONTRACT_ROOTS: &[&str] = &[
    module_sdk_ledger::acc::CUSTOMERS.code(),
    module_sdk_ledger::acc::OTHER_DEBTORS_GROUP.code(),
    module_sdk_ledger::acc::SUPPLIERS_GROUP.code(),
    module_sdk_ledger::acc::OTHER_SETTLEMENTS.code(),
];

/// Accounts that do not tell the nature of a contract: VAT (641 against 643 / 644 and the
/// settlement account), the opening balances.
const NATURE_NEUTRAL: &[&str] = &[
    module_sdk_ledger::acc::OPENING_BALANCES.code(),
    module_sdk_ledger::acc::TAXES.code(),
    module_sdk_ledger::acc::TAX_LIABILITIES.code(),
    module_sdk_ledger::acc::TAX_CREDIT.code(),
];

/// Non-current assets (НП(С)БО 1, розд. I «інвестиційна діяльність»): capital investments and
/// fixed assets (10–12, 15, 16), long-term financial investments (14), non-current assets held
/// for sale (286).
const NON_CURRENT: &[&str] = &[
    module_sdk_ledger::acc::FIXED_ASSETS.code(),
    module_sdk_ledger::acc::OTHER_TANGIBLE_ASSETS.code(),
    module_sdk_ledger::acc::INTANGIBLE_ASSETS.code(),
    module_sdk_ledger::acc::LONG_TERM_INVESTMENTS.code(),
    module_sdk_ledger::acc::CAPITAL_INVESTMENTS.code(),
    module_sdk_ledger::acc::LONG_TERM_BIOLOGICAL_ASSETS.code(),
    module_sdk_ledger::acc::ASSETS_HELD_FOR_SALE.code(),
];

/// Income from the sale of non-current assets: 712 with the income item `asset_sale` (the same
/// filter as line 3520 of form 3-н) and 741 «Дохід від реалізації фінансових інвестицій».
fn is_asset_sale(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    codes: &mut SubCodes,
    account: &str,
    sub: &[Option<String>; 3],
) -> Result<bool> {
    Ok(
        account.starts_with(module_sdk_ledger::acc::FINANCIAL_INVESTMENT_SALES_INCOME.code())
            || account.starts_with(module_sdk_ledger::acc::OTHER_CURRENT_ASSET_SALES_INCOME.code())
                && codes
                    .of(ctx, chart, account, sub, "income_item")?
                    .as_deref()
                    == Some("asset_sale"),
    )
}

/// What the settlements of a contract were for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nature {
    /// Nothing but non-current assets.
    NonCurrent,
    /// Non-current assets and other supplies.
    Mixed,
    /// No non-current assets.
    Other,
}

/// The table that infers the line from the corresponding account when the entry has no cash flow
/// item: `(prefix, receipt line, payment line)`; the longest prefix wins (column «Типова кор.
/// рахунку»).
const INFER: &[(&str, &str, &str)] = &[
    ("10", "3205", "3260"),
    ("11", "3205", "3260"),
    ("12", "3205", "3260"),
    ("14", "3200", "3255"),
    ("15", "3205", "3260"),
    ("16", "3205", "3260"),
    ("183", "3230", "3275"),
    ("20", "3095", "3100"),
    ("21", "3095", "3100"),
    ("22", "3095", "3100"),
    ("23", "3095", "3100"),
    ("24", "3095", "3100"),
    ("25", "3095", "3100"),
    ("26", "3095", "3100"),
    ("27", "3095", "3100"),
    ("28", "3095", "3100"),
    ("286", "3205", "3190"),
    ("331", "3095", "3100"),
    ("332", "3095", "3100"),
    ("34", "3000", "3190"),
    ("35", "3200", "3255"),
    ("36", "3000", "3140"),
    ("37", "3095", "3190"),
    ("371", "3020", "3135"),
    ("372", "3095", "3190"),
    ("373", "3215", "3190"),
    ("374", "3035", "3190"),
    ("39", "3095", "3100"),
    ("40", "3300", "3345"),
    ("42", "3300", "3390"),
    ("45", "3340", "3345"),
    ("46", "3300", "3390"),
    ("48", "3010", "3190"),
    ("50", "3305", "3350"),
    ("52", "3305", "3350"),
    ("53", "3340", "3365"),
    ("55", "3305", "3350"),
    ("60", "3305", "3350"),
    ("61", "3305", "3350"),
    ("63", "3020", "3100"),
    (module_sdk_ledger::acc::TAXES.code(), "3005", "3115"),
    ("642", "3005", "3115"),
    ("65", "3095", "3110"),
    ("66", "3095", "3105"),
    ("671", "3095", "3355"),
    ("672", "3095", "3345"),
    ("68", "3095", "3190"),
    ("681", "3015", "3140"),
    ("684", "3095", "3360"),
    ("685", "3305", "3100"),
    ("70", "3000", "3190"),
    ("71", "3095", "3190"),
    ("712", "3205", "3190"),
    ("713", "3040", "3190"),
    ("715", "3035", "3190"),
    ("72", "3220", "3190"),
    ("73", "3215", "3190"),
    ("731", "3220", "3190"),
    ("732", "3025", "3190"),
    ("74", "3095", "3190"),
    ("741", "3200", "3190"),
    ("76", "3095", "3190"),
    ("9", "3095", "3190"),
    // Overhead costs (91) paid to suppliers are treated like administrative and selling expenses
    // (supplier_payments: Дт 63, 685, 20–28, 39, 9x; other: 94, 97).
    ("91", "3095", "3100"),
    ("92", "3095", "3100"),
    ("93", "3095", "3100"),
];

fn infer(corr: &str, receipt: bool) -> Option<&'static str> {
    INFER
        .iter()
        .filter(|(p, _, _)| corr.starts_with(p))
        .max_by_key(|(p, _, _)| p.len())
        .map(|(_, i, o)| if receipt { *i } else { *o })
}

/// A cash flow item of the catalog.
#[derive(Debug, Clone, Default)]
struct Item {
    code: String,
    name: String,
    kind: Option<CashFlowKind>,
    activity: Option<CashFlowActivity>,
    line_in: String,
    line_out: String,
    memo: String,
}

/// A contract behind the settlements and how the statement classified it.
#[derive(Debug, Clone)]
struct ContractInfo {
    name: String,
    /// `activity` of the card, empty when not set.
    declared: Option<CashFlowActivity>,
    nature: Nature,
}

struct Cache {
    org: Id,
    /// The end of the period: the settlements of a contract are taken up to it.
    to: NaiveDate,
    items: HashMap<String, Option<Item>>,
    contracts: BTreeMap<String, Option<ContractInfo>>,
    /// The use of the borrowed money of each contract, by the id of the contract.
    loan_uses: BTreeMap<String, InterestActivity>,
    codes: SubCodes,
}

impl Cache {
    /// The cash flow item of the subconto value `id` (`None` if the value names no item card); a
    /// value that is not an id, or a failed read, is an error.
    fn item(&mut self, ctx: &ReadCtx<'_>, id: &str) -> Result<Option<Item>> {
        if let Some(i) = self.items.get(id) {
            return Ok(i.clone());
        }
        let item = match ctx
            .catalog_item_opt(&Id::parse(id)?)?
            .filter(|c| c.catalog_type == CashFlowItem::CODE)
        {
            None => None,
            Some(c) => {
                let d = c.data_draft::<CashFlowItemData>().strict()?;
                Some(Item {
                    code: c.code.clone(),
                    name: c.name.clone(),
                    kind: d.kind,
                    activity: d.activity,
                    // saturate: for an item without its line of form 3, the line is inferred from
                    // the corresponding account (`l.is_empty()` in `direct`)
                    line_in: d.f3_line_in.unwrap_or_default(),
                    // saturate: the same for the payments
                    line_out: d.f3_line_out.unwrap_or_default(),
                    // saturate: an item that is not of a memo line of form 3
                    memo: d.memo.unwrap_or_default(),
                })
            }
        };
        self.items.insert(id.to_string(), item.clone());
        Ok(item)
    }

    fn new(org: &Id, to: NaiveDate) -> Cache {
        Cache {
            org: *org,
            to,
            items: HashMap::new(),
            contracts: BTreeMap::new(),
            loan_uses: BTreeMap::new(),
            codes: SubCodes::default(),
        }
    }

    /// The contract in the subconto of `account` with the nature of its settlements.
    fn contract(
        &mut self,
        ctx: &ReadCtx<'_>,
        chart: &Chart,
        account: &str,
        sub: &[Option<String>; 3],
    ) -> Result<Option<(String, ContractInfo)>> {
        let Some(index) = chart
            .get(account)
            .and_then(|a| a.subconto_index("contract"))
        else {
            return Ok(None);
        };
        let Some(id) = sub.get(index).cloned().flatten() else {
            return Ok(None);
        };
        if let Some(c) = self.contracts.get(&id) {
            return Ok(c.clone().map(|c| (id, c)));
        }
        let card = ctx
            .catalog_item_opt(&Id::parse(&id)?)?
            .filter(|c| c.catalog_type == Contract::CODE);
        let info = match card {
            Some(card) => {
                let declared = card.data_draft::<ContractData>().strict()?.activity;
                let nature = if matches!(
                    declared,
                    Some(CashFlowActivity::Investing | CashFlowActivity::Financing)
                ) {
                    Nature::Other
                } else {
                    self.nature(ctx, chart, &id, index)?
                };
                Some(ContractInfo {
                    name: card.name.clone(),
                    declared,
                    nature,
                })
            }
            None => None,
        };
        self.contracts.insert(id.clone(), info.clone());
        Ok(info.map(|c| (id, c)))
    }

    /// The activity of the interest paid on `account` (684) with the subconto `sub`: the use of the
    /// borrowed money on the card of its contract (МР № 433 п. 4.7.11, 4.33), operating if there is
    /// no contract or value.
    fn interest_activity(
        &mut self,
        ctx: &ReadCtx<'_>,
        chart: &Chart,
        account: &str,
        sub: &[Option<String>; 3],
    ) -> Result<InterestActivity> {
        let Some(id) = chart
            .get(account)
            .and_then(|a| a.subconto_index("contract"))
            .and_then(|i| sub.get(i).cloned().flatten())
        else {
            return Ok(InterestActivity::default());
        };
        if let Some(a) = self.loan_uses.get(&id) {
            return Ok(*a);
        }
        let card = match Id::parse(&id) {
            Ok(i) => ctx.catalog_item_opt(&i)?,
            // saturate: a subconto that is not an id names no card
            Err(_) => None,
        };
        let activity = match card {
            Some(c) if c.catalog_type == Contract::CODE => ContractLoanUse::of(&c)?,
            Some(_) | None => InterestActivity::default(),
        };
        self.loan_uses.insert(id, activity);
        Ok(activity)
    }

    /// What the settlements of the contract `id` (subconto position `index` of the settlement
    /// accounts) up to the end of the period correspond with (the cash and the VAT left aside).
    fn nature(
        &mut self,
        ctx: &ReadCtx<'_>,
        chart: &Chart,
        id: &str,
        index: usize,
    ) -> Result<Nature> {
        let (mut non_current, mut other) = (false, false);
        for root in CONTRACT_ROOTS {
            if ctx.account(root)?.is_none() {
                continue;
            }
            let mut sub_filter: [Option<String>; 3] = Default::default();
            sub_filter[index] = Some(id.to_string());
            let entries = ctx.gl_entries(&EntryQuery {
                org: Some(self.org),
                to: Some(self.to),
                account: Some((*root).to_string()),
                sub_filter,
                ..Default::default()
            })?;
            for e in entries {
                let g = &e.entry;
                for (own, own_sub, corr, corr_sub) in [
                    (&g.dr, &g.dr_sub, &g.cr, &g.cr_sub),
                    (&g.cr, &g.cr_sub, &g.dr, &g.dr_sub),
                ] {
                    let ours = own.starts_with(root)
                        && own_sub.get(index).cloned().flatten().as_deref() == Some(id);
                    if !ours
                        || is_cash(corr)
                        || CONTRACT_ROOTS.iter().any(|p| corr.starts_with(p))
                        || NATURE_NEUTRAL.iter().any(|p| corr.starts_with(p))
                    {
                        continue;
                    }
                    if NON_CURRENT.iter().any(|p| corr.starts_with(p))
                        || is_asset_sale(ctx, chart, &mut self.codes, corr, corr_sub)?
                    {
                        non_current = true;
                    } else {
                        other = true;
                    }
                }
            }
        }
        Ok(match (non_current, other) {
            (true, false) => Nature::NonCurrent,
            (true, true) => Nature::Mixed,
            _ => Nature::Other,
        })
    }

    /// The activity of the contract in the subconto of `account` for the cash flow statement: the
    /// activity on the card when it is investing or financing; otherwise investing for a contract
    /// of non-current assets only, and operating for any other.
    fn contract_activity(
        &mut self,
        ctx: &ReadCtx<'_>,
        chart: &Chart,
        account: &str,
        sub: &[Option<String>; 3],
    ) -> Result<CashFlowActivity> {
        Ok(match self.contract(ctx, chart, account, sub)? {
            Some((_, c)) => match (c.declared, c.nature) {
                (Some(a @ (CashFlowActivity::Investing | CashFlowActivity::Financing)), _) => a,
                (_, Nature::NonCurrent) => CashFlowActivity::Investing,
                (Some(CashFlowActivity::Operating) | None, Nature::Mixed | Nature::Other) => {
                    CashFlowActivity::Operating
                }
            },
            None => CashFlowActivity::Operating,
        })
    }

    /// Diagnostics of the contracts whose activity was derived from the substance of their
    /// settlements.
    fn contract_diagnostics(&self, out: &mut Vec<Diagnostic>) {
        for (id, c) in &self.contracts {
            let Some(c) = c else { continue };
            // saturate(own_value): the keys come from the cache of this call, and `contract` parsed
            // each one strictly (`Id::parse(&id)?`) before storing it
            let link = Id::parse(id).ok().map(|id| Link::Catalog {
                catalog_type: Contract::CODE.into(),
                id,
            });
            let d = match c.nature {
                Nature::NonCurrent => Notice::new(
                    N::CashFlowContractInvesting,
                    format!(
                        "Договір «{}»{}: розрахунки за ним стосуються лише необоротних активів, тому рух коштів за договором показано в інвестиційній діяльності (рядки 3205, 3260)",
                        c.name,
                        if c.declared == Some(CashFlowActivity::Operating) {
                            " позначено як операційний, але"
                        } else {
                            ""
                        }
                    ),
                )
                .cause("НП(С)БО 1, розд. I: придбання та реалізація необоротних активів — інвестиційна діяльність"),
                Nature::Mixed => Notice::new(
                    N::CashFlowContractMixed,
                    format!(
                        "Договір «{}»: розрахунки стосуються і необоротних активів, і інших поставок; рух коштів за договором віднесено до операційної діяльності",
                        c.name
                    ),
                )
                .cause("НП(С)БО 1, розд. I: придбання та реалізація необоротних активів — інвестиційна діяльність"),
                Nature::Other => continue,
            };
            out.push(
                match link {
                    Some(l) => d.link(l),
                    None => d,
                }
                .into(),
            );
        }
    }
}

/// A classified cash movement (for the diagnostics and the tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flow {
    pub line: String,
    pub amount: Amount,
    pub corr: String,
    pub recorder: Id,
}

/// All entries of the organization for the period (one query for the whole statement).
pub fn period_entries(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<StoredGlEntry>> {
    ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(from),
        to: Some(to),
        ..Default::default()
    })
}

/// Puts the cash flows «до початку обліку» ([`PreStartData::cash_flows`]) on their lines of form
/// № 3: each side on the line of its item (from the item card, as for a movement in the program,
/// with no corresponding account to infer it from), an item of kind `FX` on line 3410, and the
/// item's «у тому числі» line together with its line. Returns the net cash flow (received less
/// paid, with 3410), which the beginning of the year (3405) does not include. The rows were checked
/// when the document was posted (the item has the line of each of its sides, and there is no
/// internal transfer).
fn pre_start_flows(
    ctx: &ReadCtx<'_>,
    cache: &mut Cache,
    pre: &PreStartData,
    from: NaiveDate,
    col: &mut StatementColumn,
) -> Result<Amount> {
    let mut net = Amount::ZERO;
    for f in &pre.cash_flows {
        let item = cache.item(ctx, &f.item.to_string())?.ok_or_else(|| {
            Error::business(format!(
                "Обороти до початку обліку: статтю руху грошових коштів {} не знайдено",
                f.item
            ))
        })?;
        match item.kind {
            Some(CashFlowKind::Internal) => continue,
            Some(CashFlowKind::Fx) => col.add("3410", acc::OPENING, f.inflow - f.outflow),
            Some(CashFlowKind::Flow) | None => {
                for (amount, line, what) in [
                    (f.inflow, &item.line_in, "надходження"),
                    (f.outflow, &item.line_out, "витрачання"),
                ] {
                    if amount.is_zero() {
                        continue;
                    }
                    if line.is_empty() {
                        return Err(Error::business(format!(
                            "Обороти до початку обліку: у статті «{}» немає рядка форми № 3 для {}",
                            item.name, what
                        )));
                    }
                    col.add(line, acc::OPENING, amount);
                    if F3_MEMO_LINES
                        .iter()
                        .any(|(memo, base)| *memo == item.memo && base == line)
                    {
                        col.add(&item.memo, acc::OPENING, amount);
                    }
                }
            }
        }
        net += f.inflow - f.outflow;
    }
    if let Some(e) = pre
        .entries
        .iter()
        .find(|e| e.part == PreStartPart::CashFlows)
    {
        col.diagnostics.push(
            Notice::new(
                N::PreStartIncluded,
                format!(
                    "Включено рух коштів до початку обліку за {}–{} ({}): рядок 3405 — залишок коштів на {} (вступні залишки мінус цей рух)",
                    module_sdk_ledger::kernel::format_date_ua(from),
                    module_sdk_ledger::kernel::format_date_ua(e.to),
                    e.label,
                    module_sdk_ledger::kernel::format_date_ua(from),
                ),
            )
            .into(),
        );
    }
    Ok(net)
}

/// The net cash flow «до початку обліку» of `pre` (received less paid, including the effect of the
/// exchange rates; internal transfers are not a cash flow). The opening balances of the cash
/// include it, but the beginning of the year (3405) of form № 3 does not (this matters for control
/// X1 in a year whose «На початок» column of the balance sheet is the opening balances).
pub fn pre_start_net(
    ctx: &ReadCtx<'_>,
    org: &Id,
    to: NaiveDate,
    pre: &PreStartData,
) -> Result<Amount> {
    let mut cache = Cache::new(org, to);
    let mut net = Amount::ZERO;
    for f in &pre.cash_flows {
        let internal = cache
            .item(ctx, &f.item.to_string())?
            .is_some_and(|i| i.kind == Some(CashFlowKind::Internal));
        if !internal {
            net += f.inflow - f.outflow;
        }
    }
    Ok(net)
}

/// «Розрахунки за нарахованими відсотками» (Інструкція № 291): the interest paid is its debit.
const INTEREST_ACCOUNT: &str = module_sdk_ledger::acc::ACCRUED_INTEREST.code();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cash_accounts() {
        for a in ["301", "311", "312", "333", "334", "335", "351"] {
            assert!(is_cash(a), "{a}");
        }
        // грошові документи (331, 332) і поточні фінансові інвестиції (352) — не гроші
        for a in ["331", "332", "352", "361", "641"] {
            assert!(!is_cash(a), "{a}");
        }
    }

    #[test]
    fn inference_by_corresponding_account() {
        // Дт 311 Кт 361 без статті → 3000
        assert_eq!(infer("361", true), Some("3000"));
        assert_eq!(infer("631", false), Some("3100"));
        assert_eq!(infer("661", false), Some("3105"));
        assert_eq!(infer("651", false), Some("3110"));
        assert_eq!(infer("641", false), Some("3115"));
        assert_eq!(infer("681", true), Some("3015"));
        assert_eq!(infer("601", true), Some("3305"));
        assert_eq!(infer("671", false), Some("3355"));
        assert_eq!(infer("684", false), Some("3360"));
        assert_eq!(infer("152", false), Some("3260"));
        assert_eq!(infer("732", true), Some("3025"));
        assert_eq!(infer("91", false), Some("3100"));
        assert_eq!(infer("949", false), Some("3190"));
        assert_eq!(infer("00", true), None);
    }
}
