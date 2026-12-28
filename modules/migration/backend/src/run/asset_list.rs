//! Rows of the fixed asset list: the core's card and the depreciation fields that the assets module
//! adds; the amounts go to `assets.opening` ([`super::AssetInfo`]).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::assets::{FixedAsset, FixedAssetData};
use module_sdk_ledger::kinds::Division;
use module_sdk_ledger::meta::address_part_name;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account as AccountCode, Kind, TypedRow};

use crate::report::MigrationNotice as N;

use super::balances::position;
use super::catalog::{Desired, Found};
use super::lists::{DEFAULT_EXPENSE_ACCOUNT, Seen, place, text_of};
use super::{AssetInfo, Run};
use crate::contract::DepreciationTerms;
use crate::dict::{dict, normalize_name};
use crate::model::{AssetMethodValue, SubcontoKind};
use crate::read::values;
use crate::report::{Issue, Place};
use crate::run::catalog::UpsertAt;
use crate::sheet::fields::fixed_assets as af;
use crate::sheet::{DataRow, Sheet};

/// The tax group that the file gives: «4», «Група 4», «4.1».
fn given_tax_group(r: &DataRow) -> Option<String> {
    let given = r.text(af::TAX_GROUP)?;
    let given = given.to_lowercase().replace("група", "").replace(',', ".");
    Some(given.trim().to_string()).filter(|g| !g.is_empty())
}

/// The amounts of a row of the list.
struct Amounts {
    cost: Option<Amount>,
    accumulated: Option<Amount>,
    tax_cost: Option<Amount>,
    tax_accumulated: Option<Amount>,
    residual: Option<Amount>,
    prior_writedowns: Option<Amount>,
    prior_impairment: Option<Amount>,
}

/// The error of the balances of an asset whose row in the list has an error: the list is there, the
/// row is what to correct.
pub(super) fn refused_asset(place: &Place, name: &str) -> Issue {
    place.at(
        "asset_row_refused",
        format!(
            "необоротний актив «{name}» є в списку ОЗ, але його рядок має помилку — виправте її у списку"
        ),
    )
}

