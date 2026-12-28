//! Exact values (hryvnias with kopecks) of the line forms from the general ledger: the balance
//! sheet from account balances on a date, the income statement from the turnovers of a period
//! without the closing entries against 79, the elements of operating expenses. The mapping comes
//! from the edition ([`crate::model::edition`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{ExpenseItemData, ItemData};
use module_sdk_ledger::deferrals::{DEFERRAL, DeferralData, WriteOffSchedule};
use module_sdk_ledger::gl::CorrQuery;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::AccountCard;
use module_sdk_ledger::typed::Account;
use module_sdk_ledger::year_frame::{MovementReads, PreStartData, PreStartPart, YearFrame};

mod pre_start_elements;

use pre_start_elements::PreStartElements;

use crate::model::edition::{
    BalanceSide, Edition, Element, MapRule, Rule, Side, SubFilter, TurnoverSign,
};
use crate::model::policy::StatementsPolicy;
use crate::rules::notices::StatementsNotice;
use module_sdk_ledger::closing::gl::acc;
use module_sdk_ledger::format::money;

/// Accounts deliberately outside the balance sheet (besides off-balance class 0): the auxiliary
/// account of opening balances (its balance ≠ 0 means unbalanced opening entries).
pub const EXCLUDED: &[&str] = &[module_sdk_ledger::acc::OPENING_BALANCES.code()];

/// Balance sheet line 1165 «Гроші та їх еквіваленти» (НП(С)БО 1, ф. № 1): the line of the cash
/// accounts, which [`StatementColumn::accounts_of`] lists.
pub const CASH_LINE: &str = "1165";

/// Contribution of one account to a line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Contribution {
    pub account: String,
    pub amount: Amount,
}

/// Exact values of a column of a line form (a date or a period).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatementColumn {
    pub values: BTreeMap<String, Amount>,
    pub contributions: BTreeMap<String, Vec<Contribution>>,
    /// Balance of the auxiliary account 00 (balance sheet only).
    pub opening_account: Amount,
    pub diagnostics: Vec<Diagnostic>,
}

impl StatementColumn {
    pub fn value(&self, line: &str) -> Amount {
        // saturate: a line with no contribution is zero
        self.values.get(line).copied().unwrap_or(Amount::ZERO)
    }

    /// The value of a line of the form the column belongs to.
    pub fn line<F: module_sdk_ledger::kernel::Form>(
        &self,
        line: &module_sdk_ledger::kernel::FormLine<F>,
    ) -> Amount {
        self.value(line.as_str())
    }

    pub fn add(&mut self, line: &str, account: &str, amount: Amount) {
        if amount.is_zero() {
            return;
        }
        *self.values.entry(line.to_string()).or_default() += amount;
        let list = self.contributions.entry(line.to_string()).or_default();
        match list.iter_mut().find(|c| c.account == account) {
            Some(c) => c.amount += amount,
            None => list.push(Contribution {
                account: account.to_string(),
                amount,
            }),
        }
    }

    /// Accounts contributing to a line, sorted.
    pub fn accounts_of(&self, line: &str) -> Vec<&Contribution> {
        let mut v: Vec<&Contribution> =
            self.contributions.get(line).into_iter().flatten().collect();
        v.sort_by(|a, b| a.account.cmp(&b.account));
        v
    }
}

/// A derived kind for the subconto filter of a map rule: the contract (subconto `contract`) is a
/// bank credit, with the code [`BANK_CREDIT_CODE`]. НП(С)БО 25 розд. II п. 2.23, розд. III п. 1.11:
/// «Зобов'язання за кредитами банків наводяться у балансі з урахуванням належної на кінець звітного
/// періоду до сплати суми процентів за їх користування», so the interest on 684 of such a contract
/// goes to line 1600 with the credit.
pub const BANK_CREDIT_KIND: &str = "bank_credit";
/// The code that [`BANK_CREDIT_KIND`] gives a bank credit contract.
pub const BANK_CREDIT_CODE: &str = "BANK";
/// Bank credit accounts (Інструкція № 291: 501–504 довгострокові, 601–604 короткострокові кредити
/// банків; 505, 506, 605, 606 — інші позики).
pub const BANK_CREDIT_ACCOUNTS: &[&str] = &[
    module_sdk_ledger::acc::LONG_TERM_BANK_LOANS_UAH.code(),
    module_sdk_ledger::acc::LONG_TERM_BANK_LOANS_FOREIGN.code(),
    module_sdk_ledger::acc::DEFERRED_LONG_TERM_BANK_LOANS_UAH.code(),
    module_sdk_ledger::acc::DEFERRED_LONG_TERM_BANK_LOANS_FOREIGN.code(),
    module_sdk_ledger::acc::SHORT_TERM_BANK_LOANS_UAH.code(),
    module_sdk_ledger::acc::SHORT_TERM_BANK_LOANS_FOREIGN.code(),
    module_sdk_ledger::acc::DEFERRED_SHORT_TERM_BANK_LOANS_UAH.code(),
    module_sdk_ledger::acc::DEFERRED_SHORT_TERM_BANK_LOANS_FOREIGN.code(),
];

/// A derived kind for the subconto filter of a map rule: the kind of the item (subconto `item`),
/// that is, `PRODUCT`, `GOODS`, … from the field `kind` of the catalog `item`. Finished products
/// passed to a commission agent (283) remain finished products and go to line 1103 of form № 1, not
/// to 1104 «Товари» (НП(С)БО 9 п. 6: готова продукція — «що виготовлена на підприємстві», товари —
/// «придбані (отримані)»).
pub const ITEM_KIND: &str = "item_kind";

/// The bank credit contracts of an organization up to `date`: the contracts (subconto `contract`)
/// with any turnover on [`BANK_CREDIT_ACCOUNTS`], including opening balances. The contract of a
/// loan repaid before the balance date remains a bank credit for the interest still due.
pub fn bank_credit_contracts(
    ctx: &dyn PostingReads,
    org: &Id,
    date: NaiveDate,
) -> Result<BTreeSet<String>> {
    let chart = ctx.chart()?;
    let mut out = BTreeSet::new();
    let start = dates::FIRST_ACCEPTED;
    for account in BANK_CREDIT_ACCOUNTS {
        let Some(i) = chart
            .get(account)
            .and_then(|a| a.subconto_index("contract"))
        else {
            continue;
        };
        for r in ctx.account_turnovers(
            org,
            &AccountQuery::new(account).by_subconto(i + 1),
            start,
            date,
        )? {
            if (r.dr.is_zero() && r.cr.is_zero()) || r.account != *account {
                continue;
            }
            if let Some(id) = r.sub.get(i).cloned().flatten() {
                out.insert(id);
            }
        }
    }
    Ok(out)
}

