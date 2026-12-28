//! `fx_revaluation` (10): the revaluation of monetary balances in foreign currency at the NBU rate
//! on the last day of the month (П(С)БО 21). It is a closing step of the core service «Валюта»: the
//! orchestrator of mod-closing runs it, in its order, with the steps of the modules. Every leaf
//! currency account of the chart (302, 312, 314, 316, 332, 334, 342, 362, 372, 50x/60x in currency,
//! 632, …) is revalued per subconto and currency: the UAH balance becomes
//! `balance in currency × rate`.
//!
//! Where the difference goes depends on the activity of the monetary item (НП(С)БО 21 п. 8
//! абз. 2–3, Інструкція № 291), by the one rule of the core [`super::activity`]. Money and items of
//! operating activity: Дт <account> Кт 714 (gain) or Дт 945 Кт <account> (loss). Non-operating
//! items, that is, the accounts of the policy list `fxNonOperatingAccounts` (loans and bills of
//! financing activity 50, 51, 60, 61, financial investments 14, 35) and the settlements under a
//! contract of investing or financing activity (632 for a machine bought, 362 for an asset sold,
//! 377 / 685 of a loan or aid): Дт <account> Кт 744 or Дт 974 Кт <account>, which are closed to 793
//! and shown in lines 2240/2270 of form 2-м.
//!
//! The balance is taken per holder, not per cash-flow item: a cash-flow item (the second subconto
//! of 302/312/314/316) classifies movements of money and does not split the balance of a bank
//! account or a cash desk. Revaluing per item would book a gain on the item of the currency
//! purchase and a loss on the payment item of the same account (correct net, but inflated 714 and
//! 945). [`revaluation_levels`] gives the subconto levels of an account.
//!
//! Currency issued to an accountable person (372) is an advance for future expenses, not revalued
//! until a report is approved; then only the rest to return is ([`ACCOUNTABLE_ADVANCE`]).
//!
//! Advances (371, 681) are non-monetary and are not currency accounts in the chart, so they are
//! never revalued. Two currency accounts keep a monetary debt and an advance of one contract on the
//! two sides of the same account ([`is_advance_balance`]): the debit balance of 685 (an advance
//! issued to a lessor, other creditors) and the credit balance of 377 (an advance received from a
//! lessee, other debtors) are not revalued either (НП(С)БО 21 п. 6, 7 «б»). The register that
//! mirrors an account (by the account's declaration, `register_side`: `cash`, `settlements`,
//! `accountable`, the loans of `finance.debt`) receives the same UAH difference for the keys it
//! tracks, so register balances stay equal to the ledger.

use std::collections::BTreeMap;

use kernel::{Amount, CurAmount, Date, FxRate, Id, MomentBound, Period};

pub use super::activity::{
    FxActivity, GAIN_NON_OPERATING_ITEM, LOSS_NON_OPERATING_ITEM, fx_activity,
};
use super::activity::{contract_activity, item_activity};
use super::{BalanceRate, RateOn, UAH, parse_currency};
use crate::accounting::accountable::CurrencyAdvances;
use crate::accounting::accountable::register as accountable_register;
use crate::accounting::catalogs::CashFlowActivity;
use crate::accounting::format::{amount as num, money, rate as fmt_rate};
use crate::accounting::invariants::notices::EngineClosingNotice;
use crate::accounting::policy::{AccountingPolicy, PolicyReadExt};
use crate::accounting::rule_start::{self, ChangedRule, GivenIn};
use crate::accounting::settlements::advance_order::ADVANCES_IN_ORDER;
use crate::ctx::ReadCtx;
use crate::error::{Error, Result};
use crate::gl::{AccBalanceRow, AccountQuery, GlEntry};
use crate::notice::Notice;
use crate::platform::closing::{
    ClosingStep, Diagnostic, Link, RunningTotal, StepCtx, StepOutcome, StepScope,
};
use crate::posting::BoundedReads;
use crate::register_side::RegisterAccounts;
use crate::registers::RegMovement;

