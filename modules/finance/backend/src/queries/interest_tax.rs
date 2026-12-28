//! The taxes withheld from the interest of a loan received from an individual.
//!
//! The borrower is the tax agent (ПКУ пп. 170.4.1: «особа, яка здійснює таке нарахування»): interest
//! is passive income of the lender (пп. 14.1.206, 14.1.268, 164.2.8), taxed finally **when it is
//! accrued** (пп. 170.4.3) at 18 % (пп. 167.5.1, п. 167.1) with the military levy of 5 % (п. 16-1
//! підрозд. 10 розд. XX). Interest is not income of an entrepreneur on the single tax either
//! (п. 292.1), so a ФОП lender is taxed as a person. There is no ЄСВ: a loan is neither work nor a
//! service (Закон № 2464-VI, п. 1 ч. 1 ст. 7).
//!
//! The entries are Дт 684 Кт 641 and Дт 684 Кт 642 by the contract, next to the accrual (Дт 951 / 952
//! Кт 684), so 684 and `finance.debt` hold what is left to pay to the lender ([`withhold`]). The tax
//! is taken from **each accrual** (пп. 168.1.1: «із суми такого доходу»; the interest has no monthly
//! base like the salary), so several accruals in a month (a payment in the middle, the closing) are
//! rounded apart. What the month has already withheld is counted: the closing adds what an earlier
//! accrual of an open month left out. The income of a currency loan is
//! in hryvnias at the NBU rate of the accrual (п. 164.4).
//!
//! [`income_rows`] gives the lender's rows of annex 4ДФ, розділ I (розділ II is for banks and credit
//! unions, пп. 170.4.2): графи 3а, 4а, 5а in the month of the accrual, графа 3 in the month of the
//! payment, графи 4, 5 by the transfer of the taxes to the budget.
//!
//! The rule acts from the first month that was not closed or filed when the program was updated
//! ([`LOAN_INTEREST_TAXED`]).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::core_catalogs::{TaxSettlement, require_tax_settlement};
use module_sdk_ledger::kernel::{CurAmount, Currency, FxRate, Percent, Rounding, Valued};
use module_sdk_ledger::kinds::{Contract, ExpenseItem, Tax};
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::ports::PersonIncomeRow;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;
use module_sdk_ledger::typed::{Account, Kind};

use super::accrual::interest_item;
use super::dividends::{is_individual, kind_of_card, rnokpp_of};
use crate::domain::book_value::Carried;
use crate::domain::payouts::{Line, Pay, allocate};
use crate::model::accounts::accrual_accounts;
use crate::model::at::At;
use crate::model::changed_rules::LOAN_INTEREST_TAXED;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;
use crate::model::policy::LoanInterestIncomeCode;
use crate::registers::{DebtPart, debt_movement};

/// The account of the interest accrued to the lender (Інструкція № 291, субрах. 684).
const INTEREST: &str = acc::ACCRUED_INTEREST.code();

/// The debit of an accrual of interest: the financial expenses, or the cost of a qualifying asset
/// (НП(С)БО 31).
const ACCRUAL_DEBITS: &[&str] = &[
    acc::INTEREST_EXPENSE.code(),
    acc::OTHER_FINANCIAL_EXPENSES.code(),
    acc::CAPITAL_INVESTMENTS.code(),
    acc::PRODUCTION.code(),
];

/// The accounts of an entry that moves neither money nor income of the lender: the exchange
/// differences and a debt written off to income.
const NO_PAYMENT: &[&str] = &[
    acc::OTHER_OPERATING_INCOME.code(),
    acc::NON_OPERATING_EXCHANGE_GAINS.code(),
    acc::OPERATING_EXCHANGE_LOSSES.code(),
    acc::NON_OPERATING_EXCHANGE_LOSSES.code(),
];

/// The two taxes the agent withholds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    Pdfo,
    MilitaryLevy,
}

/// The rates in force on a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    pub pdfo: Percent,
    pub military_levy: Percent,
}