/// Codes of catalog items used as subconto values (`tax` → `profit_tax`, `term` → `long`), cached.
#[derive(Default)]
pub struct SubCodes {
    cache: HashMap<String, Option<String>>,
    /// Bank credit contracts for [`BANK_CREDIT_KIND`] ([`bank_credit_contracts`]); if `None`, they
    /// are not computed and the derived kind matches nothing.
    bank_credit: Option<BTreeSet<String>>,
}

impl SubCodes {
    /// Codes that also resolve [`BANK_CREDIT_KIND`] when the edition filters on it.
    pub fn for_balance(
        ctx: &dyn PostingReads,
        org: &Id,
        date: NaiveDate,
        ed: &Edition,
    ) -> Result<Self> {
        let uses = ed
            .map
            .iter()
            .any(|r| r.sub.as_ref().is_some_and(|f| f.kind == BANK_CREDIT_KIND));
        Ok(SubCodes {
            cache: HashMap::new(),
            bank_credit: if uses {
                Some(bank_credit_contracts(ctx, org, date)?)
            } else {
                None
            },
        })
    }

    /// The code of the card that a subconto value refers to. Returns `None` for a value that is not
    /// a card id (a code from a list); a failed read is an error.
    pub fn code(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        id: &str,
    ) -> Result<Option<String>> {
        if let Some(c) = self.cache.get(id) {
            return Ok(c.clone());
        }
        let code = match Id::parse(id) {
            Ok(i) => ctx.catalog_item_opt(&i)?.map(|item| item.code),
            // saturate: a subconto value that is a code of a list, not an id, names no card
            Err(_) => None,
        };
        self.cache.insert(id.to_string(), code.clone());
        Ok(code)
    }

    /// Code of the subconto of `kind` in `sub` of `account`.
    pub fn of(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        chart: &Chart,
        account: &str,
        sub: &[Option<String>; 3],
        kind: &str,
    ) -> Result<Option<String>> {
        let value = |kind: &str| {
            chart
                .get(account)
                .and_then(|a| a.subconto_index(kind))
                .and_then(|i| sub.get(i))
                .and_then(Option::as_ref)
        };
        if kind == BANK_CREDIT_KIND {
            let Some(id) = value("contract") else {
                return Ok(None);
            };
            return Ok(self
                .bank_credit
                .as_ref()
                .is_some_and(|set| set.contains(id))
                .then(|| BANK_CREDIT_CODE.to_string()));
        }
        if kind == ITEM_KIND {
            return match value("item") {
                Some(id) => self.item_kind(ctx, id),
                None => Ok(None),
            };
        }
        match value(kind) {
            Some(id) => self.code(ctx, id),
            None => Ok(None),
        }
    }

    /// The kind of the item `id` ([`ITEM_KIND`]), cached.
    fn item_kind(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        id: &str,
    ) -> Result<Option<String>> {
        let key = format!("{ITEM_KIND}:{id}");
        if let Some(c) = self.cache.get(&key) {
            return Ok(c.clone());
        }
        let kind = match Id::parse(id) {
            Ok(i) => match ctx.catalog_item_opt(&i)? {
                Some(item) => item.data_draft::<ItemData>().strict()?.kind,
                None => None,
            }
            .map(|k| k.code().to_string()),
            // saturate: a subconto value that is not an id names no item
            Err(_) => None,
        };
        self.cache.insert(key, kind.clone());
        Ok(kind)
    }

    pub fn matches(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        chart: &Chart,
        account: &str,
        sub: &[Option<String>; 3],
        filter: &SubFilter,
    ) -> Result<bool> {
        Ok(self
            .of(ctx, chart, account, sub, &filter.kind)?
            .is_some_and(|c| filter.codes.contains(&c)))
    }
}

fn starts_any(account: &str, prefixes: &[String]) -> bool {
    prefixes.iter().any(|p| account.starts_with(p.as_str()))
}

/// Formula and result lines computed from the other lines: the pure rule lives in
/// [`crate::domain::formulas`].
pub use crate::domain::formulas::apply_formulas;

/// Subconto kinds that break down turnovers rather than balances: a balance is never split by them
/// (the cash flow item of a bank account is not a separate debtor or creditor).
const TURNOVER_ANALYTICS: &[&str] = &[
    "cash_flow_item",
    "equity_movement",
    "expense_item",
    "income_item",
];

/// Whether the balance of `account` has to be split by subconto, and by how many levels. It is
/// split when the rule maps the debit and credit parts to different lines (debtors and creditors of
/// one account are not netted), or a rule or a memo line filters by subconto.
pub fn needs_split(ed: &Edition, chart: &Chart, account: &str) -> Option<usize> {
    let a = chart.get(account)?;
    let levels = a
        .subconto
        .iter()
        .take_while(|k| !TURNOVER_ANALYTICS.contains(&k.as_str()))
        .count();
    if levels == 0 {
        return None;
    }
    let base = ed.map_rule(account, |_| None);
    let by_rule =
        base.is_some_and(|r| r.dr_line != r.cr_line) || !ed.map_sub_kinds(account).is_empty();
    let by_memo = ed.lines.iter().any(|l| {
        l.rules.iter().any(|r| match r {
            Rule::Balance {
                accounts,
                sub: Some(_),
                ..
            } => starts_any(account, accounts),
            Rule::Balance { sub: None, .. } | Rule::Turnover { .. } | Rule::Element { .. } => false,
        })
    });
    (by_rule || by_memo).then_some(levels)
}

/// One part of a balance: a leaf account (with subconto when split) and its debit or credit.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub account: String,
    pub sub: [Option<String>; 3],
    pub dr: Amount,
    pub cr: Amount,
}