impl Run<'_> {
    pub(super) fn asset_row(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        s: &Sheet,
        r: &DataRow,
        seen: &mut Seen,
    ) -> Result<()> {
        let p = place(s, r);
        let Some(name) = self.required_name(&p, r, af::NAME) else {
            return Ok(());
        };
        let Some(inventory) = r.text(af::INVENTORY_NUMBER) else {
            self.report.error(p.at(
                "inventory_missing",
                "не заповнено інвентарний номер — рядок не переноситься",
            ));
            return Ok(());
        };
        let Some(account) = self.asset_account(&p, r) else {
            return Ok(());
        };
        let Some(commissioned_on) = self.date_field(&p, r, s, af::COMMISSIONED_ON) else {
            return Ok(());
        };
        let Some(amounts) = self.asset_amounts(&p, r, s) else {
            return Ok(());
        };

        let f = FixedAssetData::F;
        let mut d = Desired::named(name.clone());
        d.set(f.inventory_number, inventory.clone());
        d.set(f.account, AccountCode::new(account.clone()));
        let expense_account = self.depreciation_expense(&p, r);
        // The tax useful life of a fixed asset does not come from the file: ПКУ пп. 138.3.3 fixes
        // it (the accounting one, but not less than the minimum of the group), and the card fills
        // it in and refuses any other (mod-assets). A BAS term other than the lawful one does not
        // stop the transfer: the card gets the lawful one and the row a warning
        // (`lawful_tax_life_warning`). The other cards (intangible assets, п. 138.3.4, and
        // low-value assets) keep the file's.
        let Some(bas_tax_life) = self.integer_field(&p, r, s, af::TAX_USEFUL_LIFE) else {
            return Ok(());
        };
        let tax_life_by_card = card_fills_tax_life(&account);
        let given_tax_life = bas_tax_life.filter(|_| !tax_life_by_card);
        let Some(life) = self.useful_life(&p, r, s) else {
            return Ok(());
        };
        let lives = (life, given_tax_life);
        let terms = self.depreciation_terms(&p, r, &mut d, amounts.residual, lives);
        if terms.is_none() {
            return Ok(());
        }
        d.set_opt(f.serial_number, r.text(af::SERIAL_NUMBER));
        if self.tax_group(&p, r, &mut d, &account).is_none() {
            return Ok(());
        }
        let division = r
            .text(af::DIVISION)
            .and_then(|division| self.named(ctx, Division::CODE, &p, &division));
        d.set(
            f.expense,
            CostAddress::by_kind(expense_account.clone(), [(Division::CODE, division)])?,
        );
        if division.is_some() {
            self.leave_out_division(ctx, &p, &mut d, &expense_account)?;
        }

        let key = format!("inv:{inventory}");
        if let Some(first) = seen.get(&key).cloned() {
            self.duplicate(FixedAsset::CODE, &p, &name, &d, &first);
            return Ok(());
        }
        let found = self.find_asset(&ctx.read(), &key, &inventory, &name)?;
        let (id, rec) = self.upsert(
            ctx,
            UpsertAt {
                ty: FixedAsset::CODE,
                place: &p,
                text: &name,
            },
            d.clone(),
            found,
            Some(&key),
        );
        self.report.item(rec);
        if let Some(id) = id {
            if let Some(bas) = bas_tax_life.filter(|_| tax_life_by_card) {
                self.lawful_tax_life_warning(ctx, &p, id, bas)?;
            }
            self.assets.insert(
                id,
                AssetInfo {
                    place: p.clone(),
                    commissioned_on,
                    cost: amounts.cost,
                    accumulated: amounts.accumulated,
                    tax_cost: amounts.tax_cost,
                    tax_accumulated: amounts.tax_accumulated,
                    prior_writedowns: amounts.prior_writedowns,
                    prior_impairment: amounts.prior_impairment,
                },
            );
        }
        seen.insert(key, (r.num, d, id));
        Ok(())
    }

    /// Remembers the asset of a row with an error: its balances have no card because of it, not
    /// because the list lacks it.
    pub(super) fn refuse_asset(&mut self, r: &DataRow) {
        let names = [r.text(af::NAME), r.text(af::INVENTORY_NUMBER)];
        let names = names.into_iter().flatten();
        self.refused_assets
            .extend(names.map(|n| normalize_name(&n)));
    }

    /// Whether the row of the list for the asset `name` has an error.
    pub(super) fn is_refused_asset(&self, name: &str) -> bool {
        self.refused_assets.contains(&normalize_name(name))
    }

    /// Our account of the asset: the one of the file (104 without one) through the account map.
    fn asset_account(&mut self, p: &Place, r: &DataRow) -> Option<String> {
        let text = r
            .text(af::ACCOUNT)
            .unwrap_or_else(|| module_sdk_ledger::acc::MACHINERY.code().into());
        if self.req.options.simplified_chart && text.trim() == acc::FIXED_ASSETS.code() {
            return self.simplified_asset_account(p, r, &text);
        }
        let account = self.map_simple(&text);
        if account.is_none() {
            self.report.error(p.at(
                "unknown_account",
                format!("рахунку {text} немає в плані рахунків — вкажіть відповідність на кроці «Рахунки»"),
            ));
        }
        account
    }

    /// The account of an asset of the simplified chart, where 10 has the intangible assets too: the
    /// one chosen for the asset, or the one of its tax group, whose groups are the sub-accounts
    /// (ПКУ пп. 138.3.3, п. 138.3.4).
    fn simplified_asset_account(&mut self, p: &Place, r: &DataRow, from: &str) -> Option<String> {
        let name = r.text(af::NAME);
        let chosen = self
            .req
            .accounts
            .iter()
            .filter(|m| m.from == from.trim())
            .filter(|m| name.as_deref().is_some_and(|n| m.is_for(n)))
            .find_map(|m| m.to.clone());
        let account = chosen.or_else(|| {
            given_tax_group(r).and_then(|g| dict().account_of_tax_group(&g).map(str::to_string))
        });
        if account.is_none() {
            self.report.error(p.at(
                "account_choice",
                "рахунок 10 спрощеного плану: вкажіть податкову групу активу у файлі або виберіть його рахунок на кроці «Рахунки»",
            ));
        }
        account
    }

    /// The amounts of the row; the first one that cannot be read is its error.
    fn asset_amounts(&mut self, p: &Place, r: &DataRow, s: &Sheet) -> Option<Amounts> {
        Some(Amounts {
            cost: self.amount_field(p, r, s, af::COST)?,
            accumulated: self.amount_field(p, r, s, af::ACCUMULATED)?,
            tax_cost: self.amount_field(p, r, s, af::TAX_COST)?,
            tax_accumulated: self.amount_field(p, r, s, af::TAX_ACCUMULATED)?,
            residual: self.amount_field(p, r, s, af::RESIDUAL_VALUE)?,
            prior_writedowns: self.amount_field(p, r, s, af::PRIOR_WRITEDOWNS)?,
            prior_impairment: self.amount_field(p, r, s, af::PRIOR_IMPAIRMENT)?,
        })
    }

    /// The account of the depreciation's cost address: the one of the file, 92 without one.
    fn depreciation_expense(&mut self, p: &Place, r: &DataRow) -> AccountCode {
        let given = r
            .text(af::EXPENSE_ACCOUNT)
            .and_then(|t| values::account_code(&t));
        match given {
            Some(account) => AccountCode::new(account),
            None => {
                self.report.notice(p.notice_at(
                    N::AssetExpenseAccountDefault,
                    "рахунку витрат на амортизацію у файлі немає — указано 92",
                ));
                DEFAULT_EXPENSE_ACCOUNT.account()
            }
        }
    }

    /// Leaves the division out of the depreciation's cost address if the account of the expenses keeps
    /// no divisions (Інструкція № 291) and the card would refuse it: the template has the column for
    /// every asset. One warning for the account.
    fn leave_out_division(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        p: &Place,
        d: &mut Desired,
        expense: &AccountCode,
    ) -> Result<()> {
        let account = self.chart.get(expense.code());
        let by_chart = account.is_some_and(|a| position(a, SubcontoKind::Division).is_some());
        if by_chart || !self.refuses_division(ctx, d) {
            return Ok(());
        }

        let address = CostAddress::new(expense.clone(), Analytics::default());
        d.set(FixedAssetData::F.expense, address);
        let code = expense.code();
        if !self.report.warned(N::AssetDivisionDropped, Some(code)) {
            let mut w = p.notice_at(
                N::AssetDivisionDropped,
                format!(
                    "рахунок {code} не веде аналітики «Підрозділ» (Інструкція № 291) — підрозділ у картках ОЗ із цим рахунком витрат не вказано"
                ),
            );
            w.account = Some(code.to_string());
            self.report.notice(w);
        }
        Ok(())
    }

    /// Whether the card refuses the division of its cost address: the account keeps none, and the
    /// organization has not switched such analytics on for it.
    fn refuses_division(&self, ctx: &mut WriteCtx<'_>, d: &Desired) -> bool {
        let part = address_part_name(Division::CODE);
        let field = format!("{}.{part}", FixedAssetData::F.expense.name());
        let card = CatalogItemInput {
            name: Some(d.name.clone()),
            data: Some(self.card_data(FixedAsset::CODE, d)),
            ..Default::default()
        };
        let saved = ctx.probe(|c| c.save_catalog_item(FixedAsset::CODE, card));
        // Any other refusal is reported when the card is written.
        let Err(Error::Validation { messages }) = saved else {
            return false;
        };
        messages.iter().any(|m| m.field.ends_with(&field))
    }

    /// The accounting useful life in months, from the column in months or the one in years.
    fn useful_life(&mut self, p: &Place, r: &DataRow, s: &Sheet) -> Option<Option<i64>> {
        if r.text(af::USEFUL_LIFE).is_some() {
            return self.integer_field(p, r, s, af::USEFUL_LIFE);
        }
        let years = self.integer_field(p, r, s, af::USEFUL_LIFE_YEARS)?;
        Some(years.map(|years| years * 12))
    }

    /// The method, the useful lives and the residual value: fields of the assets module. `None` with
    /// an error of the row for a method that the program does not have.
    fn depreciation_terms(
        &mut self,
        p: &Place,
        r: &DataRow,
        d: &mut Desired,
        residual: Option<Amount>,
        (life, tax_life): (Option<i64>, Option<i64>),
    ) -> Option<()> {
        let f = DepreciationTerms::F;
        if let Some(text) = r.text(af::METHOD) {
            let Some(AssetMethodValue::Method(code)) = dict().asset_methods.get(&text) else {
                self.report.error(p.at(
                    "asset_method_unsupported",
                    format!("метод амортизації «{text}» не підтримується — виберіть метод у файлі (прямолінійний, зменшення залишкової вартості, кумулятивний, виробничий)"),
                ));
                return None;
            };
            d.set(f.method, code);
        }
        d.set_opt(f.useful_life, life);
        d.set_opt(f.residual_value, residual);
        d.set_opt(f.tax_useful_life, tax_life);
        Some(())
    }

    /// The tax group: «4», «Група 4», «4.1»; if empty, it comes from the account (ПКУ пп. 138.3.3,
    /// п. 138.3.4), with a warning. `None` with an error of the row if the account gives none.
    fn tax_group(&mut self, p: &Place, r: &DataRow, d: &mut Desired, account: &str) -> Option<()> {
        let group = match given_tax_group(r) {
            Some(group) => group,
            None => {
                let Some(group) = dict().tax_groups_by_account.get(account) else {
                    self.report.error(p.at(
                        "tax_group_missing",
                        format!("для рахунку {account} податкову групу не визначити автоматично — вкажіть її у файлі"),
                    ));
                    return None;
                };
                self.report.notice(p.notice_at(N::TaxGroupDerived,
                    format!("податкової групи у файлі немає — визначено за рахунком {account}: група {group} (ПКУ пп. 138.3.3)"),
                ));
                group.clone()
            }
        };
        d.set(DepreciationTerms::F.tax_group, group);
        Some(())
    }

    /// An asset by link, by the inventory number, or by a name that only one asset has.
    fn find_asset(
        &mut self,
        ctx: &ReadCtx<'_>,
        key: &str,
        inventory: &str,
        name: &str,
    ) -> Result<Option<Found>> {
        if let Some(id) = self.linked(ctx, FixedAsset::CODE, key)? {
            return Ok(Some(Found::by(id, "link")));
        }
        let by_number = self.find_by(ctx, FixedAsset::CODE, |a| {
            Ok(text_of(&a.data, FixedAssetData::F.inventory_number)?.trim() == inventory)
        })?;
        if let Some(id) = by_number.first() {
            return Ok(Some(Found::by(*id, "inv")));
        }
        Ok(
            match self.by_name(ctx, FixedAsset::CODE, name)?.as_slice() {
                [one] => Some(Found::by(*one, "name")),
                _ => None,
            },
        )
    }
}

