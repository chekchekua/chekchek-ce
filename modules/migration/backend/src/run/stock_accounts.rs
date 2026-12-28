//! The stock account of the item cards by the balances of the files. A card says which account its
//! next receipts go to (Інструкція № 291: 201 «Сировина й матеріали», 202 «Купівельні
//! напівфабрикати та комплектуючі вироби»…), and a list of items of BAS has no such column: without
//! it the balance would stay on 202 and the next receipt would go to 201.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use indexmap::IndexMap;
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind, item_accounts};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account as AccountCode, Kind, TypedRow};

use super::Run;
use super::balances::{Group, Route, position};
use crate::model::SubcontoKind;
use crate::report::{MigrationNotice as N, Place};

/// The accounts an item has balances on in the files, and the first row of them.
struct Kept<'g> {
    accounts: BTreeSet<&'g str>,
    place: &'g Place,
}

impl Run<'_> {
    /// Puts the account of the balance into the cards this run created, and warns about the cards
    /// it does not change: a card of the program with another account, an item on several accounts.
    pub(super) fn card_stock_accounts(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        groups: &[Group],
        date: NaiveDate,
    ) -> Result<()> {
        let policy = ctx.read().policy(&self.org_id, date)?;

        for (id, kept) in self.kept_on(groups) {
            let Some(card) = self.get(Item::CODE, &id).cloned() else {
                continue;
            };
            let account = match kept.accounts.first() {
                Some(only) if kept.accounts.len() == 1 => *only,
                _ => {
                    self.warn_several_accounts(&card, &kept);
                    continue;
                }
            };
            let card = self.with_kind_of_account(card, account);
            // A service has no stock account: its balance is an error of the row.
            let Some(of_card) = item_accounts(&card, &policy)?.stock else {
                continue;
            };
            if of_card.code() == account {
                self.save_stock_account(ctx, card, None, kept.place)?;
            } else if self.created.contains(&id) {
                self.save_stock_account(ctx, card, Some(account), kept.place)?;
            } else {
                let of_card = of_card.code();
                self.report.notice(kept.place.notice_at(
                    N::StockAccountNotInCard,
                    format!(
                        "залишок «{}» — на рахунку {account}, а в картці рахунок запасу {of_card}: наступні надходження підуть на {of_card}. Якщо має бути {account}, змініть «Рахунок обліку запасу» в картці",
                        card.name
                    ),
                ));
            }
        }
        Ok(())
    }

    /// The items with a debit balance in stock. 282 «Товари в торгівлі» is the account of the shop,
    /// not of the item: the same goods are on 281 in the warehouse.
    fn kept_on<'g>(&self, groups: &'g [Group]) -> IndexMap<Id, Kept<'g>> {
        let mut out: IndexMap<Id, Kept<'g>> = IndexMap::new();
        for g in groups {
            let Some(account) = self.chart.get(&g.account) else {
                continue;
            };
            let in_stock = self.route(account) == Route::Stock
                && !g.amount.is_negative()
                && g.account != acc::GOODS_IN_RETAIL.code();
            let item = position(account, SubcontoKind::Item)
                .and_then(|i| g.subs.get(i).copied().flatten());
            if let (true, Some(item)) = (in_stock, item) {
                let kept = out.entry(item).or_insert_with(|| Kept {
                    accounts: BTreeSet::new(),
                    place: &g.place,
                });
                kept.accounts.insert(&g.account);
            }
        }
        out
    }

    /// The card with the kind its account names, if the file did not say the kind.
    fn with_kind_of_account(&self, mut card: CatalogItem, account: &str) -> CatalogItem {
        if self.kind_unknown.contains(&card.id)
            && let Some(kind) = ItemKind::of_stock_account(account)
        {
            card.data.write(ItemData::F.kind, kind);
        }
        card
    }

    /// Saves a created card with its kind and, if the kind does not give it, the stock account.
    /// A card that nothing changes is not saved.
    fn save_stock_account(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        card: CatalogItem,
        account: Option<&str>,
        place: &Place,
    ) -> Result<()> {
        let mut data = card.data.clone();
        if let Some(account) = account {
            data.write(ItemData::F.stock_account, AccountCode::new(account));
        }
        let unchanged = self
            .get(Item::CODE, &card.id)
            .is_some_and(|stored| stored.data == data);
        if unchanged {
            return Ok(());
        }

        let changes = self.changes_of_new(&ctx.read(), Item::CODE, &card.name, &data);
        let input = CatalogItemInput {
            id: Some(card.id),
            code: Some(card.code),
            name: Some(card.name.clone()),
            data: Some(data),
            ..Default::default()
        };
        match self.save(ctx, Item::CODE, input, place) {
            Ok(_) => self
                .report
                .changes_of_created(Item::CODE, &card.name, changes),
            // The kind of the file does not allow the account («Товар» on 201): the accountant
            // decides which of the two is wrong.
            Err(refused) => self.report.notice(place.notice_at(
                N::StockAccountNotInCard,
                format!(
                    "рахунок залишку «{}» у картку не записано: {}",
                    card.name, refused.message
                ),
            )),
        }
        Ok(())
    }

    fn warn_several_accounts(&mut self, card: &CatalogItem, kept: &Kept<'_>) {
        let accounts: Vec<&str> = kept.accounts.iter().copied().collect();
        self.report.notice(kept.place.notice_at(
            N::StockAccountNotInCard,
            format!(
                "залишки «{}» — на рахунках {}, а рахунок запасу в картці один: перевірте «Рахунок обліку запасу», на нього підуть наступні надходження",
                card.name,
                accounts.join(" і ")
            ),
        ));
    }
}