/// Code of the step (and the source of its entries and movements).
pub const REVALUATION: &str = "fx_revaluation";

/// Subconto values as strings for [`GlEntry::dr_subs`] / [`GlEntry::cr_subs`].
fn subs(sub: &[Option<String>; 3]) -> impl Iterator<Item = String> + '_ {
    // saturate: a blank subconto is an empty value in the entry
    sub.iter().map(|s| s.clone().unwrap_or_default())
}

pub struct FxRevaluation;

/// The default account prefixes of non-operating monetary items: long-term financial investments
/// (14), current financial investments (35), long-term loans (50), long-term bills issued (51),
/// lease liabilities (53), short-term loans (60), the current portion of long-term liabilities (61)
/// and the interest accrued on loans (684): the exchange differences of financing items go to
/// 744/974 (П(С)БО 21 п. 8 **(unverified)**).
pub const NON_OPERATING_DEFAULT: &[&str] = &["14", "35", "50", "51", "53", "60", "61", "684"];

/// Policy key with the account prefixes of non-operating monetary items.
pub const NON_OPERATING_POLICY_KEY: &str = FxOptions::F.fx_non_operating_accounts.name();

/// The options of «Основні положення» on the exchange differences (top-level keys of the record,
/// clauses 1.6 and 1.7, not printed; on the policy form). [`NON_OPERATING_POLICY_KEY`]: a list
/// of accounts or groups of accounts. `policy.set` checks every code against the chart; the value
/// is read by [`non_operating_prefixes`] (the flat typed section of the core).
#[derive(crate::typed::DocFields, crate::policy::PolicySection, Debug, Clone, PartialEq)]
#[policy(section = "core", flat)]
pub struct FxOptions {
    #[field(
        label = "Рахунки неопераційних монетарних статей",
        default_value(serde_json::json!(NON_OPERATING_DEFAULT)),
        hint = "Курсові різниці за ними — на 744 і 974 (НП(С)БО 21 п. 8 абз. 3); рахунок або група рахунків. Гроші (30, 31, 33) — завжди на 714 і 945 (п. 8 абз. 2), хоч би й були в переліку"
    )]
    // The way the program sorts the exchange differences, not a method the order names: numbered,
    // not printed.
    #[option(org_setting)]
    pub fx_non_operating_accounts: Option<Vec<crate::typed::Account>>,
    #[field(
        label = "Курсові різниці боргу за проданий необоротний актив",
        default_value(serde_json::json!(super::activity::SoldAssetDebt::Operating.code())),
        hint = "Борг покупця у валюті за договором з видом діяльності «Інвестиційна». Дохід від продажу — операційний (712; НП(С)БО 15 п. 7), тож типово і різниці операційні. Інший варіант — за визначенням інвестиційної діяльності (НП(С)БО 1)"
    )]
    #[option(org_setting, amounts)]
    pub fx_sold_asset_debt: super::activity::SoldAssetDebt,
}

/// What the accounting policy says of the activity of the monetary items
/// ([`super::activity::item_activity`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FxPolicy {
    /// The account prefixes of the non-operating items.
    pub non_operating: Vec<String>,
    /// The debt of a buyer for a non-current asset sold.
    pub sold_asset_debt: super::activity::SoldAssetDebt,
}

impl FxPolicy {
    /// The options of `policy`, each one not set — by its default.
    pub fn of(policy: &AccountingPolicy) -> Result<FxPolicy> {
        Ok(FxPolicy {
            non_operating: non_operating_prefixes(policy)?,
            sold_asset_debt: policy.section::<FxOptions>()?.fx_sold_asset_debt,
        })
    }

