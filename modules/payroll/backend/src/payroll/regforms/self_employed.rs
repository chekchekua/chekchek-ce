//! The income of self-employed suppliers (`counterparty.kind = FOP`) by month, from the ledger:
//! what the organization accrued to a ФОП for goods, works and services and what it paid. This is
//! the data of annex 4ДФ, ознака доходу 157 (наказ Мінфіну від 13.01.2015 № 4 у ред. наказу № 243,
//! розд. II п. 4 пп. 2: «у графі 3а … дохід, який нарахований фізичній особі … У разі нарахування
//! доходу його відображення у графі 3а є обов'язковим незалежно від того, виплачені такі доходи чи
//! ні»; графа 3 — «сума фактично виплаченого доходу»).
//!
//! It lives next to its only consumer, annex 4ДФ of the tax calculation ([`super::tax_calc`]). The
//! accounts are those of the core settlements service (63x, 371, the policy section
//! `settlement_accounts`, [`module_sdk_ledger::settlements::SettlementAccounts`]), read through its
//! public API, so the payroll module knows nothing about the purchase or money documents:
//!
//! * **accrued**: Кт 631 / 632 / 685 (and the supplier accounts of the policy) with the
//!   counterparty in the subconto, against any account except money (30, 31, 33), the settlement
//!   accounts themselves (the advance offset Дт 631 Кт 371), the opening balances (00) and exchange
//!   differences (714, 945). So a receipt of goods and services counts with the VAT of a supplier
//!   that pays VAT (Дт 644 / 641 Кт 631). A debit against the accounts a purchase is booked to (a
//!   return, a correction) reduces it, графа 3а down to zero ([`SelfEmployedFlow::shown`]). The debt written off for the limitation period (Дт 631 Кт
//!   717 / 746) is neither: the income was accrued in its month and is not paid;
//! * **paid**: Дт 631 / 632 / 371 / 685 against the money accounts (a prepayment counts in the
//!   month it is paid, the act in its month); a refund (Дт 311 Кт 631 / 371) reduces it. The debt
//!   settled without money ([`SETTLED`]) is paid on that day too: the fee a commission agent
//!   withholds from the proceeds (ст. 1020 ЦКУ), an offset of counter claims (ст. 601 ЦКУ), a
//!   payment by an accountable person;
//! * **withheld**: the ПДФО and the military levy withheld from a ФОП (Дт 631 / 632 / 371 / 685 Кт
//!   641 / 642 with the item «Податок»); there is none when the ФОП gave a copy of the state
//!   registration document (п. 177.8 ПКУ, the counterparty's `fopRegistryDate` field).
//!
//! The principal of a loan is neither: 685 and 377 keep it next to the debts for services, and the
//! finance module gives its own rows (ознаки 153, 197) by the port `PersonIncome`.
//!
//! Goods bought from a ФОП count too: п. 177.8 ПКУ covers «доходи … від здійснення нею
//! підприємницької діяльності», and ознака 157 of the Довідник ознак доходів (дод. 2 Порядку № 4)
//! is «Дохід, виплачений самозайнятій особі» (unverified: ЗІР ДПС про товари, придбані у ФОП).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::core_catalogs::{
    CounterpartyData, CounterpartyKind, TaxSettlement, tax_settlement,
};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::ports::DebtSettlement;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementAccounts;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::{acc, acc::AnyAccount};

/// Not an income: the opening balances, the exchange differences of a currency debt.
const NOT_INCOME: &[AnyAccount] = &[
    acc::OPENING_BALANCES.any(),
    acc::OPERATING_EXCHANGE_GAINS.any(),
    acc::OPERATING_EXCHANGE_LOSSES.any(),
];

/// The income from a debt written off: it changes neither what was accrued nor what was paid.
const WRITTEN_OFF: &[AnyAccount] = &[
    acc::PAYABLES_WRITE_OFF_INCOME.any(),
    acc::OTHER_INCOME_ITEMS.any(),
];

/// The accounts whose credit settles a debt to a supplier without money: his own debt to the
/// organization, an accountable person who paid him, a loan, an advance received from him, a sale
/// charged against the debt.
const SETTLED: &[AnyAccount] = &[
    acc::SHORT_TERM_BILLS_RECEIVED.any(),
    acc::CUSTOMERS.any(),
    acc::OTHER_DEBTORS_GROUP.any(),
    acc::LONG_TERM_LOANS.any(),
    acc::SHORT_TERM_LOANS.any(),
    acc::ADVANCES_RECEIVED.any(),
    // A sale to him charged against the debt: among them our fee as his commission agent, so his
    // income is the whole proceeds, and the withheld fee is a part of it already received.
    acc::SALES_REVENUE.any(),
];

/// A claim to a supplier (374) is a correction of the purchase, though it is under 37.
const CLAIMS: AnyAccount = acc::CLAIMS.any();