/// The rates on `date`. Before 01.01.2016 there were two rates of ПДФО with a threshold that the
/// program does not compute; before 03.08.2014 there was no levy.
pub fn rates(ctx: &dyn BoundedReads, date: Date) -> Result<Rates> {
    Ok(Rates {
        pdfo: keys::PDFO_RATE
            .on(ctx, date)?
            .ok_or_else(|| Error::business(keys::PDFO_RATE_BEFORE_2016))?,
        military_levy: match keys::MILITARY_LEVY_RATE.on(ctx, date)? {
            Some(rate) => rate,
            None => Percent::ZERO,
        },
    })
}

/// Whether the interest of the contract is income of an individual: a loan received whose lender is
/// a person or a ФОП.
pub fn pays_an_individual(ctx: &dyn BoundedReads, c: &FinContract) -> Result<bool> {
    if c.kind != FinKind::LoanReceived {
        return Ok(false);
    }
    match ctx.catalog_item_opt(&c.counterparty)? {
        Some(card) => Ok(is_individual(kind_of_card(&card)?)),
        None => Ok(false),
    }
}

/// Whether the taxes are withheld from the interest of the contract accrued on `date`.
fn acts(ctx: &dyn BoundedReads, c: &FinContract, date: Date) -> Result<bool> {
    Ok(
        pays_an_individual(ctx, c)?
            && rule_start::acts_on(ctx, &c.org, &LOAN_INTEREST_TAXED, date)?,
    )
}

/// What an entry does to the interest of a contract on 684.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    /// The income of the lender.
    Accrues,
    Withholds(Withheld),
    /// An opening balance or another entry that adds a debt without an accrual.
    Adds,
    /// Money, or a settlement with another debt of the lender.
    Pays,
}

/// An entry on 684 by a contract: the hryvnias and the currency amount of its side, if it has one.
#[derive(Debug, Clone, Copy)]
struct Leg {
    does: Does,
    uah: Amount,
    cur: Option<CurAmount>,
}

impl Leg {
    /// The amount in the currency of the contract. An entry with hryvnias only moves none of a
    /// foreign currency.
    fn in_currency(&self, currency: Currency) -> CurAmount {
        match self.cur {
            Some(cur) if cur.currency() == currency => cur,
            Some(_) | None if currency.is_uah() => CurAmount::uah(self.uah),
            Some(_) | None => CurAmount::zero(currency),
        }
    }
}

/// Reads entries on 684: the taxes from their cards, the slot of the contract from the chart.
pub struct Books {
    pdfo: TaxSettlement,
    military_levy: TaxSettlement,
    chart: Chart,
}

impl Books {
    pub fn load(ctx: &dyn BoundedReads) -> Result<Self> {
        Ok(Books {
            pdfo: require_tax_settlement(ctx, Tax::PDFO.code())?,
            military_levy: require_tax_settlement(ctx, Tax::MILITARY_LEVY.code())?,
            chart: ctx.chart()?,
        })
    }

    fn tax(&self, account: &str, tax: Option<&str>) -> Option<Withheld> {
        let is = |t: &TaxSettlement| {
            self.chart.is_under(account, t.account()) && tax == Some(t.id().to_string().as_str())
        };
        if is(&self.pdfo) {
            Some(Withheld::Pdfo)
        } else if is(&self.military_levy) {
            Some(Withheld::MilitaryLevy)
        } else {
            None
        }
    }

    fn any_of(&self, account: &str, groups: &[&str]) -> bool {
        groups.iter().any(|g| self.chart.is_under(account, g))
    }