    /// The options in force for `org` on `date`. A period closed before the update that brought
    /// `fxSoldAssetDebt` keeps the accounts it was closed with, by the activity of the contract
    /// ([`SOLD_ASSET_DEBT`]), unless the policy of the date sets the option.
    pub fn on(ctx: &dyn BoundedReads, org: &Id, date: Date) -> Result<FxPolicy> {
        let policy = ctx.policy(org, date)?;
        let mut out = FxPolicy::of(&policy)?;
        if !policy.sets(SOLD_ASSET_DEBT_POLICY_KEY)
            && !rule_start::acts_on(ctx, org, &SOLD_ASSET_DEBT, date)?
        {
            out.sold_asset_debt = super::activity::SoldAssetDebt::ByContract;
        }
        Ok(out)
    }
}

/// The debt of a buyer for a non-current asset sold is an operating item: formerly its
/// exchange difference followed the activity of the contract.
pub const SOLD_ASSET_DEBT: ChangedRule = ChangedRule {
    code: "engine.fx_sold_asset_debt",
    change: "курсові різниці боргу за проданий необоротний актив – операційні",
    given_in: &[GivenIn::Result],
};

/// Currency issued to an accountable person is an advance: only what an approved report leaves to
/// return is revalued ([`crate::accountable::currency`]). Formerly the whole balance of 372 in the
/// currency was.
pub const ACCOUNTABLE_ADVANCE: ChangedRule = ChangedRule {
    code: "engine.fx_accountable_advance",
    change: "валюта, видана підзвітній особі, переоцінюється лише в сумі, яку треба повернути",
    given_in: &[GivenIn::Result],
};

/// Money taken wholly into an advance settles no debt, so it has no exchange difference
/// ([`super::debt`]). Formerly it was read as a return of goods and reduced the debt beside it.
pub const ADVANCE_BESIDE_DEBT: ChangedRule = ChangedRule {
    code: "engine.fx_advance_beside_debt",
    change: "гроші, повністю зараховані в аванс, не зменшують валютного боргу за тим самим договором і не дають курсової різниці",
    given_in: &[GivenIn::Result],
};

/// Registers the rules of the revaluation that a release changed. Every rule has a seeder of its
/// own: a seeder runs once per database, so a rule added to the seeder of an earlier release would
/// have no start there and would change the closed months.
pub(crate) fn register_changed_rules(m: &mut crate::app::ModuleBuilder<'_>) {
    rule_start::changed(m, &SOLD_ASSET_DEBT);
    rule_start::changed(m, &ACCOUNTABLE_ADVANCE);
    rule_start::changed(m, &ADVANCE_BESIDE_DEBT);
    rule_start::changed(m, &ADVANCES_IN_ORDER);
}

/// Policy key of [`FxOptions::fx_sold_asset_debt`].
pub const SOLD_ASSET_DEBT_POLICY_KEY: &str = FxOptions::F.fx_sold_asset_debt.name();

/// Registers [`FxOptions`] as clauses 1.6 and 1.7 of «Основні положення».
pub(crate) fn register_policy(app: &mut crate::app::CoreBuilder<'_>) {
    app.policy(crate::app::Policy::typed::<FxOptions>(|_, f| {
        let number = if f.name == NON_OPERATING_POLICY_KEY {
            6
        } else {
            7
        };
        f.clause(number).into()
    }));
}

/// The account prefixes of non-operating items under a policy ([`FxOptions`]); an empty list means
/// none.
pub fn non_operating_prefixes(policy: &AccountingPolicy) -> Result<Vec<String>> {
    Ok(policy
        .section::<FxOptions>()?
        .fx_non_operating_accounts
        // saturate: the section reader fills an unset option with its default
        // (NON_OPERATING_DEFAULT), so `None` only means a list set to empty, with no non-operating
        // accounts
        .unwrap_or_default()
        .into_iter()
        .map(|a| a.code().to_string())
        .collect())
}