/// What an organization accrued to and paid a self-employed supplier in a month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfEmployedFlow {
    pub counterparty: Id,
    pub period: Period,
    /// Accrued for goods, works, services (with the VAT) less the returns and the corrections: below
    /// zero when these are of an earlier month. Графа 3а is [`SelfEmployedFlow::shown`].
    pub accrued: Amount,
    /// Графа 3: paid (a prepayment included).
    pub paid: Amount,
    /// ПДФО withheld from the ФОП (Кт 641 «ПДФО» against his settlement accounts).
    pub pdfo: Amount,
    /// The military levy withheld (Кт 642 «Військовий збір»).
    pub military_levy: Amount,
    /// The documents whose entries took off the accrued (a return, a correction).
    pub reduced_by: BTreeSet<Id>,
}

/// The flows of the self-employed suppliers of `org` dated `from..=to`, by counterparty and
/// month (counterparties of kind `FOP` only; zero months left out), in the order of the
/// counterparty and the month.
pub fn self_employed_flows(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<SelfEmployedFlow>> {
    let accounts = Accounts::read(ctx, org, to)?;
    let mut kinds: BTreeMap<Id, bool> = BTreeMap::new();
    let mut loans: BTreeMap<Id, bool> = BTreeMap::new();
    let mut out: BTreeMap<(String, Period), SelfEmployedFlow> = BTreeMap::new();
    let mut seen: BTreeSet<i64> = BTreeSet::new();
    for account in &accounts.settlement {
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(from),
            to: Some(to),
            account: Some(account.clone()),
            ..Default::default()
        })? {
            // An entry between two settlement accounts is returned once for each queried account.
            if !seen.insert(e.id) {
                continue;
            }
            let g = &e.entry;
            let period = Period::of(e.moment.date);
            for side in [Side::Credit, Side::Debit] {
                let (acc, subs) = match side {
                    Side::Credit => (&g.cr, &g.cr_sub),
                    Side::Debit => (&g.dr, &g.dr_sub),
                };
                if !accounts.is_settlement(acc) {
                    continue;
                }
                // An analytics that does not read is an error, not a flow left out of the return.
                let what = "аналітика рахунку розрахунків";
                let Some(cp) = module_sdk_ledger::stored_id(subs[0].as_deref(), what)? else {
                    continue;
                };
                if !is_fop(ctx, &mut kinds, cp)? {
                    continue;
                }
                if is_loan(ctx, &mut loans, accounts.contract_of(acc, subs)?)? {
                    continue;
                }
                let row = out
                    .entry((cp.to_string(), period))
                    .or_insert_with(|| SelfEmployedFlow::empty(cp, period));
                accounts.add(row, &e, side);
            }
        }
    }
    Ok(out
        .into_values()
        .filter(|r| {
            !(r.accrued.is_zero()
                && r.paid.is_zero()
                && r.pdfo.is_zero()
                && r.military_levy.is_zero())
        })
        .collect())
}

impl SelfEmployedFlow {
    /// Графа 3а: a return or a correction takes off the accrued of its own month only, down to
    /// zero. The rest is shown nowhere (the income of the earlier month was accrued right, so it is
    /// not an error of its return), and the return says so in a notice.
    pub fn shown(&self) -> Amount {
        self.accrued.max_of(Amount::ZERO)
    }

    fn empty(counterparty: Id, period: Period) -> Self {
        Self {
            counterparty,
            period,
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            pdfo: Amount::ZERO,
            military_levy: Amount::ZERO,
            reduced_by: BTreeSet::new(),
        }
    }
}

/// The side of an entry on the settlement account of the supplier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Debit,
    Credit,
}

/// The accounts that tell what an entry of a supplier is.
struct Accounts {
    chart: Chart,
    /// The debt to the suppliers.
    debt: Vec<String>,
    /// The debt and the advances issued.
    settlement: Vec<String>,
    pdfo: Option<TaxSettlement>,
    military_levy: Option<TaxSettlement>,
}