    /// The contract of the side of 684 of an entry; `None` for an entry without the account or the
    /// contract, or within the account.
    pub fn contract_of<'g>(&self, g: &'g GlEntry) -> Option<&'g str> {
        let (credit, debit) = (
            self.chart.is_under(&g.cr, INTEREST),
            self.chart.is_under(&g.dr, INTEREST),
        );
        let (account, subs) = match (credit, debit) {
            (true, false) => (&g.cr, &g.cr_sub),
            (false, true) => (&g.dr, &g.dr_sub),
            (true, true) | (false, false) => return None,
        };
        let slot = self.chart.get(account)?.subconto_index(Contract::CODE)?;
        subs[slot].as_deref().filter(|s| !s.is_empty())
    }

    /// What the entry does to the interest of its contract; `None` for an exchange difference, a
    /// rounding or a write-off.
    fn leg(&self, g: &GlEntry) -> Option<Leg> {
        let credit = self.chart.is_under(&g.cr, INTEREST);
        let other = if credit { &g.dr } else { &g.cr };
        if self.any_of(other, NO_PAYMENT) {
            return None;
        }
        let does = if credit {
            if self.any_of(other, ACCRUAL_DEBITS) {
                Does::Accrues
            } else {
                Does::Adds
            }
        } else {
            match self.tax(&g.cr, g.cr_sub[0].as_deref()) {
                Some(tax) => Does::Withholds(tax),
                None => Does::Pays,
            }
        };
        let cur = if credit { g.cr_cur } else { g.dr_cur };
        // Hryvnias alone on a currency account: the rounding of the taxes ([`round_to_rate`]).
        if cur.is_some_and(|c| c.is_zero()) {
            return None;
        }
        Some(Leg {
            does,
            uah: g.amount,
            cur,
        })
    }
}

/// An amount of a month in the currency of the contract and in hryvnias.
#[derive(Debug, Clone, Copy)]
struct Sum {
    cur: CurAmount,
    uah: Amount,
}

impl Sum {
    fn zero(currency: Currency) -> Self {
        Sum {
            cur: CurAmount::zero(currency),
            uah: Amount::ZERO,
        }
    }

    fn add(&mut self, leg: Leg) -> Result<()> {
        self.uah += leg.uah;
        self.cur = self.cur.checked_add(leg.in_currency(self.cur.currency()))?;
        Ok(())
    }

    /// `rate` of the sum, each number rounded by itself.
    fn percent(self, rate: Percent) -> Sum {
        let cur = self.cur.amount().percent(rate, Rounding::Kopeck);
        Sum {
            cur: CurAmount::new(cur, self.cur.currency()),
            uah: self.uah.percent(rate, Rounding::Kopeck),
        }
    }
}

/// The income of a month by the accruals (the documents that made them) and the taxes withheld from
/// it.
struct MonthOfContract {
    accrued: BTreeMap<Id, Sum>,
    pdfo: Sum,
    military_levy: Sum,
}

impl MonthOfContract {
    fn read(
        ctx: &dyn BoundedReads,
        books: &Books,
        c: &FinContract,
        date: Date,
        at: At,
    ) -> Result<Self> {
        let zero = Sum::zero(c.currency());
        let mut m = MonthOfContract {
            accrued: BTreeMap::new(),
            pdfo: zero,
            military_levy: zero,
        };
        let first = Period::of(date).first_day();
        for e in ctx.key_entries(
            &c.org,
            &interest_key(c, &books.chart)?,
            Some(first),
            Some(date),
        )? {
            if !at.bound.includes(e.moment) || at.exclude == Some(e.recorder_id) {
                continue;
            }
            let Some(leg) = books.leg(&e.entry) else {
                continue;
            };
            match leg.does {
                Does::Accrues => m.accrued.entry(e.recorder_id).or_insert(zero).add(leg)?,
                Does::Withholds(Withheld::Pdfo) => m.pdfo.add(leg)?,
                Does::Withholds(Withheld::MilitaryLevy) => m.military_levy.add(leg)?,
                Does::Adds | Does::Pays => {}
            }
        }
        Ok(m)
    }
}

/// The key of 684 by the lender and the contract.
fn interest_key(c: &FinContract, chart: &Chart) -> Result<SubcontoKey> {
    super::balances::contract_key(c, chart, INTEREST)
}