/// Whether the balance of a currency account in the currency (`cur`, debit positive) is an advance:
/// a non-monetary item kept at the rates of the advances and never revalued (НП(С)БО 21 п. 6
/// абз. 1–2, п. 7 «б»). 685 «Розрахунки з іншими кредиторами» and 377 «Розрахунки з іншими
/// дебіторами» keep the settlements of a contract and its advance on one account (Інструкція № 291
/// has no separate advance account for them, unlike 371 / 681 for the trade): a debit of 685 is an
/// advance issued (the lessee paid ahead of the rent), and a credit of 377 is an advance received
/// (the lessor). This is the program's rule for 685 and 377 as currency accounts.
pub fn is_advance_balance(chart: &crate::Chart, account: &str, cur: CurAmount) -> bool {
    use crate::accounting::chart::acc;
    (cur.is_positive() && chart.is_under(account, acc::OTHER_CREDITORS.code()))
        || (cur.is_negative() && chart.is_under(account, acc::OTHER_DEBTORS.code()))
}

/// The position of the contract in the revalued key of an account (361, 362, 631, 632, 377, 685, …:
/// the settlements of a contract), so that a balance takes the activity of its contract
/// ([`item_activity`]); `None` if the key has no contract.
fn contract_position(chart: &crate::Chart, account: &str, levels: usize) -> Option<usize> {
    chart
        .get(account)?
        .subconto
        .iter()
        .take(levels)
        .position(|k| k == <crate::kinds::Contract as crate::typed::Kind>::CODE)
}

/// A subconto kind that classifies movements and holds no separate balance.
const CASH_FLOW_ITEM: &str = "cash_flow_item";

/// The subconto levels by which a currency balance is revalued: the subconto of the account up to
/// the first cash-flow item (312: bank account; 302: cash desk; 632: counterparty and contract).
pub fn revaluation_levels(subconto: &[String]) -> usize {
    subconto
        .iter()
        .position(|k| k == CASH_FLOW_ITEM)
        // saturate: if no level of that kind is found, every level of the subconto counts
        .unwrap_or(subconto.len())
}

/// The register movement that mirrors a UAH difference `diff` (positive means the asset grows, a
/// debit of the account): the movement of the revalued side as the mirror of the account declares
/// it (`register_side`, without a currency amount, a pure hryvnia difference). It is written for
/// every revalued key of a mirrored account (money, settlements, accountable persons, loans), even
/// when the register has no balance of the key (a balance entered on the account without the
/// register), because the entry of the step and its register movement are one fact (rules
/// `engine.cash_matches_ledger` / `engine.settlements_match_ledger` /
/// `engine.accountable_matches_ledger`).
fn mirror_movement(
    ctx: &crate::ctx::ReadCtx<'_>,
    accounts: &crate::register_side::RegisterAccounts,
    account: &str,
    sub: &[Option<String>; 3],
    diff: Amount,
    batch: Id,
) -> Result<Vec<RegMovement>> {
    let side = crate::register_side::Side {
        account,
        subs: sub,
        row: None,
        net: diff,
        qty: None,
        cur: crate::platform::integrity::SideCur::Difference,
    };
    // The other side is the exchange difference (714 / 945): money revalued is no income (ПКУ
    // п. 292.5).
    crate::register_side::register_movement(
        ctx,
        accounts,
        side,
        crate::register_side::OtherSide::account(crate::acc::OPERATING_EXCHANGE_GAINS.code()),
        batch,
    )
}