impl Accounts {
    fn read(ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Self> {
        let (debt, settlement) = settlement_accounts(ctx, org, to)?;
        Ok(Self {
            chart: ctx.chart()?,
            debt,
            settlement,
            pdfo: tax_settlement(ctx, "pdfo")?,
            military_levy: tax_settlement(ctx, "military_levy")?,
        })
    }

    fn is_settlement(&self, acc: &str) -> bool {
        self.settlement.iter().any(|g| self.chart.is_under(acc, g))
    }

    fn under(&self, acc: &str, list: &[AnyAccount]) -> bool {
        list.iter().any(|g| self.chart.is_under(acc, g.code()))
    }

    /// The contract in the subconto `subs` of `acc`.
    fn contract_of(&self, acc: &str, subs: &[Option<String>]) -> Result<Option<Id>> {
        let slot = self
            .chart
            .get(acc)
            .and_then(|a| a.subconto_index(Contract::CODE));
        let contract = slot.and_then(|i| subs[i].as_deref());
        module_sdk_ledger::stored_id(contract, "аналітика «Договір» проводки")
    }

    /// Whether `acc` with the subconto `subs` is the settlements of `tax`.
    fn is_tax(&self, tax: Option<&TaxSettlement>, acc: &str, subs: &[Option<String>]) -> bool {
        let of = |t: &TaxSettlement| {
            let i = self.chart.get(acc)?.subconto_index("tax")?;
            Some(subs[i].as_deref()? == t.id().to_string())
        };
        tax.is_some_and(|t| self.chart.is_under(acc, t.account()) && of(t) == Some(true))
    }

    /// Adds the entry `e` with the supplier on its `side` to the month's `row`.
    fn add(&self, row: &mut SelfEmployedFlow, e: &StoredGlEntry, side: Side) {
        let g = &e.entry;
        let (acc, other, other_subs) = match side {
            Side::Credit => (&g.cr, &g.dr, &g.dr_sub),
            Side::Debit => (&g.dr, &g.cr, &g.cr_sub),
        };
        let debit = side == Side::Debit;
        if self.under(other, acc::MONEY.members()) {
            // Дт 63x / 371 Кт 31 is a payment; Дт 31 Кт 63x / 371 is a refund.
            row.paid += if debit { g.amount } else { -g.amount };
        } else if debit && self.is_tax(self.pdfo.as_ref(), other, other_subs) {
            row.pdfo += g.amount;
        } else if debit && self.is_tax(self.military_levy.as_ref(), other, other_subs) {
            row.military_levy += g.amount;
        } else if self.is_settlement(other) || self.under(other, NOT_INCOME) {
            // The offset of an advance, the opening balances, an exchange difference.
        } else if debit && self.under(other, SETTLED) && !self.under(other, &[CLAIMS]) {
            row.paid += g.amount;
        } else if debit && self.under(other, WRITTEN_OFF) {
            // Neither accrued nor paid.
        } else if self.debt.iter().any(|a| self.chart.is_under(acc, a)) {
            let change = if debit { -g.amount } else { g.amount };
            row.accrued += change;
            if change.is_negative() {
                row.reduced_by.insert(e.recorder_id);
            }
        }
    }
}

/// The accounts of the debt to the suppliers, and those with the advances issued.
fn settlement_accounts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    to: Date,
) -> Result<(Vec<String>, Vec<String>)> {
    let policy = ctx.policy(org, to)?;
    // The accounts the policy names (a malformed section `settlement_accounts` is the error of its
    // reader: `policy.set` refuses it, so a stored policy reads).
    let accounts = SettlementAccounts::from_policy(&policy)?;
    let (_, extra) = SettlementAccounts::policy_overrides(&policy)?;
    let mut debt: Vec<String> = vec![
        accounts.suppliers.clone(),
        accounts.suppliers_foreign.clone(),
        // Rent and other services of a ФОП are often booked to «Розрахунки з іншими кредиторами».
        acc::OTHER_CREDITORS.code().to_string(),
    ];
    let mut settlement: Vec<String> = debt.clone();
    settlement.push(accounts.advances_issued.clone());
    for a in extra {
        if !settlement.contains(&a) {
            settlement.push(a.clone());
        }
        if a != accounts.advances_issued && !debt.contains(&a) {
            debt.push(a);
        }
    }
    Ok((debt, settlement))
}

/// Whether the contract is a loan or a repayable aid, asked once.
fn is_loan(
    ctx: &ReadCtx<'_>,
    loans: &mut BTreeMap<Id, bool>,
    contract: Option<Id>,
) -> Result<bool> {
    let (Some(contract), Some(finance)) = (contract, ctx.port::<dyn DebtSettlement>()) else {
        return Ok(false);
    };
    if let Some(v) = loans.get(&contract) {
        return Ok(*v);
    }
    let v = finance.is_loan(ctx, &contract)?;
    loans.insert(contract, v);
    Ok(v)
}

/// Whether the counterparty is a ФОП, read once.
fn is_fop(ctx: &ReadCtx<'_>, kinds: &mut BTreeMap<Id, bool>, cp: Id) -> Result<bool> {
    if let Some(v) = kinds.get(&cp) {
        return Ok(*v);
    }
    let v = match ctx.catalog_item_opt(&cp)? {
        Some(c) if c.catalog_type == Counterparty::CODE => {
            c.data_draft::<CounterpartyData>().strict()?.kind == Some(CounterpartyKind::Fop)
        }
        _ => false,
    };
    kinds.insert(cp, v);
    Ok(v)
}
