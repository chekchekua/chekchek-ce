//! Reads settlements: the register balance of a contract just before a document ([`balance`]), the
//! filter for a contract ([`filter`]), the ledger position of a contract on its debt and advance
//! accounts ([`Position`]) and the contracts of a counterparty.

use crate::kinds::{Contract, Counterparty};
use crate::typed::Kind;
use crate::typed::Ref;
use crate::typed::TypedRow;
use kernel::{Amount, CurAmount, Currency, Id, MomentBound};

use super::Side;
use super::accounts::SideAccounts;
use super::register::SettlementRecord;
use super::service::{Balance, LedgerParts};
use crate::accounting::fx;
use crate::document::posting::PostingCtx;
use crate::error::Result;
use crate::fields::Fields;
use crate::gl::{AccBalanceRow, AccountQuery, GlEntry, StoredGlEntry};
use crate::platform::ledger::calc::DimKey;
use crate::posting::PostingReads;
use crate::registers::{DimFilter, Exclude};

/// Filter of the register `settlements` for a contract of a counterparty and a side.
pub fn filter(counterparty: impl ToString, contract: impl ToString, side: Side) -> DimFilter {
    let f = SettlementRecord::F;
    DimFilter::new()
        .eq(f.counterparty.name(), counterparty.to_string())
        .eq(f.contract.name(), contract.to_string())
        .eq(f.side.name(), side.code())
}

/// The settlements key of a contract with a side: [`filter`] as a bounded read of one key (the
/// counterparty is the first dimension of the register).
pub fn key(
    counterparty: impl ToString,
    contract: impl ToString,
    side: Side,
) -> crate::registers::RegKey {
    let f = SettlementRecord::F;
    crate::registers::RegKey::of(counterparty)
        .eq(f.contract.name(), contract)
        .eq(f.side.name(), side.code())
}

/// One key of the register `settlements`: a contract of a counterparty and the side of settlements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SettlementKey {
    pub counterparty: Ref<Counterparty>,
    pub contract: Ref<Contract>,
    pub side: Side,
}

impl SettlementKey {
    /// Parses the key of a dirty settlements entry. A key of another register or an incomplete key
    /// gives `None`; a counterparty or contract that is not an id means a damaged database and
    /// returns an error that names it.
    pub(crate) fn of(key: &DimKey) -> Result<Option<SettlementKey>> {
        if key.register != SettlementRecord::CODE {
            return Ok(None);
        }
        let (Some(counterparty), Some(contract), Some(side)) = (
            crate::stored_id(key.dim(0), "вимір «Контрагент» регістра")?,
            crate::stored_id(key.dim(1), "вимір «Договір» регістра")?,
            key.dim(2).and_then(Side::parse),
        ) else {
            return Ok(None);
        };
        Ok(Some(SettlementKey {
            counterparty: Ref::new(counterparty),
            contract: Ref::new(contract),
            side,
        }))
    }

    /// [`filter`] of the key.
    pub(crate) fn filter(self) -> DimFilter {
        filter(self.counterparty, self.contract, self.side)
    }

    /// [`key`]: the key as a bounded read.
    pub(crate) fn reg_key(self) -> crate::registers::RegKey {
        key(self.counterparty, self.contract, self.side)
    }

    /// The contract as the entries on its settlement accounts keep it.
    pub(crate) fn subs(self) -> ContractSubs {
        ContractSubs {
            counterparty: self.counterparty.to_string(),
            contract: self.contract.to_string(),
        }
    }
}

/// The settlements of a buyer under a contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BuyerDeal {
    pub counterparty: Ref<Counterparty>,
    pub contract: Ref<Contract>,
}

/// The first two subconto of a settlement account: the counterparty and the contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContractSubs {
    counterparty: String,
    contract: String,
}

impl ContractSubs {
    /// Whether the side of an entry with `subs` names the contract.
    fn are_in(&self, subs: &[Option<String>; 3]) -> bool {
        subs[0].as_deref() == Some(self.counterparty.as_str())
            && subs[1].as_deref() == Some(self.contract.as_str())
    }

    /// The subconto of an entry on the contract.
    pub(crate) fn values(&self) -> [&str; 2] {
        [&self.counterparty, &self.contract]
    }
}

/// The register balance that the document being posted settles ([`document_balance`]).
pub fn balance(
    ctx: &PostingCtx<'_>,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    side: Side,
) -> Result<Balance> {
    let key = SettlementKey {
        counterparty,
        contract,
        side,
    };
    document_balance(ctx, ctx.doc(), key)
}