impl ClosingStep for FxRevaluation {
    /// 2: the advances of accountable persons are not revalued. A month closed by an earlier release
    /// gets the same rows ([`ACCOUNTABLE_ADVANCE`]), so its closing is kept.
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        REVALUATION
    }

    fn label(&self) -> &str {
        "Переоцінка валютних залишків"
    }

    fn order(&self) -> u32 {
        10
    }

    fn posts_to(&self) -> &[&str] {
        const {
            &[
                crate::acc::OPERATING_EXCHANGE_GAINS.code(),
                crate::acc::OPERATING_EXCHANGE_LOSSES.code(),
                crate::acc::NON_OPERATING_EXCHANGE_GAINS.code(),
                crate::acc::NON_OPERATING_EXCHANGE_LOSSES.code(),
                crate::acc::CASH.code(),
                crate::acc::BANK_ACCOUNTS.code(),
                crate::acc::OTHER_FUNDS.code(),
                crate::acc::CUSTOMERS.code(),
                crate::acc::OTHER_DEBTORS_GROUP.code(),
                crate::acc::LONG_TERM_LOANS.code(),
                crate::acc::OTHER_LONG_TERM_LIABILITIES.code(),
                crate::acc::SHORT_TERM_LOANS.code(),
                crate::acc::SUPPLIERS_GROUP.code(),
                crate::acc::OTHER_SETTLEMENTS.code(),
            ]
        }
    }

    /// The mirrors of the revalued money and settlements (П(С)БО 21 п. 7: the hryvnia amount of
    /// a monetary item at the rate of the balance sheet date).
    fn registers(&self) -> &[&str] {
        &[
            crate::accounting::settlements::register::REGISTER,
            crate::accounting::cash::register::REGISTER,
            accountable_register::REGISTER,
        ]
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    /// The step brings the hryvnias of a balance to the rate of the last day of the month.
    fn running_total(&self, _period: Period) -> RunningTotal {
        RunningTotal::OfBooks
    }

    fn skip_reason(&self) -> &str {
        "Залишків в іноземній валюті немає або їх уже оцінено за курсом НБУ на кінець місяця"
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let date = period.last_day();
        // This moment is after every document and closing movement of the last day.
        let at = MomentBound::end_of_day(date);
        let mut run = Revaluation::open(&read, org, date)?;
        let accounts: Vec<String> = run
            .chart
            .all()
            .filter(|a| a.currency && !a.off_balance && run.chart.is_leaf(&a.code))
            .map(|a| a.code.clone())
            .collect();
        for account in &accounts {
            let levels = run
                .chart
                .get(account)
                // saturate: an account the chart has not keeps the three levels of its subconto
                .map_or(3, |a| revaluation_levels(&a.subconto));
            let q = AccountQuery::new(account).by_subconto(levels).by_currency();
            for row in read.account_balance(org, &q, at)? {
                run.revalue(account, levels, &row)?;
            }
        }
        Ok(run.finish())
    }
}

/// The monetary part of a balance `cur` of `account` on `date` and its hryvnias in the books: the
/// whole balance, except for currency issued to an accountable person, where it is what an approved
/// report leaves to return (НП(С)БО 21 п. 6, 7); `None` if there is no such part. The step revalues
/// this part and the rule `engine.fx_monetary_revalued` checks it.
pub(super) fn monetary_part(
    read: &ReadCtx<'_>,
    chart: &crate::Chart,
    org: &Id,
    date: Date,
    account: &str,
    row: &AccBalanceRow,
    cur: CurAmount,
) -> Result<Option<(CurAmount, Amount)>> {
    let whole = Some((cur, row.net()));
    if !cur.is_positive()
        || !chart.is_under(account, crate::acc::ACCOUNTABLE_PERSONS.code())
        || !rule_start::acts_on(read, org, &ACCOUNTABLE_ADVANCE, date)?
    {
        return Ok(whole);
    }
    let Some(person) = row.sub[0].as_deref() else {
        return Ok(whole);
    };
    let advances = CurrencyAdvances::read(
        read,
        org,
        person,
        cur.currency(),
        MomentBound::end_of_day(date),
        None,
    )?;
    let (part, book) = advances.to_return()?;
    Ok((!part.is_zero()).then_some((part, book)))
}

/// What the revaluation gave: the gains and the losses of the month by activity.
#[derive(Default)]
struct Differences {
    count: usize,
    gain: Amount,
    loss: Amount,
    gain_non_operating: Amount,
    loss_non_operating: Amount,
}

impl Differences {
    fn add(&mut self, activity: FxActivity, diff: Amount) {
        let (gain, loss) = match activity {
            FxActivity::Operating => (&mut self.gain, &mut self.loss),
            FxActivity::NonOperating => {
                (&mut self.gain_non_operating, &mut self.loss_non_operating)
            }
        };
        if diff.is_positive() {
            *gain += diff;
        } else {
            *loss += -diff;
        }
        self.count += 1;
    }