/// What is still to withhold of one tax: `rate` of every accrual of the month, `now` included, less
/// what the month has withheld. The accountant may have withheld more by hand (for a month closed without the taxes):
/// it is taken back only when the income itself is reduced by `now`.
fn left_to_withhold(
    earlier: &BTreeMap<Id, Sum>,
    withheld: Sum,
    now: Sum,
    rate: Percent,
) -> Result<Sum> {
    let mut due = now.percent(rate);
    for accrual in earlier.values() {
        let tax = accrual.percent(rate);
        due.cur = due.cur.checked_add(tax.cur)?;
        due.uah += tax.uah;
    }
    let left = |due: Amount, have: Amount, now: Amount| {
        let left = due - have;
        if left.is_negative() && !now.is_negative() {
            Amount::ZERO
        } else {
            left
        }
    };
    let cur = left(due.cur.amount(), withheld.cur.amount(), now.cur.amount());
    Ok(Sum {
        cur: CurAmount::new(cur, due.cur.currency()),
        uah: left(due.uah, withheld.uah, now.uah),
    })
}

/// The taxes to withhold on `date` when `now` is being added to the interest of the month: nothing
/// for a lender that is not an individual and in the months before the rule acts. The currency
/// amounts and the hryvnias are computed apart.
fn due(
    ctx: &dyn BoundedReads,
    c: &FinContract,
    now: Sum,
    date: Date,
    at: At,
) -> Result<Vec<(Withheld, TaxSettlement, Sum)>> {
    if !acts(ctx, c, date)? {
        return Ok(Vec::new());
    }
    let books = Books::load(ctx)?;
    let month = MonthOfContract::read(ctx, &books, c, date, at)?;
    if month.accrued.is_empty() && now.uah.is_zero() {
        return Ok(Vec::new());
    }
    let r = rates(ctx, date)?;
    Ok(vec![
        (
            Withheld::Pdfo,
            books.pdfo,
            left_to_withhold(&month.accrued, month.pdfo, now, r.pdfo)?,
        ),
        (
            Withheld::MilitaryLevy,
            books.military_levy,
            left_to_withhold(&month.accrued, month.military_levy, now, r.military_levy)?,
        ),
    ])
}

/// The taxes that the accrual of `accrued` more on `date` would withhold, in the currency of the
/// contract: for the state of the contract with the interest not accrued yet.
pub fn on_accrual_of(
    ctx: &dyn BoundedReads,
    c: &FinContract,
    accrued: Amount,
    date: Date,
    at: At,
) -> Result<Amount> {
    // Only the currency amounts are read below; the hryvnias of an accrual not made yet have no rate.
    let now = Sum {
        cur: c.cur(accrued),
        uah: accrued,
    };
    Ok(due(ctx, c, now, date, at)?
        .into_iter()
        .map(|(_, _, sum)| sum.cur.amount())
        .sum())
}

/// The taxes on `interest` of an instalment due on `date`, in the currency of the contract.
pub fn of_instalment(
    ctx: &dyn BoundedReads,
    c: &FinContract,
    interest: Amount,
    date: Date,
) -> Result<Amount> {
    if !acts(ctx, c, date)? {
        return Ok(Amount::ZERO);
    }
    let r = rates(ctx, date)?;
    Ok(interest.percent(r.pdfo, Rounding::Kopeck)
        + interest.percent(r.military_levy, Rounding::Kopeck))
}

