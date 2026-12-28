//! The method of valuing issues by group of items. НП(С)БО 9 п. 16 requires one method for the units
//! of the same purpose and the same conditions of use, so stock of a different purpose may have
//! another method. The accounting policy names one method for the whole stock
//! ([`AccountingPolicy::inventory_method`]) and, as an option, the groups of items that have their
//! own ([`GroupMethods`], key `inventoryMethodByGroup`).
//!
//! An item takes the method of the nearest of its groups that the policy names, otherwise that of
//! the whole stock ([`ItemMethods::of_item`]). Without named groups no card is read, and every
//! figure is the same as before the option existed.
//!
//! An item that already has stock movements does not move between groups with different methods
//! ([`refuse_move`]): the cost of its past issues would change without a decision of the enterprise
//! (НП(С)БО 6). The method of a group is changed by a new edition of the policy from its first day.

use std::collections::{BTreeMap, BTreeSet};

use kernel::{Date, Id};

use crate::accounting::kinds::Item;
use crate::accounting::policy::{AccountingPolicy, InventoryMethod, PolicyReadExt};
use crate::accounting::stock::register::StockRecord;
use crate::app::Policy;
use crate::catalog::CatalogItem;
use crate::error::{FieldError, Result};
use crate::meta::ChoiceParam;
use crate::platform::ledger::info::ACCOUNTING_POLICY;
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::{Kind, Ref};

/// The option of «Основні положення» that names the groups with their own method (a top-level key of
/// the record, clause 1.8 of the order). Not set: the method of clause 1.1 for the whole stock, and
/// the order has no such clause.
#[derive(crate::typed::DocFields, crate::policy::PolicySection, Debug, Clone, PartialEq)]
#[policy(section = "core", flat, check = GroupMethods::problems_of)]
pub struct GroupMethods {
    #[field(
        label = "Інший метод оцінки вибуття для груп запасів",
        hint = "Для запасів однакового призначення й однакових умов використання — один метод (НП(С)БО 9 п. 16). Групу, якої тут немає, оцінюють за загальним методом; підгрупа має метод своєї групи"
    )]
    #[option(element)]
    pub inventory_method_by_group: Option<Vec<GroupMethod>>,
}

/// A group of items and the method of its issues, one row of the table on the policy form.
#[derive(crate::typed::DocFields, Debug, Clone, PartialEq)]
pub struct GroupMethod {
    #[field(
        label = "Група номенклатури",
        choice(ChoiceParam::is_group(true).message(
            "«{value}» не є групою номенклатури: метод оцінки вказують для групи запасів",
        ))
    )]
    pub group: Ref<Item>,
    #[field(label = "Метод оцінки вибуття")]
    pub method: InventoryMethod,
}
crate::policy_group!(GroupMethod);

impl GroupMethods {
    /// One row per group.
    fn problems_of(&self) -> Vec<FieldError> {
        let mut seen = BTreeSet::new();
        self.rows()
            .enumerate()
            .filter(|(_, r)| !seen.insert(r.group.id()))
            .map(|(i, _)| {
                FieldError::new(
                    format!("{METHOD_BY_GROUP_KEY}[{i}].group"),
                    "Цю групу вже вказано вище: для групи — один метод оцінки (НП(С)БО 9 п. 16)",
                )
            })
            .collect()
    }

    fn rows(&self) -> impl Iterator<Item = &GroupMethod> {
        self.inventory_method_by_group.iter().flatten()
    }
}

/// The policy key of [`GroupMethods`].
pub const METHOD_BY_GROUP_KEY: &str = GroupMethods::F.inventory_method_by_group.name();

/// Registers [`GroupMethods`] as clause 1.8 of «Основні положення».
pub(crate) fn register_policy(app: &mut crate::app::CoreBuilder<'_>) {
    app.policy(Policy::typed::<GroupMethods>(|_, f| {
        f.clause(8)
            .norm_verified("НП(С)БО 9 «Запаси»", "п. 16", 2023, 1, 1)
            .into()
    }));
}

/// The methods of an accounting policy: the one of the whole stock and those of the named groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMethods {
    whole: InventoryMethod,
    groups: BTreeMap<Id, InventoryMethod>,
}

impl ItemMethods {
    /// The methods that `policy` sets.
    pub fn of(policy: &AccountingPolicy) -> Result<Self> {
        Ok(ItemMethods {
            whole: policy.inventory_method,
            groups: policy
                .section::<GroupMethods>()?
                .rows()
                .map(|r| (r.group.id(), r.method))
                .collect(),
        })
    }

    /// The methods in force for `org` on `date`.
    pub fn on(ctx: &dyn BoundedReads, org: &Id, date: Date) -> Result<Self> {
        Self::of(&ctx.policy(org, date)?)
    }

