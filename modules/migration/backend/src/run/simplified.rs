//! The balances of the simplified chart of accounts (Наказ Мінфіну № 186) on our chart (№ 291).
//!
//! One account of the simplified chart unites several accounts of ours: 37 has the debts of the
//! customers, of the accountable persons and of the other debtors. Only the analytics of a row says
//! which of them its balance belongs to. Where the analytics does not say it, the accountant chooses
//! the account of the row on the step «Рахунки»: a guess would give a counterparty a false debt from
//! the first day.

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::{FixedAsset, FixedAssetData};
use module_sdk_ledger::core_catalogs::{
    ContractData, CounterpartyData, CounterpartyKind, Item, ItemData, ItemKind,
};
use module_sdk_ledger::kinds::{Contract, Counterparty, Employee};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};

use super::Run;
use super::chart::Mapped;
use super::lists::text_of;
use super::refs::RowCtx;
use crate::dict::normalize_name;
use crate::model::{ContractKindValue, Level, SubcontoKind};
use crate::report::Place;
use crate::request::AccountMapping;
use crate::sheet::BalanceRow;

/// What says which of our accounts a row of an account of the simplified chart belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    /// The account of the asset's card.
    Asset,
    /// The depreciation account of the class of the asset.
    Depreciation,
    /// The kind of the item.
    Item,
    /// Hryvnias or a foreign currency: the two accounts.
    Currency(&'static str, &'static str),
    /// The kind of the contract; an employee is an accountable person.
    Debtors,
    /// The kind of the contract.
    Creditors,
    /// The settlement account of the tax.
    Tax,
    /// The employee.
    Wages,
    /// The side of the balance: a profit or a loss.
    Side,
    /// Nothing: the accountant chooses.
    Nothing,
}

/// The accounts of the simplified chart that unite several of ours: what tells them apart and the
/// groups of our chart that the accountant chooses from. The other accounts of Наказ № 186 are the
/// same as ours; one with sub-accounts in our chart is chosen from them.
const UNITED: &[(&str, By, &[&str])] = &[
    ("10", By::Asset, &["10", "11", "12"]),
    ("13", By::Depreciation, &["13"]),
    ("20", By::Item, &["20", "22"]),
    ("26", By::Item, &["26", "27", "28"]),
    ("30", By::Currency("301", "302"), &["30"]),
    ("31", By::Currency("311", "312"), &["31"]),
    ("37", By::Debtors, &["36", "37", "34"]),
    ("40", By::Nothing, &["40", "41", "42", "43"]),
    ("44", By::Side, &["44"]),
    ("64", By::Tax, &["64", "65"]),
    ("66", By::Wages, &["66"]),
    ("68", By::Creditors, &["63", "68", "67", "60", "62"]),
];

fn united(code: &str) -> Option<&'static (&'static str, By, &'static [&'static str])> {
    UNITED.iter().find(|(account, ..)| *account == code)
}

/// Whether `code` is an account of the simplified chart whose balances need its analytics.
pub(super) fn is_united(code: &str) -> bool {
    united(code).is_some()
}

/// What the accountant chooses an account for: the analytics of the row as the file has it.
fn analytics(row: &BalanceRow) -> Option<String> {
    let values: Vec<&str> = row.subs.iter().flatten().map(|v| v.trim()).collect();
    (!values.is_empty()).then(|| values.join(" / "))
}

/// The value of the row of a kind of subconto: by the kinds that the file names, otherwise at the
/// position that the kind has on the account.
fn value_of(row: &BalanceRow, kind: SubcontoKind, position: usize) -> Option<&str> {
    let i = match &row.kinds {
        Some(kinds) => kinds
            .iter()
            .position(|k| matches!(k, Some(Level::Kind(found)) if *found == kind))?,
        None => position,
    };
    row.subs.get(i)?.as_deref().map(str::trim)
}

impl AccountMapping {
    /// Whether the mapping is for the analytics `value` alone.
    pub(super) fn is_for(&self, value: &str) -> bool {
        self.value
            .as_deref()
            .is_some_and(|v| normalize_name(v) == normalize_name(value))
    }
}

