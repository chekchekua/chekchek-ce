//! Accounts of a document line by its item's kind.
//!
//! [`module_sdk_ledger::core_catalogs::item_accounts`] gives the stock, cost and revenue accounts
//! of an item (Інструкція 291, рахунки 20–28, 70, 71, 90, 94):
//!
//! | Kind | Stock | Cost of sales | Revenue |
//! |---|---|---|---|
//! | goods | 281 (`item_accounts.goodsStock`) | 902 (`item_accounts.goodsCost`) | 702 (`item_accounts.goodsRevenue`) |
//! | product (готова продукція) | 26 | 901 | 701 |
//! | semi (напівфабрикати) | 25 | 901 | 701 |
//! | material (сировина й матеріали) | 201 | 943 | 712 |
//! | low_value (МШП) | 22 | 943 | 712 |
//! | service | — | 903 | 703 |
//!
//! An explicit `item.stockAccount` replaces the stock account, the account of a row of a sale the
//! revenue account of a service (713, 719: other operating income). Revenue accounts 70x carry the item
//! as subconto; 712 «Дохід від реалізації інших оборотних активів» carries an income item and 943
//! «Собівартість реалізованих виробничих запасів» an expense item (chart of accounts), so the
//! subconto of every entry is filled by kind.
//!
//! Services under a contract by which the organization lets its property under an operating lease are
//! other operating income (713, [`crate::ports::lease_acts`]), not revenue of 703.

use module_sdk_ledger::core_catalogs::{IncomeItem, ItemKind, item_accounts};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind};

use crate::model::accounts::TradeAccounts;
use crate::ports::lease_acts;
use crate::setup::seed::{CURRENT_ASSETS_COST_ITEM, CURRENT_ASSETS_SALE_ITEM};

/// Accounts of one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineAccounts {
    pub kind: ItemKind,
    /// Stock account (`None` for services).
    pub stock: Option<String>,
    /// Cost of sales.
    pub cost: String,
    /// Revenue.
    pub revenue: String,
    /// The rent under an operating lease: other operating income.
    pub lease_income: bool,
}

impl LineAccounts {
    /// Whether sales of the item are revenue of 70 «Доходи від реалізації» (returns go to
    /// 704); otherwise it is other operating income (712), reversed directly on a return.
    pub fn sales_revenue(&self) -> bool {
        self.revenue.starts_with("70")
    }

    /// The accounts of a row that names its own revenue account.
    pub fn with_revenue(self, own: Option<&Account>) -> Self {
        match own.map(Account::code).filter(|a| !a.trim().is_empty()) {
            Some(revenue) => LineAccounts {
                revenue: revenue.to_string(),
                ..self
            },
            None => self,
        }
    }
}

/// Account resolver of a document: the policy accounts and the catalog items used as subconto
/// of 712 / 943.
pub struct Resolver {
    policy: AccountingPolicy,
    acc: TradeAccounts,
    sale_item: Option<Id>,
    /// The income item of a service on 71x: «Інші доходи» of the core.
    other_income: Option<Id>,
    cost_item: Option<Id>,
    /// The income account of the services when they are the rent of the contract.
    lease_income: Option<String>,
}

impl Resolver {
    pub fn new(ctx: &dyn PostingReads, policy: AccountingPolicy) -> Result<Self> {
        let acc = TradeAccounts::from_policy(&policy)?;
        Ok(Resolver {
            policy,
            acc,
            sale_item: ctx
                .catalog_by_code("income_item", CURRENT_ASSETS_SALE_ITEM)?
                .map(|i| i.id),
            other_income: ctx
                .catalog_by_code(IncomeItem::CODE, IncomeItem::OTHER.code())?
                .map(|i| i.id),
            cost_item: ctx
                .catalog_by_code("expense_item", CURRENT_ASSETS_COST_ITEM)?
                .map(|i| i.id),
            lease_income: None,
        })
    }

    /// The accounts of the acts under `contract` dated `date`: of an operating lease that the
    /// organization lets, the services are its rent.
    pub fn under_contract(
        mut self,
        ctx: &dyn PostingReads,
        contract: &Id,
        date: chrono::NaiveDate,
    ) -> Result<Self> {
        self.lease_income = lease_acts::income_account(ctx, contract, date)?;
        Ok(self)
    }

    pub fn for_posting(ctx: &PostingCtx<'_>) -> Result<Self> {
        Self::new(ctx, ctx.policy()?)
    }

    /// Trade accounts of the policy (settlements, VAT).
    pub fn trade(&self) -> &TradeAccounts {
        &self.acc
    }

    /// Accounts of an item. A missing item is treated as goods (validation reports it).
    pub fn accounts(&self, ctx: &dyn PostingReads, item: &Id) -> Result<LineAccounts> {
        let Some(it) = ctx.catalog_item_opt(item)? else {
            let goods = module_sdk_ledger::stock::goods_accounts(&self.policy)?;
            return Ok(LineAccounts {
                kind: ItemKind::Goods,
                stock: goods.stock.map(|a| a.to_string()),
                cost: goods.cost.into(),
                revenue: goods.revenue.to_string(),
                lease_income: false,
            });
        };
        let a = item_accounts(&it, &self.policy)?;
        let kind = ItemKind::of(&it)?;
        let rent = self
            .lease_income
            .as_ref()
            .filter(|_| kind == ItemKind::Service);
        Ok(LineAccounts {
            kind,
            stock: a.stock.map(|a| a.to_string()),
            cost: a.cost.into(),
            revenue: rent.cloned().unwrap_or_else(|| a.revenue.to_string()),
            lease_income: rent.is_some(),
        })
    }

    /// The subconto values of the income side of a line of `item` with `accounts`: for a service on
    /// 713 or 719 «Інші доходи» of the core, otherwise [`Resolver::subs`].
    pub fn income_subs(&self, accounts: &LineAccounts, item: Id) -> Vec<(&'static str, Id)> {
        let mut v = self.subs(item);
        if accounts.kind == ItemKind::Service {
            v.retain(|(kind, _)| *kind != IncomeItem::CODE);
            v.extend(self.other_income.map(|i| (IncomeItem::CODE, i)));
        }
        v
    }

    /// Subconto values of revenue / returns / cost entries of an item: the item itself for
    /// 70x, 90x, 704; the seeded income item for 712 and expense item for 943.
    pub fn subs(&self, item: Id) -> Vec<(&'static str, Id)> {
        let mut v = vec![("item", item)];
        if let Some(i) = self.sale_item {
            v.push(("income_item", i));
        }
        if let Some(i) = self.cost_item {
            v.push(("expense_item", i));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sales_revenue_is_70x_only() {
        let l = |revenue: &str| LineAccounts {
            kind: ItemKind::Goods,
            stock: None,
            cost: "902".into(),
            revenue: revenue.into(),
            lease_income: false,
        };
        assert!(l("702").sales_revenue());
        assert!(l("701").sales_revenue());
        assert!(l("703").sales_revenue());
        assert!(!l("712").sales_revenue());
        assert!(!l("713").sales_revenue());
    }
}
