//! The book of one asset: everything the ledger and the registers hold of it, read once.
//!
//! The plan of a month asks for the balances, the entries and the movements of the asset at several
//! moments ([`crate::queries::plan_bases`]), and the months a document finds not closed are planned
//! one after another ([`crate::queries::pending`]). A read per question made the menu «Створити на
//! підставі» of the opening balances scan the entries of its assets for every month. The answers at
//! a moment ([`AssetBook::balances`], [`AssetBook::usage`]) are the ones of
//! [`crate::queries::state`], which reads one moment only.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::BookCost;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::domain::accrual::Balances;
use crate::model::AssetCard;
use crate::model::accounts::HELD_ACCOUNT;
use crate::queries::special_conditions::Spans;
use crate::queries::state::{self, Usage};
use crate::registers::{HeldRecord, InUseRecord, OutputRecord, SuspendedRecord, TaxOp, TaxRecord};

/// The entries of the account `account` (its sub-accounts included) with the asset `asset` as the
/// first subconto of a side. This is a bounded read of one key (`BoundedReads::key_entries`, the
/// index of the subconto `led_core_gl_entries__ix_dr_sub`, `_cr_sub`), not of every entry of the
/// organization's account: reading them all for every asset made «Зауваження до амортизації» take
/// 3,1 s on `demo_it_diia`. The callers still check the side and the correspondence they need; the
/// read only leaves out the entries of other assets.
pub(super) fn on_asset(
    ctx: &dyn BoundedReads,
    org: &Id,
    account: &str,
    asset: Ref<FixedAsset>,
) -> Result<Vec<StoredGlEntry>> {
    ctx.key_entries(org, &SubcontoKey::new(account, asset.id()), None, None)
}

/// Whether `code` is the account `account` or one of its sub-accounts (the codes of Наказ № 291
/// extend the code of their account). This is the correspondence check that an [`on_asset`] read
/// leaves to its caller.
pub(super) fn under(code: &str, account: &str) -> bool {
    code.starts_with(account)
}

/// The entries of one account on the asset.
pub(super) struct OnAccount {
    account: String,
    asset: String,
    entries: Vec<StoredGlEntry>,
}

impl OnAccount {
    fn of(
        ctx: &dyn BoundedReads,
        org: &Id,
        account: &str,
        asset: Ref<FixedAsset>,
    ) -> Result<OnAccount> {
        Ok(OnAccount {
            account: account.to_string(),
            asset: asset.to_string(),
            entries: on_asset(ctx, org, account, asset)?,
        })
    }

    /// The entries through `at`.
    pub(super) fn through(&self, at: MomentBound) -> impl Iterator<Item = &StoredGlEntry> {
        self.entries.iter().filter(move |e| at.includes(e.moment))
    }

    pub(super) fn debited(&self, e: &StoredGlEntry) -> bool {
        under(&e.entry.dr, &self.account) && e.entry.dr_sub[0].as_deref() == Some(&*self.asset)
    }

    pub(super) fn credited(&self, e: &StoredGlEntry) -> bool {
        under(&e.entry.cr, &self.account) && e.entry.cr_sub[0].as_deref() == Some(&*self.asset)
    }

    /// The debit less the credit of an entry on the asset.
    pub(super) fn signed(&self, e: &StoredGlEntry) -> Amount {
        let side = |on: bool| if on { e.entry.amount } else { Amount::ZERO };
        side(self.debited(e)) - side(self.credited(e))
    }

    /// The net balance (debit less credit) at `at`.
    fn net(&self, at: MomentBound) -> Amount {
        self.through(at).map(|e| self.signed(e)).sum()
    }
}

/// The book of one asset (module docs).
pub struct AssetBook {
    pub org: Id,
    pub(super) cost: OnAccount,
    pub(super) depreciation: OnAccount,
    capital: OnAccount,
    held: OnAccount,
    in_use: Vec<StoredMovement>,
    for_sale: Vec<StoredMovement>,
    suspended: Vec<StoredMovement>,
    output: Vec<StoredMovement>,
    tax: Vec<(StoredMovement, TaxRecord)>,
    /// When the organization was on the special conditions of Дія Сіті.
    pub(super) special: Spans,
}