/// Balance parts at the end of `date`: leaf accounts, split by subconto where the edition maps
/// the debit and the credit parts to different lines or filters by subconto.
pub fn balance_parts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    date: NaiveDate,
    ed: &Edition,
) -> Result<Vec<Part>> {
    balance_parts_by(ctx, date, ed, &|q, at| ctx.account_balance(org, q, at))
}

/// The account balances of an organization at a bound, as [`ReadCtx::account_balance`] returns
/// them: either the query itself or the month-end balances that a check rule reads once
/// ([`module_sdk_ledger::CheckCtx::account_balance`]).
pub type Balances<'f> = dyn Fn(&AccountQuery, MomentBound) -> Result<Vec<AccBalanceRow>> + 'f;

/// [`balance_parts`] with the balances of `balance`.
fn balance_parts_by(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    date: NaiveDate,
    ed: &Edition,
    balance: &Balances<'_>,
) -> Result<Vec<Part>> {
    let at = MomentBound::end_of_day(date);
    let chart = ctx.chart()?;
    let mut parts: Vec<Part> = Vec::new();
    let mut split_done: BTreeSet<String> = BTreeSet::new();
    for row in balance(&AccountQuery::new(""), at)? {
        match needs_split(ed, &chart, &row.account) {
            // An active-passive account comes back as several expanded rows, so query it only once.
            Some(_) if split_done.contains(&row.account) => {}
            Some(levels) => {
                split_done.insert(row.account.clone());
                parts.extend(
                    balance(&AccountQuery::new(&row.account).by_subconto(levels), at)?
                        .into_iter()
                        .filter(|r| r.account == row.account)
                        .map(|r| Part {
                            account: r.account,
                            sub: r.sub,
                            dr: r.dr,
                            cr: r.cr,
                        }),
                )
            }
            None => parts.push(Part {
                account: row.account,
                sub: row.sub,
                dr: row.dr,
                cr: row.cr,
            }),
        }
    }
    Ok(parts)
}

pub fn signed_by(normal: Side, dr: Amount, cr: Amount) -> Amount {
    match normal {
        Side::Dr => dr - cr,
        Side::Cr => cr - dr,
    }
}

/// The balance of a deferral account (39) by the schedules of its objects.
struct DeferralTerms {
    /// Written off later than twelve months after the balance date.
    non_current: Amount,
    /// The balance of the objects without a schedule and of the entries that name no object: all of
    /// it stays in the current assets.
    unscheduled: Amount,
}

/// The balance of `account` at the end of `date` by the schedules of its deferral objects
/// ([`WriteOffSchedule`]). The expense items of one object are one amount: a share may be written off under another item than the payment.
fn deferral_terms(
    ctx: &dyn PostingReads,
    chart: &Chart,
    account: &str,
    date: NaiveDate,
    balance: &Balances<'_>,
) -> Result<DeferralTerms> {
    let mut out = DeferralTerms {
        non_current: Amount::ZERO,
        unscheduled: Amount::ZERO,
    };
    let Some(at) = chart.get(account).and_then(|a| a.subconto_index(DEFERRAL)) else {
        return Ok(out);
    };
    let mut objects: BTreeMap<Option<String>, Amount> = BTreeMap::new();
    for r in balance(
        &AccountQuery::new(account).by_subconto(at + 1),
        MomentBound::end_of_day(date),
    )? {
        if r.account == account {
            *objects.entry(r.sub.get(at).cloned().flatten()).or_default() += r.dr - r.cr;
        }
    }
    for (object, amount) in objects {
        if !amount.is_positive() {
            continue;
        }
        let card = match module_sdk_ledger::stored_id(object.as_deref(), "об'єкт розподілу в часі")?
        {
            Some(id) => ctx.catalog_item_opt(&id)?,
            None => None,
        };
        let schedule = match card {
            Some(item) => WriteOffSchedule::of(&item.data::<DeferralData>()?),
            None => None,
        };
        match schedule {
            Some(s) => out.non_current += s.non_current(amount, date),
            None => out.unscheduled += amount,
        }
    }
    Ok(out)
}

/// Balance sheet values at the end of `date` by the edition `ed`.
pub fn balance(
    ctx: &dyn PostingReads,
    org: &Id,
    date: NaiveDate,
    ed: &Edition,
) -> Result<StatementColumn> {
    balance_by(ctx, org, date, ed, &|q, at| ctx.account_balance(org, q, at))
}

/// [`balance`] with the balances read by `balance` (the values are the same; only their source
/// differs).
pub fn balance_by(
    ctx: &dyn PostingReads,
    org: &Id,
    date: NaiveDate,
    ed: &Edition,
    balance: &Balances<'_>,
) -> Result<StatementColumn> {
    let mut sheet = BalanceSheet {
        ctx,
        org,
        date,
        ed,
        balance,
        chart: ctx.chart()?,
        codes: SubCodes::for_balance(ctx, org, date, ed)?,
        col: StatementColumn::default(),
        unscheduled: BTreeMap::new(),
        negative: BTreeMap::new(),
    };
    let parts = balance_parts_by(ctx, date, ed, balance)?;
    let mut provisional = Provisional::default();
    for p in &parts {
        sheet.add_part(p, &mut provisional)?;
    }
    sheet.add_memo_lines(&parts)?;
    for l in ed.value_lines() {
        sheet.col.values.entry(l.code.clone()).or_default();
    }
    apply_formulas(&ed.lines, &mut sheet.col.values);
    provisional.refuse(ed)?;
    sheet.warn()?;
    Ok(sheet.col)
}

/// The balance sheet at the end of `date` as its lines are filled.
struct BalanceSheet<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    date: NaiveDate,
    ed: &'a Edition,
    balance: &'a Balances<'a>,
    chart: Chart,
    codes: SubCodes,
    col: StatementColumn,
    /// The balances of the deferral accounts without a schedule, by account.
    unscheduled: BTreeMap<String, Amount>,
    /// The credit balances of the active accounts, by account.
    negative: BTreeMap<String, Amount>,
}

/// The balances taken by the map rules that no edition should need: the fallback rules of a class
/// (by account, with the line) and the rules with a remark (by prefix).
#[derive(Default)]
struct Provisional {
    fallback: BTreeMap<String, (String, Amount)>,
    remarks: BTreeMap<String, Amount>,
}