/// A row of the file on our chart.
pub(super) struct MappedRow {
    /// The analytics that the account was found or is chosen for.
    pub(super) value: Option<String>,
    pub(super) mapped: Mapped,
}

impl Run<'_> {
    /// Maps the row: on the simplified chart by its analytics, otherwise by its account.
    pub(super) fn map_row(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<MappedRow> {
        let whole = self.map_account(&row.account);
        let united = united(&row.account);
        let of_simplified = self.req.options.simplified_chart
            && (united.is_some() || !self.chart.is_leaf(&row.account))
            && self.chart.get(&row.account).is_some();
        if !of_simplified || whole == Mapped::Skip {
            return Ok(MappedRow {
                value: None,
                mapped: whole,
            });
        }

        let value = analytics(row);
        let mapped = if let Some(chosen) = value.as_deref().and_then(|v| self.chosen_for(row, v)) {
            chosen
        } else if let Some(account) = match united {
            Some((_, by, _)) => self.by_analytics(ctx, row, *by)?,
            None => None,
        } {
            Mapped::To(account, "analytics")
        } else if matches!(whole, Mapped::To(_, "user")) {
            whole
        } else {
            Mapped::Choose(self.choices(&row.account))
        };
        Ok(MappedRow { value, mapped })
    }

    /// The account the accountant chose for the analytics `value` of the row's account.
    fn chosen_for(&self, row: &BalanceRow, value: &str) -> Option<Mapped> {
        let chosen = self
            .req
            .accounts
            .iter()
            .find(|m| m.from == row.account && m.is_for(value))?;
        match (&chosen.to, chosen.skip) {
            (_, true) => Some(Mapped::Skip),
            (Some(to), false) => Some(Mapped::To(to.clone(), "user")),
            (None, false) => None,
        }
    }

    /// The accounts of our chart that a balance of the simplified account can belong to.
    fn choices(&self, code: &str) -> Vec<String> {
        let own = [code];
        let groups: &[&str] = match united(code) {
            Some((_, _, groups)) => groups,
            None => &own,
        };
        groups
            .iter()
            .flat_map(|group| self.chart.leaves(group))
            .map(|a| a.code.clone())
            .collect()
    }

    /// Our account of the row by its analytics; `None` if the analytics does not say.
    fn by_analytics(
        &mut self,
        ctx: &ReadCtx<'_>,
        row: &BalanceRow,
        by: By,
    ) -> Result<Option<String>> {
        let account = match by {
            By::Asset => return self.asset_card_account(ctx, row),
            By::Depreciation if value_of(row, SubcontoKind::FixedAsset, 0).is_none() => None,
            By::Depreciation => {
                let asset = self.asset_card_account(ctx, row)?;
                Some(depreciation_of(asset.as_deref()).to_string())
            }
            By::Item => self.item_account(ctx, row)?,
            By::Currency(home, foreign) => Some(if self.in_foreign_currency(ctx, row)? {
                foreign.to_string()
            } else {
                home.to_string()
            }),
            By::Debtors => self.debtor_account(ctx, row)?,
            By::Creditors => self.creditor_account(ctx, row)?,
            By::Tax => value_of(row, SubcontoKind::Tax, 0)
                .and_then(|v| self.tax_of(&row.account, Some(v), None))
                .map(|_| acc::TAXES.code().to_string()),
            By::Wages => {
                value_of(row, SubcontoKind::Employee, 0).map(|_| acc::WAGES.code().to_string())
            }
            By::Side => Some(
                if (row.dr - row.cr).is_negative() {
                    acc::RETAINED_PROFIT.code()
                } else {
                    acc::UNCOVERED_LOSSES.code()
                }
                .to_string(),
            ),
            By::Nothing => None,
        };
        let Some((_, _, groups)) = united(&row.account) else {
            return Ok(None);
        };
        // An account outside the groups of the simplified account is no part of its balance.
        Ok(account.filter(|code| {
            self.chart.is_leaf(code) && groups.iter().any(|group| code.starts_with(group))
        }))
    }

    /// The account in the card of the row's asset.
    fn asset_card_account(
        &mut self,
        ctx: &ReadCtx<'_>,
        row: &BalanceRow,
    ) -> Result<Option<String>> {
        let Some(asset) = value_of(row, SubcontoKind::FixedAsset, 0) else {
            return Ok(None);
        };
        let place = place(row);
        let rc = RowCtx {
            place: &place,
            account: &row.account,
            currency: None,
        };
        let Ok(id) = self.ref_asset(ctx, &rc, asset)? else {
            return Ok(None);
        };
        let Some(card) = self.get(FixedAsset::CODE, &id) else {
            return Ok(None);
        };
        Ok(card
            .data
            .read(FixedAssetData::F.account)?
            .map(|account| account.as_str().to_string()))
    }

    /// The account of the kind of the row's item (Інструкція № 291: 201, 22, 26, 281).
    fn item_account(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<Option<String>> {
        let Some(name) = value_of(row, SubcontoKind::Item, 0) else {
            return Ok(None);
        };
        let mut found = self.by_name(ctx, Item::CODE, name)?;
        if found.is_empty() {
            found = self.find_by(ctx, Item::CODE, |i| {
                Ok(text_of(&i.data, ItemData::F.sku)? == name)
            })?;
        }
        let [id] = found.as_slice() else {
            return Ok(None);
        };
        if self.kind_unknown.contains(id) {
            return Ok(None);
        }
        let Some(card) = self.get(Item::CODE, id) else {
            return Ok(None);
        };
        let account = match card.data.read(ItemData::F.kind)? {
            Some(ItemKind::Goods) => acc::GOODS_IN_WAREHOUSE.code(),
            Some(ItemKind::Material) => acc::RAW_MATERIALS.code(),
            Some(ItemKind::LowValue) => acc::LOW_VALUE_ITEMS.code(),
            Some(ItemKind::Product) => acc::FINISHED_GOODS.code(),
            Some(ItemKind::Semi | ItemKind::Service) | None => return Ok(None),
        };
        Ok(Some(account.to_string()))
    }

    /// 37: a sale contract → 361 / 362, a purchase contract → 371, an employee → 372.
    fn debtor_account(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<Option<String>> {
        let account = match self.contract_kind_of(ctx, row)? {
            Some(ContractKindValue::Sale) if self.in_foreign_currency(ctx, row)? => {
                acc::FOREIGN_CUSTOMERS.code()
            }
            Some(ContractKindValue::Sale) => acc::DOMESTIC_CUSTOMERS.code(),
            Some(ContractKindValue::Purchase) => acc::ADVANCES_ISSUED.code(),
            Some(ContractKindValue::Commission | ContractKindValue::Other) => return Ok(None),
            None if self.is_employee(ctx, row)? => acc::ACCOUNTABLE_PERSONS.code(),
            None => return Ok(None),
        };
        Ok(Some(account.to_string()))
    }

    /// 68: a purchase contract → 631 / 632, a sale contract → 681.
    fn creditor_account(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<Option<String>> {
        let account = match self.contract_kind_of(ctx, row)? {
            Some(ContractKindValue::Purchase) if self.in_foreign_currency(ctx, row)? => {
                acc::FOREIGN_SUPPLIERS.code()
            }
            Some(ContractKindValue::Purchase) => acc::SUPPLIERS.code(),
            Some(ContractKindValue::Sale) => acc::ADVANCES_RECEIVED.code(),
            Some(ContractKindValue::Commission | ContractKindValue::Other) | None => {
                return Ok(None);
            }
        };
        Ok(Some(account.to_string()))
    }

    /// The kind of the contract that the row names. A row of a nonresident in hryvnias has none: the
    /// settlements with nonresidents are kept in a currency (362, 632), so the row is incomplete.
    fn contract_kind_of(
        &mut self,
        ctx: &ReadCtx<'_>,
        row: &BalanceRow,
    ) -> Result<Option<ContractKindValue>> {
        let (Some(owner), Some(name)) = (
            value_of(row, SubcontoKind::Counterparty, 0),
            value_of(row, SubcontoKind::Contract, 1),
        ) else {
            return Ok(None);
        };
        let key = super::lists::cp_key(None, None, owner);
        let Ok(Some(counterparty)) = self.find_counterparty(ctx, None, None, owner, &key)? else {
            return Ok(None);
        };
        let nonresident = self
            .get(Counterparty::CODE, &counterparty.id)
            .map(|c| c.data.read(CounterpartyData::F.kind))
            .transpose()?
            .flatten()
            == Some(CounterpartyKind::Nonresident);
        if nonresident && !self.in_foreign_currency(ctx, row)? {
            return Ok(None);
        }
        let key = format!("contract:{}:{}", counterparty.id, normalize_name(name));
        let Some(found) = self.find_contract(ctx, &counterparty.id, name, None, None, &key)? else {
            return Ok(None);
        };
        let Some(contract) = self.get(Contract::CODE, &found.id) else {
            return Ok(None);
        };
        let kind = text_of(&contract.data, ContractData::F.kind)?;
        Ok(ContractKindValue::parse(&kind))
    }

    /// Whether the row is of an employee: the file says so, or the only card with the name is an
    /// employee's.
    fn is_employee(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<bool> {
        let Some(name) = value_of(row, SubcontoKind::Employee, 0) else {
            return Ok(false);
        };
        if row.kinds.is_some() {
            return Ok(true);
        }
        let key = super::lists::cp_key(None, None, name);
        let counterparty = self.find_counterparty(ctx, None, None, name, &key)?;
        Ok(
            matches!(counterparty, Ok(None))
                && !self.by_name(ctx, Employee::CODE, name)?.is_empty(),
        )
    }

    /// Whether the balance of the row is in a foreign currency. A currency that is not known is an
    /// error of the row later, on either account.
    fn in_foreign_currency(&mut self, ctx: &ReadCtx<'_>, row: &BalanceRow) -> Result<bool> {
        let level = row.kinds.as_ref().and_then(|kinds| {
            let i = kinds
                .iter()
                .position(|k| matches!(k, Some(Level::Currency)))?;
            row.subs.get(i)?.as_deref()
        });
        let Some(text) = row.currency.as_deref().or(level) else {
            return Ok(false);
        };
        Ok(matches!(self.currency(ctx, text)?, Ok(Some(_)) | Err(())))
    }
}

/// The depreciation account of an asset on `account` (Інструкція № 291: 131, 132, 133). An asset
/// without a card goes to 131, where its row gets the error that the card is missing.
fn depreciation_of(account: Option<&str>) -> &'static str {
    match account {
        Some(a) if a.starts_with(acc::OTHER_TANGIBLE_ASSETS.code()) => {
            acc::OTHER_TANGIBLE_ASSET_DEPRECIATION.code()
        }
        Some(a) if a.starts_with(acc::INTANGIBLE_ASSETS.code()) => {
            acc::INTANGIBLE_ASSET_AMORTIZATION.code()
        }
        Some(_) | None => acc::FIXED_ASSET_DEPRECIATION.code(),
    }
}

fn place(row: &BalanceRow) -> Place {
    Place {
        file: row.file.clone(),
        sheet: row.sheet,
        row: row.row,
    }
}

#[cfg(test)]
mod tests {
    use super::UNITED;

    /// Every account named here is in the chart, and each has something to choose from.
    #[test]
    fn the_simplified_accounts_lead_to_accounts_of_the_chart() {
        let chart =
            module_sdk_ledger::Chart::from_accounts(module_sdk_ledger::accounts::chart_291());
        for (code, _, groups) in UNITED {
            assert!(chart.get(code).is_some(), "{code}");
            for group in *groups {
                assert!(!chart.leaves(group).is_empty(), "{code}: {group}");
            }
        }
    }
}