impl AssetBook {
    pub fn of(ctx: &dyn BoundedReads, org: &Id, card: &AssetCard) -> Result<AssetBook> {
        let account = |code: &str| OnAccount::of(ctx, org, code, card.id);
        // The asset is the first dimension of the registers: bounded reads of one key.
        let register =
            |code: &str| ctx.key_movements(code, org, &RegKey::of(card.id.id()), None, None);
        Ok(AssetBook {
            org: *org,
            cost: account(card.account.code())?,
            depreciation: account(card.class.depreciation_account.code())?,
            capital: account(card.class.capital_account.code())?,
            held: account(HELD_ACCOUNT.code())?,
            in_use: register(InUseRecord::CODE)?,
            for_sale: register(HeldRecord::CODE)?,
            suspended: register(SuspendedRecord::CODE)?,
            output: register(OutputRecord::CODE)?,
            tax: register(TaxRecord::CODE)?
                .into_iter()
                .map(|m| {
                    let record = TaxRecord::of(&m)?;
                    Ok((m, record))
                })
                .collect::<Result<_>>()?,
            special: Spans::of(ctx, org, card)?,
        })
    }

    /// The usage of the asset at `at` ([`state::usage`]).
    pub fn usage(&self, at: MomentBound) -> Result<Usage> {
        state::usage_of(through(&self.in_use, at), through(&self.for_sale, at))
    }

    /// The balances of the asset at `at` ([`state::balances`]).
    pub fn balances(&self, at: MomentBound) -> Balances {
        let mut out = Balances {
            cost: self.cost.net(at),
            accumulated: -self.depreciation.net(at),
            capital: self.capital.net(at),
            held_for_sale: self.held.net(at),
            ..Balances::default()
        };
        let mut held_book = Amount::ZERO;
        for (m, r) in self.tax_through(at) {
            out.tax_cost += signed(m, r.cost);
            out.tax_accumulated += signed(m, r.amount);
            held_book += signed(m, r.book.amount());
        }
        out.held_book = BookCost::new(held_book);
        out
    }

    /// The cumulative output of the asset through `at` ([`state::cumulative_output`]).
    pub fn output(&self, at: MomentBound) -> Result<Qty> {
        state::output_of(through(&self.output, at))
    }

    /// The months through `last` in which the depreciation is paused ([`state::paused_months`]).
    pub fn paused_months(
        &self,
        last: Period,
        at: MomentBound,
    ) -> Result<std::collections::BTreeSet<Period>> {
        Ok(state::paused_months(
            state::suspensions_of(through(&self.suspended, at))?,
            last,
        ))
    }

    /// The movements of the tax register through `at`.
    pub(super) fn tax_through(
        &self,
        at: MomentBound,
    ) -> impl Iterator<Item = (&StoredMovement, &TaxRecord)> {
        self.tax
            .iter()
            .filter(move |(m, _)| at.includes(m.moment))
            .map(|(m, r)| (m, r))
    }

    /// The latest «Введення залишків» of the asset through `at`.
    pub(super) fn opening(&self, at: MomentBound) -> Option<(&StoredMovement, &TaxRecord)> {
        self.tax_through(at)
            .filter(|(m, r)| r.operation == TaxOp::Opening && m.sign > 0)
            .max_by_key(|(m, _)| m.moment)
    }
}

/// The movements through `at`.
fn through(moves: &[StoredMovement], at: MomentBound) -> impl Iterator<Item = &StoredMovement> {
    moves.iter().filter(move |m| at.includes(m.moment))
}

/// An amount of a movement with its sign.
pub(super) fn signed(m: &StoredMovement, amount: Amount) -> Amount {
    if m.sign < 0 { -amount } else { amount }
}
