//! The cards of the non-current assets against the accounts 10–13 in «Звірка регістрів з рахунками»
//! (the point `CardReconciliations`). The cost and the depreciation of an asset are the balances of
//! the accounts under its card, so the module accounts for them while the asset is in use; a
//! balance without a card, or under a card that was not put into use, is one the module knows
//! nothing about: it is not depreciated.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::invariants::CardRow;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::queries::state::assets_in_use;

/// A group of assets: its code and name, the accounts of the cost and of the depreciation.
struct Group {
    code: &'static str,
    label: &'static str,
    cost: &'static str,
    depreciation: &'static [&'static str],
}

const GROUPS: [Group; 3] = [
    Group {
        code: "assets.fixed_assets",
        label: "Основні засоби",
        cost: acc::FIXED_ASSETS.code(),
        depreciation: &[
            acc::FIXED_ASSET_DEPRECIATION.code(),
            acc::INVESTMENT_PROPERTY_DEPRECIATION.code(),
        ],
    },
    Group {
        code: "assets.other_tangible_assets",
        label: "Інші необоротні матеріальні активи",
        cost: acc::OTHER_TANGIBLE_ASSETS.code(),
        depreciation: &[acc::OTHER_TANGIBLE_ASSET_DEPRECIATION.code()],
    },
    Group {
        code: "assets.intangible_assets",
        label: "Нематеріальні активи",
        cost: acc::INTANGIBLE_ASSETS.code(),
        depreciation: &[acc::INTANGIBLE_ASSET_AMORTIZATION.code()],
    },
];

/// The balance of an asset (or without a card) over the accounts of one amount.
#[derive(Default)]
struct Balance {
    net: Amount,
    accounts: BTreeSet<String>,
}

/// The rows of every group: the cost and the depreciation by asset, the balance without a card
/// first.
pub fn rows(ctx: &dyn PostingReads, org: &Id, on: Date) -> Result<Vec<CardRow>> {
    let at = MomentBound::end_of_day(on);
    let in_use: HashSet<Ref<FixedAsset>> = assets_in_use(ctx, org, at)?.into_iter().collect();
    let names = ctx.names();
    let mut out = Vec::new();
    for group in &GROUPS {
        let amounts = [
            ("cost", "Первісна вартість", &[group.cost][..]),
            ("depreciation", "Знос", group.depreciation),
        ];
        for (resource, resource_label, accounts) in amounts {
            for (asset, balance) in balances(ctx, org, at, accounts)? {
                // The cost is a debit balance, the depreciation a credit one.
                let ledger_value = if resource == "cost" {
                    balance.net
                } else {
                    -balance.net
                };
                if ledger_value.is_zero() {
                    continue;
                }
                let known = asset.is_some_and(|a| in_use.contains(&a));

                out.push(CardRow {
                    register: group.code,
                    register_label: group.label,
                    resource,
                    resource_label,
                    accounts: balance.accounts.into_iter().collect(),
                    key: match asset {
                        Some(a) if known => names.get(&a.to_string()),
                        Some(a) => {
                            format!("{} — не введено в експлуатацію", names.get(&a.to_string()))
                        }
                        None => "Без картки об'єкта".to_string(),
                    },
                    key_values: asset
                        .map(|a| ("asset".to_string(), Value::String(a.to_string())))
                        .into_iter()
                        .collect(),
                    card_value: if known { ledger_value } else { Amount::ZERO },
                    ledger_value,
                });
            }
        }
    }
    Ok(out)
}

/// The balances of the accounts by asset (Дт − Кт), the balance without a card under `None`.
fn balances(
    ctx: &dyn PostingReads,
    org: &Id,
    at: MomentBound,
    accounts: &[&str],
) -> Result<BTreeMap<Option<Ref<FixedAsset>>, Balance>> {
    let mut out: BTreeMap<Option<Ref<FixedAsset>>, Balance> = BTreeMap::new();
    for account in accounts {
        for row in ctx.account_balance(org, &AccountQuery::new(account).by_subconto(1), at)? {
            if row.net().is_zero() {
                continue;
            }
            let asset = module_sdk_ledger::stored_id(
                row.sub[0].as_deref(),
                "аналітика «Основний засіб» рахунку",
            )?
            .map(Ref::new);

            let balance = out.entry(asset).or_default();
            balance.net += row.net();
            balance.accounts.insert(row.account.to_string());
        }
    }
    Ok(out)
}