    fn message(&self) -> String {
        let mut message = format!(
            "Переоцінено валютних залишків: {}; курсові доходи {}, курсові втрати {}",
            self.count,
            money(self.gain),
            money(self.loss)
        );
        if !(self.gain_non_operating.is_zero() && self.loss_non_operating.is_zero()) {
            message.push_str(&format!(
                "; неопераційні курсові доходи (744) {}, неопераційні курсові втрати (974) {}",
                money(self.gain_non_operating),
                money(self.loss_non_operating)
            ));
        }
        message
    }
}

/// One run of the step, with what it reads once for all the balances.
struct Revaluation<'a> {
    read: &'a ReadCtx<'a>,
    org: &'a Id,
    /// The date of the balance sheet.
    date: Date,
    chart: crate::Chart,
    policy: FxPolicy,
    mirrored: RegisterAccounts,
    /// Read on the first rate the calendar decides ([`BalanceRate::for_balance_lazy`]): an
    /// organization without currency balances reads none.
    calendar: Option<crate::calendar::NormCalendar>,
    /// The rate of each currency met (`None` if none is set: its balances stay as they are).
    rates: BTreeMap<String, Option<RateOn>>,
    /// The income and expense items of the differences by code.
    items: BTreeMap<&'static str, Id>,
    /// «Вид діяльності» of each contract met.
    activities: BTreeMap<String, Option<CashFlowActivity>>,
    differences: Differences,
    out: StepOutcome,
}

impl<'a> Revaluation<'a> {
    fn open(read: &'a ReadCtx<'a>, org: &'a Id, date: Date) -> Result<Self> {
        Ok(Revaluation {
            read,
            org,
            date,
            chart: read.chart()?,
            policy: FxPolicy::on(read, org, date)?,
            mirrored: RegisterAccounts::load(read, org, date)?,
            calendar: None,
            rates: BTreeMap::new(),
            items: BTreeMap::new(),
            activities: BTreeMap::new(),
            differences: Differences::default(),
            out: StepOutcome::default(),
        })
    }

    /// Revalues one balance of `account` (its first `levels` subconto, one currency).
    fn revalue(&mut self, account: &str, levels: usize, row: &AccBalanceRow) -> Result<()> {
        let Some(currency) = row.currency.as_deref().filter(|c| *c != UAH) else {
            return Ok(());
        };
        let Some(info) = self.rate_of(currency)? else {
            return Ok(());
        };
        // The rate from the record for the currency of the balance (a code that is not in ISO 4217
        // has no NBU rate; the step has reported it above).
        let Some(rate) = parse_currency(currency)
            .map(|c| info.fx_rate(c))
            .transpose()?
        else {
            return Ok(());
        };
        let Some(cur) = row.cur() else {
            return Ok(());
        };
        // An advance on the account of its settlements (685 debit, 377 credit).
        if is_advance_balance(&self.chart, account, cur) {
            return Ok(());
        }
        let Some((cur, old)) = monetary_part(
            self.read,
            &self.chart,
            self.org,
            self.date,
            account,
            row,
            cur,
        )?
        else {
            return Ok(());
        };

        // Money is operating, the policy list is non-operating, and the rest follow the activity of
        // the balance's contract (НП(С)БО 21 п. 8 абз. 2–3).
        let contract = self.activity_of_contract(account, levels, row)?;
        let activity = item_activity(&self.chart, account, &self.policy, contract);
        let targets = activity.targets();
        if self.chart.get(targets.gain).is_none() || self.chart.get(targets.loss).is_none() {
            return Err(Error::business(format!(
                "У плані рахунків немає рахунку {} або {} для курсових різниць рахунку {account}",
                targets.gain, targets.loss
            )));
        }

        let new = FxRate::convert(rate, cur)?;
        let diff = new - old;
        if diff.is_zero() {
            return Ok(());
        }
        let own = crate::typed::Account::stored(account);
        let no_currency = CurAmount::zero(rate.currency());
        let entry = if diff.is_positive() {
            let item = self.item(targets.gain_item)?;
            GlEntry::between(own, crate::typed::Account::stored(targets.gain), diff)
                .dr_subs(subs(&row.sub))
                .dr_cur(no_currency)
                .cr_subs([item])
        } else {
            let item = self.item(targets.loss_item)?;
            GlEntry::between(crate::typed::Account::stored(targets.loss), own, -diff)
                .dr_subs([item])
                .cr_subs(subs(&row.sub))
                .cr_cur(no_currency)
        };
        self.out.movements.entry(entry.content(format!(
            "Курсова різниця: {} {currency} за курсом {} на {} ({} → {})",
            num(cur.amount()),
            fmt_rate(info.rate),
            kernel::format_date_ua(self.date),
            money(old),
            money(new)
        )));
        // A currency account is never a stock account: the batch is not used.
        for m in mirror_movement(
            self.read,
            &self.mirrored,
            account,
            &row.sub,
            diff,
            *self.org,
        )? {
            self.out.movements.movement(m);
        }
        self.differences.add(activity, diff);
        Ok(())
    }