/// Withholds the taxes from the interest of a lender who is an individual, `accrued`
/// being the accrual of the same document: the entries Дт 684 Кт 641 / 642 and the movements of the
/// debt. Returns what was withheld, to take off the interest due.
pub fn withhold(
    ctx: &dyn BoundedReads,
    c: &FinContract,
    accrued: Valued,
    date: Date,
    at: At,
    entries: &mut Vec<GlEntry>,
    movements: &mut Vec<RegMovement>,
) -> Result<Carried> {
    let mut total = Carried::zero(c.currency());
    let chart = ctx.chart()?;
    let now = Sum {
        cur: accrued.cur(),
        uah: accrued.uah(),
    };

    for (tax, settlement, sum) in due(ctx, c, now, date, at)? {
        if sum.uah.is_zero() {
            continue;
        }
        let what = match tax {
            Withheld::Pdfo => "ПДФО",
            Withheld::MilitaryLevy => "Військовий збір",
        };
        let mut e = GlEntry::between(
            Account::parse(INTEREST, &chart)?,
            Account::parse(settlement.account(), &chart)?,
            sum.uah,
        )
        .dr_subs(c.subs(&chart, INTEREST))
        .cr_subs([settlement.id()])
        .content(format!(
            "{what} з відсотків фізичній особі за договором {}",
            c.title()
        ));
        if c.is_foreign() {
            e = e.dr_cur(sum.cur);
        }
        entries.push(e);
        let value = Carried::new(sum.cur, sum.uah);
        let (sign, abs) = if sum.uah.is_negative() {
            (1, value.negated())
        } else {
            (-1, value)
        };
        movements.push(debt_movement(c, DebtPart::Interest, sign, abs));
        total = total.checked_add(value)?;
    }
    Ok(total)
}

/// The kopecks between the taxes `withheld` from interest in a currency and their currency amount at
/// the rate of the day. A tax is a share of the income in hryvnias rounded to the kopeck (п. 164.4),
/// its amount in the currency is rounded apart, so the debits of 684 leave the interest to pay a few
/// kopecks off the rate, at which a monetary item is carried on the date of the balance (НП(С)БО 21
/// п. 7 «а»). The rate has not changed since the accrual, so it is no exchange difference: the
/// borrower bears the rounding as a cost of the borrowing (НП(С)БО 31 п. 3), next to the interest,
/// and it is no income of the lender ([`Books::leg`]). In a payment the interest is settled at once,
/// and its difference is that of the calculator of the core.
pub fn round_to_rate(
    ctx: &dyn BoundedReads,
    c: &FinContract,
    withheld: Carried,
    rate: FxRate,
    entries: &mut Vec<GlEntry>,
    movements: &mut Vec<RegMovement>,
) -> Result<()> {
    if !c.is_foreign() {
        return Ok(());
    }
    let rounding = withheld.book() - rate.convert(withheld.owed())?;
    if rounding.is_zero() {
        return Ok(());
    }

    let chart = ctx.chart()?;
    let (dr, cr) = accrual_accounts(c);
    let item = interest_item(ctx, c)?;
    let zero = c.cur(Amount::ZERO);
    entries.push(
        GlEntry::between(
            Account::parse(dr, &chart)?,
            Account::parse(cr, &chart)?,
            rounding,
        )
        .dr_subs(
            resolve::slots_of(&chart, dr, &[(ExpenseItem::CODE, item)])
                .map(Option::unwrap_or_default)
                .to_vec(),
        )
        .cr_subs(c.subs(&chart, cr))
        .cr_cur(zero)
        .content(format!(
            "Заокруглення податків з відсотків у валюті за договором {}",
            c.title()
        )),
    );
    let (sign, uah) = if rounding.is_negative() {
        (-1, -rounding)
    } else {
        (1, rounding)
    };
    movements.push(debt_movement(
        c,
        DebtPart::Interest,
        sign,
        Carried::new(zero, uah),
    ));
    Ok(())
}

/// The accruals and the payments of a contract from its entries on 684, for [`allocate`].
#[derive(Default)]
struct Flows {
    lines: Vec<Line>,
    pays: Vec<Pay>,
}