impl Provisional {
    fn add(&mut self, rule: &MapRule, account: &str, line: &str, amount: Amount) {
        if rule.fallback {
            self.fallback
                .entry(account.to_string())
                .or_insert((line.to_string(), Amount::ZERO))
                .1 += amount;
        }
        if rule.diagnostic.is_some() {
            *self.remarks.entry(rule.prefix.clone()).or_default() += amount;
        }
    }

    fn refuse(&self, ed: &Edition) -> Result<()> {
        // A balance taken by the fallback rule of a class is unreachable: every account of the chart
        // without sub-accounts has its own rule
        // (`unit::edition::every_balance_leaf_is_mapped_explicitly`), and the chart has no method to
        // add an account.
        if let Some((account, (line, _))) = self.fallback.iter().find(|(_, (_, a))| !a.is_zero()) {
            return Err(Error::internal(format!(
                "рахунок {account} узято резервним правилом класу (рядок {line}) мапи видання {}",
                ed.id()
            )));
        }
        // A balance taken by a map rule with a remark is unreachable: no edition has a rule with a
        // remark (`MapRule::diagnostic`).
        if let Some((prefix, _)) = self.remarks.iter().find(|(_, a)| !a.is_zero()) {
            return Err(Error::internal(format!(
                "правило мапи видання {} для {prefix} має примітку, якої видання не мають",
                ed.id()
            )));
        }
        Ok(())
    }
}

impl BalanceSheet<'_> {
    /// Puts a part of a balance on its lines by the map of the edition.
    fn add_part(&mut self, p: &Part, provisional: &mut Provisional) -> Result<()> {
        let account = self.chart.get(&p.account);
        if account.is_some_and(|a| a.off_balance) {
            return Ok(());
        }
        let active = account.is_some_and(|a| a.kind == AccountKind::Active);
        if EXCLUDED.contains(&p.account.as_str()) {
            self.col.opening_account += p.dr - p.cr;
            return Ok(());
        }
        let ed = self.ed;
        let rule = ed.try_map_rule(&p.account, |kind| {
            self.codes
                .of(self.ctx, &self.chart, &p.account, &p.sub, kind)
        })?;
        let Some(rule) = rule else {
            return Err(Error::business(format!(
                "Рахунок {} не має рядка в мапі видання {}: перенесіть його залишок на рахунок плану рахунків або додайте правило в мапу",
                p.account,
                ed.id()
            )));
        };

        for (line, dr, cr) in [
            (&rule.dr_line, p.dr, Amount::ZERO),
            (&rule.cr_line, Amount::ZERO, p.cr),
        ] {
            if dr.is_zero() && cr.is_zero() {
                continue;
            }
            let mut amount = signed_by(ed.normal_side(line)?, dr, cr);
            if let Some(non_current) = &rule.non_current
                && dr.is_positive()
            {
                amount -= self.add_non_current(&p.account, non_current, amount)?;
            }
            self.col.add(line, &p.account, amount);
            provisional.add(rule, &p.account, line, amount);
        }

        // A credit balance of an active account of classes 1–6 mapped to a single asset line (28,
        // 20 …) is a negative asset.
        if active
            && p.account.starts_with(|class| matches!(class, '1'..='6'))
            && rule.dr_line == rule.cr_line
            && p.cr > p.dr
            && ed.line(&rule.dr_line).is_some_and(|l| l.normal == Side::Dr)
        {
            *self.negative.entry(p.account.clone()).or_default() += p.cr - p.dr;
        }
        Ok(())
    }

    /// НП(С)БО 1 розд. I п. 3: what is written off later than twelve months after the balance date
    /// is a non-current asset. Returns the part moved to the line `line`.
    fn add_non_current(&mut self, account: &str, line: &str, amount: Amount) -> Result<Amount> {
        let terms = deferral_terms(self.ctx, &self.chart, account, self.date, self.balance)?;
        let later = terms.non_current.min_of(amount);
        self.col.add(line, account, later);
        if terms.unscheduled.is_positive() {
            *self.unscheduled.entry(account.to_string()).or_default() += terms.unscheduled;
        }
        Ok(later)
    }

    /// Memo and helper lines have their own balance rules.
    fn add_memo_lines(&mut self, parts: &[Part]) -> Result<()> {
        for l in &self.ed.lines {
            for rule in &l.rules {
                if let Rule::Balance {
                    accounts,
                    exclude,
                    side,
                    sub,
                } = rule
                {
                    let taken = parts.iter().filter(|p| {
                        starts_any(&p.account, accounts) && !starts_any(&p.account, exclude)
                    });
                    for p in taken {
                        if let Some(f) = sub
                            && !self
                                .codes
                                .matches(self.ctx, &self.chart, &p.account, &p.sub, f)?
                        {
                            continue;
                        }
                        let (dr, cr) = match side {
                            BalanceSide::Dr => (p.dr, Amount::ZERO),
                            BalanceSide::Cr => (Amount::ZERO, p.cr),
                            BalanceSide::Net => (p.dr, p.cr),
                        };
                        self.col
                            .add(&l.code, &p.account, signed_by(l.normal, dr, cr));
                    }
                }
            }
        }
        Ok(())
    }

    fn warn(&mut self) -> Result<()> {
        for (account, amount) in std::mem::take(&mut self.unscheduled) {
            self.col.diagnostics.push(Diagnostic::from(
            Notice::new(
                StatementsNotice::DeferredWithoutTerm,
                format!(
                    "Рахунок {account}: {} на {} без строку списання — уся сума в оборотних активах",
                    money(amount),
                    module_sdk_ledger::kernel::format_date_ua(self.date)
                ),
            )
            .cause("Частину, яку спишуть пізніше ніж через 12 місяців після дати балансу, показують у рядку 1090 (НП(С)БО 1 розд. I п. 3); програма рахує її за карткою «Об'єкт розподілу в часі»"),
        ));
        }
        for (account, amount) in std::mem::take(&mut self.negative) {
            self.col.diagnostics.push(Diagnostic::from(
                Notice::new(
                    StatementsNotice::NegativeAssetBalance,
                    format!(
                        "Рахунок {account} має кредитове сальдо {} на {}: від'ємний залишок активу",
                        money(amount),
                        module_sdk_ledger::kernel::format_date_ua(self.date)
                    ),
                )
                .cause(
                    "Списано більше, ніж надійшло, або документи проведено не в тій послідовності",
                )
                .link(Link::Report {
                    code: AccountCard::CODE.into(),
                    params: crate::reports::drill::account_card_params(
                        self.org,
                        dates::first_day_of_year(self.date),
                        self.date,
                        &Account::parse(&account, &self.chart)?,
                    ),
                }),
            ));
        }
        Ok(())
    }
}