    /// The method of `item`: that of the nearest of its groups that the policy names, otherwise
    /// that of the whole stock.
    pub fn of_item(&self, ctx: &dyn BoundedReads, item: Ref<Item>) -> Result<InventoryMethod> {
        if self.groups.is_empty() {
            return Ok(self.whole);
        }
        Ok(self.of_groups(&ancestors(ctx, ctx.catalog_item_opt(&item.id())?)?))
    }

    /// The method of an item whose groups are `groups`, nearest first: a named group overrides the
    /// method of the whole stock.
    fn of_groups(&self, groups: &[Id]) -> InventoryMethod {
        match groups.iter().find_map(|g| self.groups.get(g)) {
            Some(own) => *own,
            None => self.whole,
        }
    }
}

/// The method of valuing the issues of `item` for `org` on `date`.
pub fn method_of(
    ctx: &dyn BoundedReads,
    org: &Id,
    item: Ref<Item>,
    date: Date,
) -> Result<InventoryMethod> {
    ItemMethods::on(ctx, org, date)?.of_item(ctx, item)
}

/// The groups of a card, nearest first (a ring of groups ends at the first repeated one).
fn ancestors(ctx: &dyn BoundedReads, card: Option<CatalogItem>) -> Result<Vec<Id>> {
    let mut out: Vec<Id> = Vec::new();
    let mut next = card.and_then(|c| c.parent);
    while let Some(id) = next {
        if out.contains(&id) {
            break;
        }
        out.push(id);
        next = ctx.catalog_item_opt(&id)?.and_then(|c| c.parent);
    }
    Ok(out)
}

/// The number of the dimension «Номенклатура» of the register `stock` (`d2`).
const ITEM_DIM: usize = 2;

/// Refuses to save `card` under another group when an item that already has stock movements (the
/// card itself, or one inside it for a group) would change its method in some edition of the policy
/// of some organization.
pub(crate) fn refuse_move(
    ctx: &dyn PostingReads,
    card: &CatalogItem,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let Some(stored) = ctx.catalog_item_opt(&card.id)? else {
        return Ok(());
    };
    if stored.parent == card.parent {
        return Ok(());
    }
    let mut editions: Vec<ItemMethods> = Vec::new();
    for org in ctx.organizations()? {
        for r in ctx.info_history(ACCOUNTING_POLICY, Some(&org.id), &[])? {
            let methods = ItemMethods::on(ctx, &org.id, r.period)?;
            if !methods.groups.is_empty() && !editions.contains(&methods) {
                editions.push(methods);
            }
        }
    }
    if editions.is_empty() {
        return Ok(());
    }
    let before = ancestors(ctx, Some(stored))?;
    let after = ancestors(ctx, Some(card.clone()))?;
    for (item, inside) in moved_items(ctx, card)? {
        let groups = |above: &[Id]| [inside.as_slice(), above].concat();
        for methods in &editions {
            if methods.of_groups(&groups(&before)) != methods.of_groups(&groups(&after)) {
                errors.push(FieldError::new("parent", format!(
                    "У новій групі інший метод оцінки вибуття, а товар «{}» уже рухався: перенесення змінило б собівартість минулих списань. Залиште групу або створіть для нових надходжень окрему картку. Щоб змінити метод оцінки групи, запишіть нову редакцію облікової політики з потрібної дати",
                    item.name
                )));
                return Ok(());
            }
        }
    }
    Ok(())
}

/// The items with stock movements that move with `card`, each with its groups from the nearest one
/// up to `card` (none for an item moved itself).
fn moved_items(ctx: &dyn PostingReads, card: &CatalogItem) -> Result<Vec<(CatalogItem, Vec<Id>)>> {
    let moved =
        |id: &Id| ctx.has_movements_with_dim(&[StockRecord::CODE], ITEM_DIM, &id.to_string());
    if !card.is_group {
        return Ok(if moved(&card.id)? {
            vec![(card.clone(), Vec::new())]
        } else {
            Vec::new()
        });
    }
    let mut inside: BTreeMap<Id, Vec<CatalogItem>> = BTreeMap::new();
    for c in ctx.catalog_items(Item::CODE, None)? {
        if let Some(parent) = c.parent {
            inside.entry(parent).or_default().push(c);
        }
    }
    let mut out = Vec::new();
    let mut open = vec![(card.id, vec![card.id])];
    while let Some((group, path)) = open.pop() {
        for c in inside.remove(&group).into_iter().flatten() {
            if c.is_group {
                open.push((c.id, [&[c.id], path.as_slice()].concat()));
            } else if moved(&c.id)? {
                out.push((c, path.clone()));
            }
        }
    }
    Ok(out)
}