impl Flows {
    /// The entries through `to`. Taxes withheld or an accrual reversed by a document of its own go
    /// to the accrual before it (the accountant corrects a month by hand).
    fn read(ctx: &dyn BoundedReads, books: &Books, c: &FinContract, to: Date) -> Result<Self> {
        let mut flows = Flows::default();
        let key = c.id.to_string();
        let mut entries =
            ctx.key_entries(&c.org, &interest_key(c, &books.chart)?, None, Some(to))?;
        entries.sort_by_key(|e| (e.moment, e.id));
        for e in &entries {
            let Some(leg) = books.leg(&e.entry) else {
                continue;
            };
            let cur = leg.in_currency(c.currency()).amount();
            if leg.does == Does::Pays {
                flows.pays.push(Pay {
                    payment: e.recorder_id,
                    date: e.moment.date,
                    key: Some(key.clone()),
                    net: cur,
                    uah: leg.uah,
                });
                continue;
            }
            let line = flows.line(e.recorder_id, e.moment.date, &key, leg);
            match leg.does {
                Does::Accrues | Does::Adds => {
                    line.net += cur;
                    line.gross += leg.uah;
                }
                Does::Withholds(tax) => {
                    line.net -= cur;
                    match tax {
                        Withheld::Pdfo => line.pdfo += leg.uah,
                        Withheld::MilitaryLevy => line.military_levy += leg.uah,
                    }
                }
                Does::Pays => {}
            }
        }
        Ok(flows)
    }

    /// The line an entry belongs to: that of its document, the last one for a tax or a reversal on
    /// its own, a new one otherwise.
    fn line(&mut self, doc: Id, date: Date, key: &str, leg: Leg) -> &mut Line {
        let own = self.lines.iter().position(|l| l.doc == doc);
        let alone = matches!(leg.does, Does::Withholds(_)) || leg.uah.is_negative();
        let i = match own {
            Some(i) => i,
            None if alone && !self.lines.is_empty() => self.lines.len() - 1,
            None => {
                self.lines.push(Line {
                    doc,
                    date,
                    key: key.to_string(),
                    net: Amount::ZERO,
                    gross: Amount::ZERO,
                    pdfo: Amount::ZERO,
                    military_levy: Amount::ZERO,
                });
                self.lines.len() - 1
            }
        };
        &mut self.lines[i]
    }
}

/// The contracts with entries on 684 in the period whose lender is an individual.
fn contracts_of(
    ctx: &dyn BoundedReads,
    books: &Books,
    entries: &[StoredGlEntry],
) -> Result<Vec<FinContract>> {
    let ids: BTreeSet<&str> = entries
        .iter()
        .filter_map(|e| books.contract_of(&e.entry))
        .collect();
    let mut out = Vec::new();
    for id in ids {
        let Some(id) = module_sdk_ledger::stored_id(Some(id), "аналітика «Договір» проводки")?
        else {
            continue;
        };
        if let Some(c) = contract::load(ctx, &id)?
            && pays_an_individual(ctx, &c)?
        {
            out.push(c);
        }
    }
    Ok(out)
}

/// The rows of a month by the lender and the income code.
type Rows = BTreeMap<(Id, &'static str), PersonIncomeRow>;

/// The row of the lender of the contract for the income accrued on `accrued_on`, created empty. The
/// income code is that of the accounting policy on the day of the accrual (Порядок № 4: «ознака
/// доходу в разі виплати повинна вказуватися відповідно до нарахованого у попередньому періоді
/// доходу»).
fn row_of<'r>(
    ctx: &dyn BoundedReads,
    rows: &'r mut Rows,
    c: &FinContract,
    accrued_on: Date,
) -> Result<&'r mut PersonIncomeRow> {
    let code = LoanInterestIncomeCode::of(&ctx.policy(&c.org, accrued_on)?)?.income_code();
    Ok(match rows.entry((c.counterparty, code)) {
        Entry::Occupied(e) => e.into_mut(),
        Entry::Vacant(e) => e.insert(PersonIncomeRow {
            counterparty: c.counterparty,
            rnokpp: rnokpp_of(&ctx.catalog_item(&c.counterparty)?)?,
            income_code: code.to_string(),
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            pdfo_accrued: Amount::ZERO,
            pdfo_paid: Amount::ZERO,
            ml_accrued: Amount::ZERO,
            ml_paid: Amount::ZERO,
            document: None,
        }),
    })
}