impl Run<'_> {
    /// The warning for a row whose tax useful life in BAS differs from the one the card filled in
    /// by ПКУ пп. 138.3.3: «у BAS податковий строк 24 міс. коротший за законний; застосовано 36
    /// міс. …». A shorter one could be lawful only under п. 43-1 підрозд. 4 розд. XX ПКУ: the file
    /// does not say so, and the warning tells how to choose it.
    fn lawful_tax_life_warning(
        &mut self,
        ctx: &WriteCtx<'_>,
        p: &Place,
        id: Id,
        bas: i64,
    ) -> Result<()> {
        let saved = match self.get(FixedAsset::CODE, &id).cloned() {
            Some(item) => Some(item),
            None => ctx.catalog_item_opt(&id)?,
        };
        let Some(lawful) = saved
            .as_ref()
            .map(|item| item.data.read(DepreciationTerms::F.tax_useful_life))
            .transpose()?
            .flatten()
        else {
            return Ok(());
        };
        if lawful == bas {
            return Ok(());
        }
        let (than, tail) = if bas < lawful {
            (
                "коротший",
                ". Якщо ви застосовували прискорену податкову амортизацію (п. 43-1 підрозд. 4 розд. XX ПКУ): скасуйте проведення «Введення залишків необоротних активів», поставте в картці «Прискорена податкова амортизація», впишіть у рядок нарахований податковий знос і проведіть документ знову",
            )
        } else {
            ("довший", "")
        };
        self.report.notice(p.notice_at(N::TaxUsefulLifeLawful,
            format!(
                "у BAS податковий строк {bas} міс. {than} за законний; застосовано {lawful} міс. — бухгалтерський строк, не менший за мінімальний строк податкової групи, інакше мінімальний (пп. 138.3.3 ПКУ). Податковий знос на дату залишків, якого немає у файлі, рахується за застосованим строком — звірте його з поданими деклараціями{tail}"
            ),
        ));
        Ok(())
    }
}