/// Income statement values for `from..=to` by the edition `ed`. Turnovers against class 79 (the
/// closing entries) are ignored, so the statement is the same before and after the closing.
pub fn income(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    ed: &Edition,
    policy: &StatementsPolicy,
) -> Result<StatementColumn> {
    let has_elements = ed
        .lines
        .iter()
        .any(|l| l.rules.iter().any(|r| matches!(r, Rule::Element { .. })));
    let mut statement = IncomeStatement {
        ctx,
        org,
        from,
        to,
        chart: ctx.chart()?,
        codes: SubCodes::default(),
        pre: pre_start_of(ctx, org, from, to)?,
        col: StatementColumn::default(),
    };
    let elements = if has_elements {
        statement.elements(policy)?
    } else {
        Vec::new()
    };
    for l in ed.value_lines() {
        statement.col.values.entry(l.code.clone()).or_default();
        for rule in &l.rules {
            match rule {
                Rule::Turnover {
                    accounts,
                    exclude,
                    sign,
                    sub,
                    corr,
                    exclude_corr,
                    exclude_sub,
                } => {
                    let rule = TurnoverRule {
                        line: &l.code,
                        exclude,
                        sign: *sign,
                        sub: sub.as_ref(),
                        corr,
                        exclude_corr,
                        exclude_sub: exclude_sub.as_ref(),
                    };
                    for prefix in accounts {
                        if ctx.account(prefix)?.is_some() {
                            statement.add_movements(&rule, prefix)?;
                            statement.add_pre_start(&rule, prefix)?;
                        }
                    }
                }
                Rule::Element { element } => {
                    for (_, account, v) in elements.iter().filter(|(e, _, _)| e == element) {
                        statement.col.add(&l.code, account, *v);
                    }
                }
                Rule::Balance { .. } => {}
            }
        }
    }
    apply_formulas(&ed.lines, &mut statement.col.values);
    let note = statement.pre_start_note();
    statement.col.diagnostics.extend(note);
    Ok(statement.col)
}

/// The income statement of `from..=to` as its lines are filled.
struct IncomeStatement<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    from: NaiveDate,
    to: NaiveDate,
    chart: Chart,
    codes: SubCodes,
    /// The data «до початку обліку» of the year: the turnovers of classes 7–9 from 1 January to the
    /// day before the start of the books.
    pre: Option<PreStartData>,
    col: StatementColumn,
}

/// The rule of a line that takes turnovers ([`Rule::Turnover`]).
struct TurnoverRule<'r> {
    line: &'r str,
    exclude: &'r [String],
    sign: TurnoverSign,
    sub: Option<&'r SubFilter>,
    corr: &'r [String],
    exclude_corr: &'r [String],
    exclude_sub: Option<&'r SubFilter>,
}

impl TurnoverRule<'_> {
    fn signed(&self, dr: Amount, cr: Amount) -> Amount {
        match self.sign {
            TurnoverSign::Income => cr - dr,
            TurnoverSign::Expense => dr - cr,
        }
    }

    /// The closing entries against 79 are never taken.
    fn takes_corr(&self, corr: &str) -> bool {
        !corr.starts_with(acc::RESULT)
            && (self.corr.is_empty() || starts_any(corr, self.corr))
            && !starts_any(corr, self.exclude_corr)
    }
}

impl IncomeStatement<'_> {
    /// The elements of the operating expenses, with those of the months before the start.
    fn elements(&mut self, policy: &StatementsPolicy) -> Result<Vec<(Element, String, Amount)>> {
        let mut elements = expense_elements(self.ctx, self.org, self.from, self.to, policy)?;
        match &self.pre {
            Some(pre) => {
                let before = PreStartElements::of(self.ctx, pre, policy)?;
                self.col.diagnostics.extend(before.note().map(Into::into));
                elements.extend(before.elements());
            }
            // The data before the start have no correspondence, so there is no nature to compare
            // with.
            None => self.compare_with_nature(&elements, policy)?,
        }
        Ok(elements)
    }

    /// Warns when the social charges of section III differ from those by the nature of the entries.
    fn compare_with_nature(
        &mut self,
        elements: &[(Element, String, Amount)],
        policy: &StatementsPolicy,
    ) -> Result<()> {
        let social: Amount = elements
            .iter()
            .filter(|(e, _, _)| *e == Element::Social)
            .map(|(_, _, v)| *v)
            .sum();
        let expected = social_by_nature(self.ctx, self.org, self.from, self.to, policy)?;
        if social != expected {
            self.col.diagnostics.push(
                Diagnostic::from(Notice::new(
                    StatementsNotice::ElementsMatchNature,
                    format!(
                        "Відрахування на соціальні заходи за елементами (ряд. 2510) {} не дорівнюють ЄСВ, віднесеному на витрати, разом з ЄСВ-частиною нарахованого забезпечення — {} (різниця {})",
                        money(social),
                        money(expected),
                        money(social - expected)
                    ),
                )
                .cause("Частину внеску записано на елемент «Витрати на оплату праці» (81) чи інший, або витрату на соціальні заходи — не з Кт 65 / ЄСВ-частини забезпечення (Кт 471)")),
            );
        }
        Ok(())
    }

    /// The movements of the period on the accounts under `prefix`: the opening entries are no income
    /// nor expense.
    fn add_movements(&mut self, rule: &TurnoverRule<'_>, prefix: &str) -> Result<()> {
        let mut q = CorrQuery::new(prefix, self.from, self.to);
        if rule.sub.is_some() || rule.exclude_sub.is_some() {
            q = q.by_subconto(3);
        }
        for r in self.ctx.movement_turnovers_by_subconto(self.org, &q)? {
            if !rule.takes_corr(r.corr())
                || starts_any(r.account(), rule.exclude)
                || !self.matches(rule, r.account(), r.sub())?
            {
                continue;
            }
            self.col
                .add(rule.line, r.account(), rule.signed(r.dr(), r.cr()));
        }
        Ok(())
    }

    /// The turnovers before the start. They have no correspondence, so a rule that selects by it (the
    /// lines of class 4) takes none of them.
    fn add_pre_start(&mut self, rule: &TurnoverRule<'_>, prefix: &str) -> Result<()> {
        let Some(pre) = self.pre.as_ref().filter(|_| rule.corr.is_empty()) else {
            return Ok(());
        };
        for t in &pre.turnovers {
            if !t.account.starts_with(prefix) || starts_any(&t.account, rule.exclude) {
                continue;
            }
            if let Some(f) = rule.sub
                && !self
                    .codes
                    .matches(self.ctx, &self.chart, &t.account, &t.subs, f)?
            {
                continue;
            }
            self.col.add(rule.line, &t.account, rule.signed(t.dr, t.cr));
        }
        Ok(())
    }

    fn matches(
        &mut self,
        rule: &TurnoverRule<'_>,
        account: &str,
        sub: &[Option<String>; 3],
    ) -> Result<bool> {
        if let Some(f) = rule.exclude_sub
            && self.codes.matches(self.ctx, &self.chart, account, sub, f)?
        {
            return Ok(false);
        }
        match rule.sub {
            Some(f) => self.codes.matches(self.ctx, &self.chart, account, sub, f),
            None => Ok(true),
        }
    }

    fn pre_start_note(&self) -> Option<Diagnostic> {
        let entry = self
            .pre
            .as_ref()?
            .entries
            .iter()
            .find(|e| e.part == PreStartPart::Turnovers)?;
        Some(
            Notice::new(
                StatementsNotice::PreStartIncluded,
                format!(
                    "Включено обороти до початку обліку за {}–{} ({})",
                    module_sdk_ledger::kernel::format_date_ua(self.from),
                    module_sdk_ledger::kernel::format_date_ua(entry.to),
                    entry.label
                ),
            )
            .into(),
        )
    }
}