/// The rows of annex 4ДФ for the interest of the lenders who are individuals: the income accrued in
/// the month with the taxes withheld from it, and the income paid in the month. The months before
/// the rule acts have a row only if the accountant withheld the taxes by an entry of their own: then
/// the correcting calculation needs it.
pub fn income_rows(
    ctx: &dyn BoundedReads,
    org: &Id,
    period: Period,
) -> Result<Vec<PersonIncomeRow>> {
    let (first, last) = (period.first_day(), period.last_day());
    let acts = rule_start::acts_on(ctx, org, &LOAN_INTEREST_TAXED, last)?;
    let entries = ctx.account_entries(org, INTEREST, first, last, None)?;
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let books = Books::load(ctx)?;
    let mut rows = Rows::new();

    for c in contracts_of(ctx, &books, &entries)? {
        let id = c.id.to_string();
        for e in &entries {
            if books.contract_of(&e.entry) != Some(id.as_str()) {
                continue;
            }
            let Some(leg) = books.leg(&e.entry) else {
                continue;
            };
            match leg.does {
                Does::Accrues => {
                    let row = row_of(ctx, &mut rows, &c, e.moment.date)?;
                    row.accrued += leg.uah;
                    row.document.get_or_insert(e.recorder_id);
                }
                Does::Withholds(tax) => {
                    let row = row_of(ctx, &mut rows, &c, e.moment.date)?;
                    match tax {
                        Withheld::Pdfo => row.pdfo_accrued += leg.uah,
                        Withheld::MilitaryLevy => row.ml_accrued += leg.uah,
                    }
                }
                Does::Adds | Does::Pays => {}
            }
        }

        let flows = Flows::read(ctx, &books, &c, last)?;
        for p in allocate(&flows.lines, &flows.pays) {
            if !period.contains(p.date) {
                continue;
            }
            // A payment above the accruals settles no income.
            let Some(accrued_on) = p.accrued_on else {
                continue;
            };
            let row = row_of(ctx, &mut rows, &c, accrued_on)?;
            row.paid += p.gross;
            row.pdfo_paid += p.pdfo;
            row.ml_paid += p.military_levy;
            row.document = row.document.or(p.doc);
        }
    }
    Ok(rows
        .into_values()
        .filter(|r| acts || !r.pdfo_accrued.is_zero() || !r.ml_accrued.is_zero())
        .collect())
}

/// The income of a contract in a month and what was withheld from it, in hryvnias, for the rule of
/// the ledger.
#[derive(Debug, Clone, Default)]
pub struct Taxed {
    pub accrued: Amount,
    pub accruals: i64,
    pub pdfo: Amount,
    pub military_levy: Amount,
}

/// The income and the taxes over a range of days, by month, for the contracts whose lender is an
/// individual.
pub fn taxed_by_month(
    ctx: &dyn BoundedReads,
    entries: &[StoredGlEntry],
) -> Result<Vec<(Period, FinContract, Taxed)>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let books = Books::load(ctx)?;
    let mut out = Vec::new();
    for c in contracts_of(ctx, &books, entries)? {
        let id = c.id.to_string();
        let mut months: BTreeMap<Period, Taxed> = BTreeMap::new();
        for e in entries {
            if books.contract_of(&e.entry) != Some(id.as_str()) {
                continue;
            }
            let Some(leg) = books.leg(&e.entry) else {
                continue;
            };
            let m = months.entry(Period::of(e.moment.date)).or_default();
            match leg.does {
                Does::Accrues => {
                    m.accrued += leg.uah;
                    m.accruals += 1;
                }
                Does::Withholds(Withheld::Pdfo) => m.pdfo += leg.uah,
                Does::Withholds(Withheld::MilitaryLevy) => m.military_levy += leg.uah,
                Does::Adds | Does::Pays => {}
            }
        }
        out.extend(months.into_iter().map(|(p, m)| (p, c.clone(), m)));
    }
    Ok(out)
}