/// Whether the card for the account fills in the tax useful life itself (ПКУ пп. 138.3.3,
/// `mod-assets` `fixed_asset::validate::lawful_tax_life`): a fixed asset (102–109) or another
/// non-current tangible asset with a useful life (113–117). Land (101), library collections and
/// low-value assets (111, 112, with no accounting useful life) and intangible assets (12x,
/// п. 138.3.4) keep the term of the file.
fn card_fills_tax_life(account: &str) -> bool {
    const ACCOUNTS: &[&str] = &[
        module_sdk_ledger::acc::LAND_IMPROVEMENTS.code(),
        module_sdk_ledger::acc::BUILDINGS.code(),
        module_sdk_ledger::acc::MACHINERY.code(),
        module_sdk_ledger::acc::VEHICLES.code(),
        module_sdk_ledger::acc::TOOLS_AND_INVENTORY.code(),
        module_sdk_ledger::acc::ANIMALS.code(),
        module_sdk_ledger::acc::PERENNIAL_PLANTINGS.code(),
        module_sdk_ledger::acc::OTHER_FIXED_ASSETS.code(),
        module_sdk_ledger::acc::TEMPORARY_STRUCTURES.code(),
        module_sdk_ledger::acc::NATURAL_RESOURCES.code(),
        module_sdk_ledger::acc::RETURNABLE_CONTAINERS.code(),
        module_sdk_ledger::acc::RENTAL_ITEMS.code(),
        module_sdk_ledger::acc::OTHER_TANGIBLE_NONCURRENT_ASSETS.code(),
    ];
    ACCOUNTS.iter().any(|a| account.starts_with(a))
}