/// The diagnostic code of the rule `statements.elements_match_nature`: the code of
/// [`crate::rules::notices::StatementsNotice::ElementsMatchNature`], which the package rule refers
/// to (`invariants::package_rules`).
pub const ELEMENTS_MATCH_NATURE: &str = "statements.elements_match_nature";

/// The social charges of `from..=to` computed from the nature of the entries, the other path to
/// line 2510 («Елемент витрат за природою»; МР № 433 п. 3.37). They are the contributions charged
/// to expenses (Кт 65 against class 82 or a function account: 23, 24, 91–94; not 471, because the
/// ESV of vacation pay paid from the provision was already an expense when the provision was
/// charged; not 15, which is capitalized) plus the ESV part of the provision: Дт 82 Кт 47 under the
/// scheme «класи 8 і 9», or Дт 23 / 91–94 Кт 47 with an expense item of the element 82 under the
/// scheme «лише клас 9». Transfers between the cost accounts are not credits of 65 or 47, so
/// internal turnover is not included.
pub fn social_by_nature(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    policy: &StatementsPolicy,
) -> Result<Amount> {
    let excluded = |account: &str| {
        policy
            .excluded_accounts()
            .iter()
            .any(|p| account.starts_with(p.code()))
    };
    let expense = |corr: &str| {
        corr.starts_with(module_sdk_ledger::acc::SOCIAL_CONTRIBUTIONS.code())
            || (ELEMENT_COST_ACCOUNTS.iter().any(|p| corr.starts_with(p)) && !excluded(corr))
    };
    let mut sum = Amount::ZERO;
    if ctx
        .account(module_sdk_ledger::acc::INSURANCE_SETTLEMENTS.code())?
        .is_some()
    {
        for r in ctx.corr_turnovers(
            org,
            module_sdk_ledger::acc::INSURANCE_SETTLEMENTS.code(),
            from,
            to,
        )? {
            if expense(&r.corr) {
                sum += r.cr;
            }
        }
    }
    if ctx
        .account(module_sdk_ledger::acc::SOCIAL_CONTRIBUTIONS.code())?
        .is_some()
    {
        for r in ctx.corr_turnovers(
            org,
            module_sdk_ledger::acc::SOCIAL_CONTRIBUTIONS.code(),
            from,
            to,
        )? {
            if r.corr
                .starts_with(module_sdk_ledger::acc::PROVISIONS.code())
            {
                sum += r.dr;
            }
        }
    }
    for (item, amount) in provisions_of_costs(ctx, org, from, to, &excluded)? {
        if item.is_some_and(|e| e.starts_with("82")) {
            sum += amount;
        }
    }
    Ok(sum)
}

/// The provisions charged to the function accounts (Дт 23, 24, 91–94 Кт 47), with the element of
/// their expense item.
fn provisions_of_costs(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    excluded: &dyn Fn(&str) -> bool,
) -> Result<Vec<(Option<String>, Amount)>> {
    let mut out = Vec::new();
    let chart = ctx.chart()?;
    let mut items = ItemElements::default();
    for prefix in ELEMENT_COST_ACCOUNTS {
        if ctx.account(prefix)?.is_none() {
            continue;
        }
        let q = CorrQuery::new(prefix, from, to).by_subconto(3);
        for r in ctx.corr_turnovers_by_subconto(org, &q)? {
            if !r
                .corr
                .starts_with(module_sdk_ledger::acc::PROVISIONS.code())
                || excluded(&r.account)
            {
                continue;
            }
            let item = module_sdk_ledger::costs::sub_of(&chart, &r.account, &r.sub, "expense_item");
            out.push((items.of(ctx, item.as_ref())?, r.dr));
        }
    }
    Ok(out)
}