/// The register balance that `doc` settles just before it, without its own movements, with the
/// parts of it on the debt and the advance accounts in the ledger ([`with_ledger`]): the balance of
/// the contract, or, for a document with an invoice for payment, the balance of that invoice
/// (`super::invoice`; the rest of the contract stays). The form of a document and its posting read
/// it here through bounded reads.
pub fn document_balance(
    reads: &dyn crate::posting::BoundedReads,
    doc: &crate::document::Document,
    key: SettlementKey,
) -> Result<Balance> {
    let before = MomentBound::Before(doc.moment());
    match super::invoice::settled_deal(reads, doc, key, before)? {
        Some((deal, balances)) => {
            let credit = super::invoice::credited_to(reads, doc, key.side, key.counterparty)?;
            balances.settled_crediting(deal, credit, |whole| {
                with_ledger(reads, &doc.org, doc.date, key, whole, before)
            })
        }
        None => {
            let own = Exclude::recorder(doc.id);
            balance_at(reads, &doc.org, doc.date, before, &own, key)
        }
    }
}

/// Like [`balance`], for an organization at a bound (`date` picks the policy of the accounts), with
/// the register read without the movements of `exclude` (the document itself). Both reads are
/// bounded, for a document form before posting: one register key's balance (the counterparty is its
/// first dimension) and the contract's ledger by its key.
pub fn balance_at(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    date: kernel::Date,
    at: MomentBound,
    exclude: &Exclude,
    key: SettlementKey,
) -> Result<Balance> {
    let row = ctx.key_balance_total_excluding(super::REGISTER, org, at, &key.reg_key(), exclude)?;
    let f = SettlementRecord::F;
    let currency = fx::contract_currency_strict(ctx, key.contract)?;
    let register = Balance::of_register(
        row.amount(f.amount.name())?,
        CurAmount::new(row.amount(f.cur_amount.name())?, currency),
    )
    .with_vat(row.amount(f.vat_amount.name())?);
    with_ledger(ctx, org, date, key, register, at)
}

/// Returns `register` (the register balance of a contract at `at`) with its parts on the debt and
/// advance accounts of the contract in the ledger at `at` ([`LedgerParts`]: an overpayment entered
/// on the debt account stays there and is settled by its turnover). The accounts are those of the
/// policy on `date`.
pub fn with_ledger(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    date: kernel::Date,
    key: SettlementKey,
    register: Balance,
    at: MomentBound,
) -> Result<Balance> {
    let currency = register.currency();
    // Both debt accounts, 361 / 362 (631 / 632), are measured whatever the party: a debt posted
    // earlier to the other sub-account still counts.
    let party = super::accounts::foreign_accounts(ctx, &key.counterparty.id())?;
    let accounts = SideAccounts::resolve(ctx, org, date, key.side, party)?;
    let p = Position::at(ctx, org, &accounts, key, at)?;
    let ledger = if currency.is_foreign() {
        LedgerParts {
            debt_uah: p.debt_uah,
            debt_cur: p.debt_cur,
            advance_uah: p.advance_uah,
            // The advance accounts keep no currency amount: register = debt − advance.
            advance_cur: p.debt_cur.checked_sub(register.cur)?,
        }
    } else {
        LedgerParts {
            debt_uah: p.debt_uah,
            debt_cur: CurAmount::uah(p.debt_uah),
            advance_uah: p.advance_uah,
            advance_cur: CurAmount::uah(p.advance_uah),
        }
    };
    Ok(Balance {
        ledger: Some(ledger),
        ..register
    })
}

/// Settlement position of a contract in the ledger, oriented by the side: `debt` is positive
/// when the counterparty owes us (customers) or we owe it (suppliers), `advance` is positive for
/// an advance received (customers) or issued (suppliers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub debt_uah: Amount,
    /// The amount on the debt accounts in the currency of the contract (hryvnia accounts contribute
    /// nothing; it is zero for a hryvnia contract, whose callers read the hryvnias).
    pub debt_cur: CurAmount,
    pub advance_uah: Amount,
}

/// The part of a settlements position that an account holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionPart {
    /// The debt (361 of a customer, 631 of a supplier).
    Debt,
    /// The advance (681 of a customer, 371 of a supplier).
    Advance,
}

/// The side of an entry an amount is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrySide {
    Debit,
    Credit,
}

impl Position {
    /// No position under a contract in `currency`.
    pub fn zero(currency: Currency) -> Position {
        Position {
            debt_uah: Amount::ZERO,
            debt_cur: CurAmount::zero(currency),
            advance_uah: Amount::ZERO,
        }
    }