    /// The rate of the balance date under the freshness rule of the operations: a rate older than
    /// the last working day before the date is not the rate «на кінець дня дати балансу» (НП(С)БО
    /// 21 п. 7 а)). A missing or an old rate is reported once per currency.
    fn rate_of(&mut self, currency: &str) -> Result<Option<RateOn>> {
        if let Some(known) = self.rates.get(currency) {
            return Ok(*known);
        }
        let found =
            BalanceRate::for_balance_lazy(self.read, &mut self.calendar, currency, self.date)?;
        if let Some(mut notice) = rate_notice(currency, self.date, &found) {
            // The card of the currency leads to its rates.
            if let Some(card) = self.read.catalog_by_code("currency", currency)? {
                notice = notice.link(Link::Catalog {
                    catalog_type: card.catalog_type.clone(),
                    id: card.id,
                });
            }
            self.out.diagnostics.push(notice);
        }
        let rate = found.rate().copied();
        self.rates.insert(currency.to_string(), rate);
        Ok(rate)
    }

    /// «Вид діяльності» of the contract in the subconto of the balance.
    fn activity_of_contract(
        &mut self,
        account: &str,
        levels: usize,
        row: &AccBalanceRow,
    ) -> Result<Option<CashFlowActivity>> {
        let Some(id) = contract_position(&self.chart, account, levels)
            .and_then(|i| row.sub[i].as_deref())
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        if let Some(known) = self.activities.get(id) {
            return Ok(*known);
        }
        // A subconto that is not an id means a damaged database, reported with its analytics and
        // account rather than the bare text of the parser.
        let contract =
            crate::document::stored_subconto(self.read.app(), "contract", Some(account), Some(id))?;
        let activity = match contract {
            Some(c) => contract_activity(self.read, &c)?,
            None => None,
        };
        self.activities.insert(id.to_string(), activity);
        Ok(activity)
    }

    /// The income or expense item of the differences.
    fn item(&mut self, code: &'static str) -> Result<Id> {
        if let Some(item) = self.items.get(code) {
            return Ok(*item);
        }
        let catalog = if code.starts_with("fx_gain") {
            "income_item"
        } else {
            "expense_item"
        };
        let item = self.read.require_catalog_by_code(catalog, code)?.id;
        self.items.insert(code, item);
        Ok(item)
    }

    fn finish(self) -> StepOutcome {
        let Revaluation {
            differences,
            mut out,
            ..
        } = self;
        if differences.count > 0 {
            let notice = Notice::new(EngineClosingNotice::FxRevalued, differences.message());
            out.diagnostics.push(notice.into());
        } else if out.diagnostics.is_empty() {
            return StepOutcome::skipped();
        } else {
            out.skipped = true;
        }
        out
    }
}