/// The data «до початку обліку» that a column `from..=to` of a form of turnovers includes: the
/// column starts on 1 January of a year whose books started later
/// ([`module_sdk_ledger::year_frame::YearFrame::mid_year`]) and reaches the day before the start.
/// The data are a single total for those months, so a column that ends before the start (the first
/// quarter when the books start in July) cannot take a part of them: it stays without them, under
/// the warning
/// `mid_year`. Returns `None` if there is nothing to include.
pub fn pre_start_of(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Option<PreStartData>> {
    pre_start_covering(ctx, org, from, to, &PreStartPart::Turnovers)
}

/// [`pre_start_of`] for the data of `part`: the data «до початку обліку» that a column `from..=to`
/// includes when something of `part` has been entered (the cash flows for form № 3, the turnovers
/// for the forms of turnovers). Returns `None` if there is nothing to include.
pub fn pre_start_covering(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    part: &PreStartPart,
) -> Result<Option<PreStartData>> {
    let frame = YearFrame::of_date(ctx, org, to)?;
    let Some((first, last)) = frame.pre_start_range() else {
        return Ok(None);
    };
    if from != first || to < last {
        return Ok(None);
    }
    let data = frame.pre_start(ctx)?;
    Ok(data.has(part).then_some(data))
}

/// Accounts of class 8 «Витрати за елементами» and their elements (НП(С)БО 16, пп. 21–26;
/// Інструкція № 291 клас 8: 80–84, 85 «Інші затрати» excluded by the order № 148 of 26.05.2022).
pub const ELEMENT_ACCOUNTS_8: &[(&str, Element)] = &[
    ("80", Element::Materials),
    ("81", Element::Labor),
    ("82", Element::Social),
    ("83", Element::Depreciation),
    ("84", Element::Other),
];

/// Cost accounts whose debit turnovers form the elements when class 8 is not used: production
/// (23), defects (24), overhead (91), administrative (92), selling (93) and other
/// operating expenses (94) — the function accounts of the core
/// (`module_sdk_ledger::costs::element`).
pub const ELEMENT_COST_ACCOUNTS: &[&str] = module_sdk_ledger::costs::element::FUNCTION_ACCOUNTS;

/// Corresponding accounts of internal transfers between the cost accounts, which are not costs in
/// themselves: distribution of 91 to 23, defects 24, semi-finished 25 and finished goods 26 used in
/// production, the closing to 79, class 8, cost of sales.
pub const ELEMENT_INTERNAL: &[&str] = &[
    "23", "24", "25", "26", "79", "8", "90", "91", "92", "93", "94",
];

/// The element of a debit turnover of a cost account (class 9 method), determined by the
/// corresponding credit account and the element of the expense item (`costElement`): stocks used
/// (20, 22, 28) → materials; payroll (66) and the provisions for employee benefits (471 vacations,
/// 477 bonuses) → labour; social insurance (65) → social charges; depreciation (13) → depreciation;
/// anything else → other, unless the expense item names a material element or, on a provision, the
/// social charges (its ESV part). The scheme «класи 8 і 9» writes class 8 with the same function,
/// `module_sdk_ledger::costs::cost_element`.
pub fn element_of_corr(account: &str, corr: &str) -> Element {
    element_with_item(account, corr, None)
}

fn element_with_item(account: &str, corr: &str, item_element: Option<&str>) -> Element {
    use module_sdk_ledger::costs::CostElement as C;
    match module_sdk_ledger::costs::cost_element(account, corr, item_element) {
        C::Materials => Element::Materials,
        C::Labor => Element::Labor,
        C::Social => Element::Social,
        C::Depreciation => Element::Depreciation,
        C::Other => Element::Other,
    }
}

/// The element of the expense items (`costElement`), cached by id.
#[derive(Default)]
struct ItemElements(HashMap<String, Option<String>>);

impl ItemElements {
    fn of(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: Option<&String>,
    ) -> Result<Option<String>> {
        let Some(item) = item else {
            return Ok(None);
        };
        if let Some(e) = self.0.get(item) {
            return Ok(e.clone());
        }
        // A subconto that is not an id means a damaged database, reported by its analytics, never
        // an expense left to the default line of form 2.
        let e = match module_sdk_ledger::stored_subconto(
            ctx.app(),
            "expense_item",
            None,
            Some(item),
        )? {
            Some(id) => match ctx.catalog_item_opt(&id)? {
                Some(i) => i.data_draft::<ExpenseItemData>().strict()?.cost_element,
                None => None,
            }
            .map(|a| a.code().trim().to_string())
            .filter(|s| !s.is_empty()),
            None => None,
        };
        self.0.insert(item.clone(), e.clone());
        Ok(e)
    }
}

/// Elements of operating expenses for `from..=to` as `(element, account, amount)`. Only costs
/// incurred in the period count: the movements of the cost accounts, net of their reversals, that
/// is, a debit turnover less the credit turnover against the same corresponding account (the storno
/// and the reversing entry alike; the expense moved to the expenses of future periods, Дт 39 Кт
/// 92). This excludes the opening entries against 00 (the work in progress entered on the opening
/// day is not an expense of the period), the internal transfers (the overhead distributed to 23 is
/// counted once, and so is an expense written on class 8 and written off to 23 / 91–94) and the
/// closing to 79. The accounts of `elementsExclude` are not elements; by default this is the cost
/// of stocks sold, 943 («Собівартість реалізованих товарів, запасів у цьому розділі не наводиться»,
/// МР № 433 п. 3.37; the core list `module_sdk_ledger::costs::element::BYPASS_ACCOUNTS`, whose
/// accounts bypass class 8).
///
/// Classes 8 and 9 are taken together, regardless of the scheme of the cost accounts (НП(С)БО 16
/// п. 21 gives no choice of the source):
/// * class 8: the turnovers of 80–84 against anything but the internal transfers (class 8, 23–26,
///   79, 90–94);
/// * class 9: the turnovers of 23, 24, 91–94 by the corresponding account, without the internal
///   transfers. Under the scheme «класи 8 і 9» the expenses are on class 8 and their write-off to
///   23 / 91–94 is an internal transfer, and under «лише клас 9» they are on 23 / 91–94, so a year
///   with both schemes (the policy changed in the middle) or a manual entry on class 8 is counted
///   once.
pub fn expense_elements(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    policy: &StatementsPolicy,
) -> Result<Vec<(Element, String, Amount)>> {
    let mut out = ElementTotals {
        ctx,
        org,
        from,
        to,
        policy,
        chart: ctx.chart()?,
        totals: BTreeMap::new(),
    };
    for (prefix, element) in ELEMENT_ACCOUNTS_8 {
        if ctx.account(prefix)?.is_some() {
            out.add_class_8(prefix, *element)?;
            if !policy.excluded_accounts().is_empty() {
                out.subtract_excluded(prefix, *element)?;
            }
        }
    }
    let mut items = ItemElements::default();
    for prefix in ELEMENT_COST_ACCOUNTS {
        if ctx.account(prefix)?.is_some() {
            out.add_cost_account(prefix, &mut items)?;
        }
    }
    Ok(out
        .totals
        .into_iter()
        .filter(|(_, v)| !v.is_zero())
        .map(|((e, account), v)| (e, account, v))
        .collect())
}

/// The elements of `from..=to` by account.
struct ElementTotals<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    from: NaiveDate,
    to: NaiveDate,
    policy: &'a StatementsPolicy,
    chart: Chart,
    totals: BTreeMap<(Element, String), Amount>,
}