    /// Adds `uah` / `cur` on the `entry` side of an account of the `part` of the position (an
    /// amount in another currency than that of the position is an error).
    pub(crate) fn add(
        &mut self,
        side: Side,
        part: PositionPart,
        entry: EntrySide,
        uah: Amount,
        cur: CurAmount,
    ) -> Result<()> {
        // Customers: debt is a debit balance (361), advance a credit one (681).
        // Suppliers: debt is a credit balance (631), advance a debit one (371).
        let debit_grows = match (side, part) {
            (Side::Customer, PositionPart::Debt) | (Side::Supplier, PositionPart::Advance) => true,
            (Side::Customer, PositionPart::Advance) | (Side::Supplier, PositionPart::Debt) => false,
        };
        let sign_positive = (entry == EntrySide::Debit) == debit_grows;
        let (uah, cur) = if sign_positive {
            (uah, cur)
        } else {
            (-uah, -cur)
        };
        match part {
            PositionPart::Debt => {
                self.debt_uah += uah;
                self.debt_cur = self.debt_cur.checked_add(cur)?;
            }
            PositionPart::Advance => self.advance_uah += uah,
        }
        Ok(())
    }

    /// Moves the position by the change `delta`, which must be in the currency of the position,
    /// else it is an error.
    pub(crate) fn shift(&mut self, delta: Position) -> Result<()> {
        self.debt_uah += delta.debt_uah;
        self.debt_cur = self.debt_cur.checked_add(delta.debt_cur)?;
        self.advance_uah += delta.advance_uah;
        Ok(())
    }

    /// The ledger position of a contract at a bound.
    pub fn at(
        ctx: &dyn crate::posting::BoundedReads,
        org: &Id,
        accounts: &SideAccounts,
        key: SettlementKey,
        at: MomentBound,
    ) -> Result<Position> {
        let currency = fx::contract_currency_strict(ctx, key.contract)?;
        // Every query of `at_by` names the counterparty as the first subconto, so each one is a
        // read by key.
        Position::at_by(accounts, key, currency, |q| {
            let subs = crate::SubcontoKey::new(&q.account, key.counterparty).sub2(key.contract);
            ctx.account_balance_of(org, &subs, q.by_currency, at)
        })
    }

    /// [`Position::at`] with the balances taken from `balance` (the month-end balances of a check,
    /// `CheckCtx::account_balance`). `currency` is that of the contract. The currency amount of the
    /// debt is read only for a contract in a foreign currency, by currency, and only in that
    /// currency. An amount of the key in another currency is an error of the data and is never
    /// added (Інструкція № 291, субрах. 362, 632: «у валюті, обумовленій договором»). A hryvnia
    /// contract has no currency amount (`debt_cur` 0: its callers read the hryvnias).
    pub(crate) fn at_by(
        accounts: &SideAccounts,
        key: SettlementKey,
        currency: Currency,
        balance: impl Fn(&AccountQuery) -> Result<Vec<AccBalanceRow>>,
    ) -> Result<Position> {
        let SettlementKey {
            counterparty,
            contract,
            side,
        } = key;
        let foreign = currency.is_foreign();
        let mut p = Position::zero(currency);
        for (accs, part) in [
            (&accounts.debt_accounts, PositionPart::Debt),
            (&accounts.advance_accounts, PositionPart::Advance),
        ] {
            for acc in accs {
                let mut q = AccountQuery::new(acc).sub(0, counterparty).sub(1, contract);
                if foreign {
                    q = q.by_currency();
                }
                for row in balance(&q)? {
                    let cur = match row.cur().filter(|_| foreign) {
                        Some(c) => CurAmount::zero(currency)
                            .checked_add(c)
                            .map_err(|e| {
                                crate::error::Error::business(format!(
                                    "За договором {contract} у {currency} на рахунку {} є сума в іншій валюті ({e}): розрахунки за договором ведуться в його валюті (Інструкція № 291, субрах. 362, 632 — «у валюті, обумовленій договором»). Виправте суму у валюті проводки ручною операцією",
                                    row.account
                                ))
                            })?,
                        None => CurAmount::zero(currency),
                    };
                    p.add(side, part, EntrySide::Debit, row.net(), cur)?;
                }
            }
        }
        Ok(p)
    }