/// What the accountant is told about the rate of `currency` on `date` (`None` for a fresh one).
fn rate_notice(currency: &str, date: Date, found: &BalanceRate) -> Option<Diagnostic> {
    let on = kernel::format_date_ua(date);
    // The actions are those of the catalogue, with the currency and the day.
    match found {
        BalanceRate::Fresh(_) => None,
        BalanceRate::Missing => {
            let notice = Notice::new(
                EngineClosingNotice::FxRateMissing,
                format!("Немає курсу {currency} на {on}: валютні залишки не переоцінено"),
            )
            .cause(format!(
                "Для валюти {currency} не встановлено жодного курсу НБУ на дату переоцінки або раніше"
            ));
            Some(Diagnostic::from(notice).fix(format!(
                "Задайте курс {currency} на {on} («Налаштування» → «Курси валют», або кнопка «Курси валют» у картці валюти) і повторіть закриття"
            )))
        }
        BalanceRate::Stale { rate, from } => {
            let from = kernel::format_date_ua(*from);
            let notice = Notice::new(
                EngineClosingNotice::FxRateStale,
                format!(
                    "Курс {currency} на {on} взято від {from}: {}",
                    fmt_rate(rate.rate)
                ),
            )
            .cause(format!(
                "Курсу НБУ на дату балансу {on} немає, тому використано останній відомий курс — від {from} (НП(С)БО 21 п. 7 а): монетарні статті — за курсом на кінець дня дати балансу)"
            ));
            Some(Diagnostic::from(notice).fix(format!(
                "Перевірте курс {currency} на {on} («Налаштування» → «Курси валют», або кнопка «Курси валют» у картці валюти) і за потреби додайте його, потім перезакрийте місяць"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn money_accounts_are_revalued_per_holder_settlements_per_contract() {
        assert_eq!(
            revaluation_levels(&kinds(&["bank_account", "cash_flow_item"])),
            1
        );
        assert_eq!(
            revaluation_levels(&kinds(&["cash_desk", "cash_flow_item"])),
            1
        );
        assert_eq!(revaluation_levels(&kinds(&["counterparty", "contract"])), 2);
        assert_eq!(revaluation_levels(&kinds(&["employee"])), 1);
        assert_eq!(revaluation_levels(&[]), 0);
    }

    #[test]
    fn loans_and_investments_are_non_operating() {
        let policy = AccountingPolicy::default();
        let p = non_operating_prefixes(&policy).unwrap();
        for a in ["502", "504", "506", "512", "602", "604", "606", "612"] {
            assert_eq!(fx_activity(a, &p), FxActivity::NonOperating, "{a}");
        }
        for a in [
            "302", "312", "314", "316", "332", "334", "342", "362", "372", "622", "632",
        ] {
            assert_eq!(fx_activity(a, &p), FxActivity::Operating, "{a}");
        }
        let targets = FxActivity::NonOperating.targets();
        assert_eq!((targets.gain, targets.loss), ("744", "974"));
        let targets = FxActivity::Operating.targets();
        assert_eq!((targets.gain, targets.loss), ("714", "945"));
    }

    #[test]
    fn non_operating_accounts_by_policy() {
        let policy: AccountingPolicy =
            serde_json::from_value(json!({"fxNonOperatingAccounts": ["602", "377"]})).unwrap();
        let p = non_operating_prefixes(&policy).unwrap();
        assert_eq!(fx_activity("602", &p), FxActivity::NonOperating);
        assert_eq!(fx_activity("604", &p), FxActivity::Operating);
        assert_eq!(fx_activity("3771", &p), FxActivity::NonOperating);
        // A single code is a list of one (the typed reading of a list); `policy.set` checks the
        // codes and the kind of the value against the metadata of the option and the chart.
        let one: AccountingPolicy =
            serde_json::from_value(json!({"fxNonOperatingAccounts": "50"})).unwrap();
        assert_eq!(non_operating_prefixes(&one).unwrap(), ["50"]);
    }
}