fn is_internal(corr: &str) -> bool {
    ELEMENT_INTERNAL.iter().any(|p| corr.starts_with(p))
}

impl ElementTotals<'_> {
    fn add(&mut self, element: Element, account: &str, amount: Amount) {
        *self
            .totals
            .entry((element, account.to_string()))
            .or_default() += amount;
    }

    fn excluded(&self, account: &str) -> bool {
        self.policy
            .excluded_accounts()
            .iter()
            .any(|p| account.starts_with(p.code()))
    }

    /// The expenses on an account of class 8. Its write-off to 23 / 91–94 (directly or through 899)
    /// and the closing to 79 are internal transfers, not a reversal.
    fn add_class_8(&mut self, prefix: &str, element: Element) -> Result<()> {
        let account = Account::parse(prefix, &self.chart)?;
        for r in self
            .ctx
            .movement_turnovers(self.org, &account, self.from, self.to)?
        {
            if !is_internal(r.corr()) {
                self.add(element, r.account(), r.dr() - r.cr());
            }
        }
        Ok(())
    }

    /// Expenses of a function account that the policy leaves out of the elements: subtract Дт − Кт
    /// of the entries of that origin, as in [`Self::add_class_8`], so the storno of such an expense
    /// leaves nothing either.
    fn subtract_excluded(&mut self, prefix: &str, element: Element) -> Result<()> {
        for side in [Side::Dr, Side::Cr] {
            let q = EntryQuery {
                org: Some(*self.org),
                from: Some(self.from),
                to: Some(self.to),
                dr: (side == Side::Dr).then(|| prefix.to_string()),
                cr: (side == Side::Cr).then(|| prefix.to_string()),
                ..Default::default()
            };
            for e in self.ctx.movement_entries(&q)? {
                let g = &e.entry;
                let (account, corr, net) = match side {
                    Side::Dr => (&g.dr, &g.cr, g.amount),
                    Side::Cr => (&g.cr, &g.dr, -g.amount),
                };
                let of_excluded = g.origin.as_ref().is_some_and(|o| self.excluded(&o.account));
                if of_excluded && !is_internal(corr) {
                    self.add(element, account, -net);
                }
            }
        }
        Ok(())
    }

    /// The expenses on a function account by the corresponding account and the expense item.
    fn add_cost_account(&mut self, prefix: &str, items: &mut ItemElements) -> Result<()> {
        let q = CorrQuery::new(prefix, self.from, self.to).by_subconto(3);
        for r in self.ctx.movement_turnovers_by_subconto(self.org, &q)? {
            if is_internal(r.corr()) || self.excluded(r.account()) {
                continue;
            }
            let item =
                module_sdk_ledger::costs::sub_of(&self.chart, r.account(), r.sub(), "expense_item");
            let item_element = items.of(self.ctx, item.as_ref())?;
            let element = element_with_item(r.account(), r.corr(), item_element.as_deref());
            self.add(element, r.account(), r.dr() - r.cr());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_by_corresponding_account() {
        assert_eq!(element_of_corr("23", "201"), Element::Materials);
        assert_eq!(element_of_corr("92", "221"), Element::Materials);
        assert_eq!(element_of_corr("92", "281"), Element::Materials);
        assert_eq!(element_of_corr("91", "661"), Element::Labor);
        assert_eq!(element_of_corr("92", "663"), Element::Labor);
        // 471 → 2505 (резерв відпусток — витрати на оплату праці)
        assert_eq!(element_of_corr("93", "471"), Element::Labor);
        assert_eq!(element_of_corr("93", "477"), Element::Labor);
        assert_eq!(element_of_corr("93", "473"), Element::Other);
        assert_eq!(element_of_corr("92", "651"), Element::Social);
        assert_eq!(element_of_corr("92", "131"), Element::Depreciation);
        assert_eq!(element_of_corr("93", "631"), Element::Other);
        assert_eq!(element_of_corr("945", "312"), Element::Other);
        assert_eq!(element_of_corr("943", "201"), Element::Other);
        // The element of the expense item: a material service, never across the resource.
        assert_eq!(
            element_with_item("92", "631", Some("803")),
            Element::Materials
        );
        assert_eq!(element_with_item("92", "685", Some("811")), Element::Other);
        // The ESV part of the vacation provision (Кт 471 with the item of the ESV) goes to 2510,
        // not 2505 (НП(С)БО 16 п. 24).
        assert_eq!(element_with_item("23", "471", Some("821")), Element::Social);
        assert_eq!(element_with_item("23", "471", Some("811")), Element::Labor);
        // 24, 25, 26 are internal transfers.
        for c in ["24", "25", "26"] {
            assert!(ELEMENT_INTERNAL.contains(&c));
        }
        assert!(ELEMENT_COST_ACCOUNTS.contains(&"24"));
    }

    #[test]
    fn formulas_are_applied_in_dependency_order() {
        let ed = crate::model::edition::select(
            "1-м",
            module_sdk_ledger::kernel::parse_date("2026-12-31").unwrap(),
            None,
        )
        .unwrap();
        let mut v: BTreeMap<String, Amount> = BTreeMap::new();
        v.insert("1011".into(), Amount::from_int(120));
        v.insert("1012".into(), Amount::from_int(30));
        v.insert("1100".into(), Amount::from_int(10));
        apply_formulas(&ed.lines, &mut v);
        assert_eq!(v["1010"], Amount::from_int(90));
        assert_eq!(v["1095"], Amount::from_int(90));
        assert_eq!(v["1195"], Amount::from_int(10));
        assert_eq!(v["1300"], Amount::from_int(100));
    }
}