    /// The change of the position made by stored entries, except those of `skip_source` (the
    /// calculator's own corrections).
    pub(crate) fn of_entries(
        entries: &[StoredGlEntry],
        skip_source: &str,
        accounts: &SideAccounts,
        side: Side,
        contract: &ContractSubs,
        currency: Currency,
    ) -> Result<Position> {
        Position::of_gl(
            entries
                .iter()
                .filter(|e| e.source != skip_source)
                .map(|e| &e.entry),
            accounts,
            side,
            contract,
            currency,
        )
    }

    /// The change of the position made by `entries` under a contract in `currency`. The currency
    /// amounts are read only for a contract in a foreign currency, as [`Position::at_by`] reads
    /// them (an amount in another currency is an error).
    pub(crate) fn of_gl<'e>(
        entries: impl IntoIterator<Item = &'e GlEntry>,
        accounts: &SideAccounts,
        side: Side,
        contract: &ContractSubs,
        currency: Currency,
    ) -> Result<Position> {
        let mut p = Position::zero(currency);
        for e in entries {
            for (entry, account, subs, cur) in [
                (EntrySide::Debit, &e.dr, &e.dr_sub, e.dr_cur),
                (EntrySide::Credit, &e.cr, &e.cr_sub, e.cr_cur),
            ] {
                if !accounts.is_key(account, subs, contract) {
                    continue;
                }
                let part = if accounts.debt_accounts.contains(account.as_str()) {
                    PositionPart::Debt
                } else {
                    PositionPart::Advance
                };
                // The amount in the currency of the contract (the key names one contract).
                let cur = match cur.filter(|_| currency.is_foreign()) {
                    Some(c) => c,
                    // saturate: an entry without a currency amount moves no currency
                    None => CurAmount::zero(currency),
                };
                p.add(side, part, entry, e.amount, cur)?;
            }
        }
        Ok(p)
    }
}

impl SideAccounts {
    /// Whether `account` with `subs` is a settlement account of the contract.
    pub(crate) fn is_key(
        &self,
        account: &str,
        subs: &[Option<String>; 3],
        contract: &ContractSubs,
    ) -> bool {
        (self.debt_accounts.contains(account) || self.advance_accounts.contains(account))
            && contract.are_in(subs)
    }

    /// Whether an entry touches a settlement account of the contract.
    pub(crate) fn touches(&self, e: &GlEntry, contract: &ContractSubs) -> bool {
        self.is_key(&e.dr, &e.dr_sub, contract) || self.is_key(&e.cr, &e.cr_sub, contract)
    }
}

/// Contracts of a counterparty within an organization (not deleted, not groups):
/// `(id, kind, currency code)`.
pub fn contracts_of(
    ctx: &dyn PostingReads,
    org: &Id,
    counterparty: Ref<Counterparty>,
) -> Result<Vec<(Id, String, String)>> {
    let mut out = Vec::new();
    for c in ctx.catalog_items(Contract::CODE, Some(org))? {
        if c.deletion_mark || c.is_group {
            continue;
        }
        if c.data.get_id("counterparty")? != Some(counterparty.id()) {
            continue;
        }
        let currency = fx::currency_of(ctx, &c)?;
        out.push((
            c.id,
            c.data
                .read_or_default(crate::core_catalogs::ContractData::F.kind)?,
            currency,
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    #[test]
    fn position_orientation() {
        let mut c = Position::zero(Currency::UAH);
        // Дт 361 1000, Кт 681 300 for a customer: debt 1000, advance 300.
        c.add(
            Side::Customer,
            PositionPart::Debt,
            EntrySide::Debit,
            a("1000"),
            CurAmount::uah(Amount::ZERO),
        )
        .unwrap();
        c.add(
            Side::Customer,
            PositionPart::Advance,
            EntrySide::Credit,
            a("300"),
            CurAmount::uah(Amount::ZERO),
        )
        .unwrap();
        assert_eq!((c.debt_uah, c.advance_uah), (a("1000"), a("300")));
        let mut s = Position::zero(Currency::UAH);
        // Кт 631 800, Дт 371 200 for a supplier: debt 800, advance 200.
        s.add(
            Side::Supplier,
            PositionPart::Debt,
            EntrySide::Credit,
            a("800"),
            CurAmount::uah(Amount::ZERO),
        )
        .unwrap();
        s.add(
            Side::Supplier,
            PositionPart::Advance,
            EntrySide::Debit,
            a("200"),
            CurAmount::uah(Amount::ZERO),
        )
        .unwrap();
        assert_eq!((s.debt_uah, s.advance_uah), (a("800"), a("200")));
    }
}
