//! «Магазин (торгова точка)» `retail.store`: a shop of the organization on a retail warehouse, kept
//! at sale prices (282/285) or at cost (281), with or without item accounting (АТТ / НТТ), and the
//! [`Store`] that the documents, the closing and the reports read.
//!
//! The card is a struct ([`RetailStoreData`]), from which the catalog metadata is generated.

use module_sdk_ledger::core_catalogs::{WarehouseData, WarehouseKind, data_error};
use module_sdk_ledger::kernel::Katottg;
use module_sdk_ledger::kinds::{CashDesk, Contract, Counterparty, Employee, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CardDraft, CatalogInvariants};

use module_sdk_ledger::typed::{CatalogFields, FieldEnum, FieldSet, Kind, Ref};

use crate::registers::retail_stock::RetailStockRecord;

module_sdk_ledger::catalog_kind!(
    /// «Магазин (торгова точка)».
    pub RetailStore = "retail.store"
);
module_sdk_ledger::typed_catalog!(RetailStore => RetailStoreData);

/// Code of the store catalog.
pub const RETAIL_STORE: &str = RetailStore::CODE;

/// The responsible person of a new store, taken from the card of its warehouse.
pub const STORE_RESPONSIBLE: &str = "retail.storeResponsible";
/// The address of a new store, taken from the card of its warehouse.
pub const STORE_ADDRESS: &str = "retail.storeAddress";

/// How a store keeps its goods (`priceAccounting`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceAccounting {
    /// At sale prices: 282 at the retail prices, the markup on 285 (П(С)БО 9 п. 22).
    #[value(code = "SALE", label = "У цінах продажу (282/285)")]
    Sale,
    /// At cost: an ordinary warehouse on 281.
    #[value(code = "COST", label = "За собівартістю (281)")]
    Cost,
}

/// Values of `priceAccounting`.
pub const PRICE_ACCOUNTING: &[(&str, &str)] = PriceAccounting::OPTIONS;

/// The card of a store (`retail_store.data`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct RetailStoreData {
    #[field(
        label = "Склад магазину",
        summary,
        key,
        choice(
            ChoiceParam::values(
                WarehouseData::F.kind.name(),
                &[WarehouseKind::Retail.code()]
            )
            .message(
                "Склад «{value}» не є роздрібним: для магазину вкажіть склад виду «Роздрібний»"
            )
        ),
        hint = "Склад виду «Роздрібний»; один склад — один магазин"
    )]
    pub warehouse: Ref<Warehouse>,
    /// A search key: the store picker of «Введення залишків роздробу» offers only the stores at
    /// sale prices (`documents::fields::sale_price_store`).
    #[field(
        key,
        label = "Облік товарів",
        default_value(json!(PriceAccounting::Sale.code())),
        hint = "У цінах продажу — товари на 282 за роздрібними цінами, націнка на 285 (НП(С)БО 9 п. 22)",
        facet = "Облік"
    )]
    pub price_accounting: PriceAccounting,
    /// A blank value is АТТ (the earlier default of the card).
    #[field(
        label = "Облік за номенклатурою (АТТ)",
        default_value(json!(true)),
        hint = "Так — автоматизована точка: 282 за товарами з кількістю; ні — сумовий облік (НТТ)",
        facet = "Облік"
    )]
    pub item_accounting: Option<bool>,
    #[field(label = "Каса магазину", facet = "Розрахунки")]
    pub cash_desk: Ref<CashDesk>,
    #[field(
        label = "Фіскальний номер ПРРО",
        hint = "10 цифр; якщо в магазині кілька ПРРО, номер вказують у кожному Z-звіті",
        facet = "Розрахунки"
    )]
    pub prro_fiscal_number: Option<String>,
    /// The other ПРРО of the shop: with [`Self::prro_fiscal_number`], the ones whose Z-reports the
    /// shop accepts ([`Store::prro_problem`]).
    #[field(
        label = "Інші ПРРО магазину",
        hint = "Фіскальні номери через кому, якщо в магазині кілька ПРРО: Z-звіт з номером, якого немає в картці, не записується",
        facet = "Розрахунки"
    )]
    pub other_prro_numbers: Option<String>,
    /// The agent of «Інша форма оплати» of a Z-report: a delivery service or an aggregator that
    /// takes the buyers' money and transfers it to the shop.
    #[field(
        label = "Платіжний агент («інша форма оплати»)",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.payment_agent_contract.name()),
        hint = "Служба доставки чи агрегатор, які приймають оплату замовлень магазину: «інша форма» Z-звіту — на розрахунках з ними (377)",
        facet = "Розрахунки"
    )]
    pub payment_agent: Option<Ref<Counterparty>>,
    #[field(
        label = "Договір з платіжним агентом",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(
            Self::F.payment_agent.name(),
            crate::documents::retail_agent_payment::AGENT_CONTRACTS
        ),
        facet = "Розрахунки"
    )]
    pub payment_agent_contract: Option<Ref<Contract>>,
    // Named `responsible`, as on the other cards (one name for the role): it is the core's shared
    // field (`module_sdk_ledger::people::mvo_of_card`). The check is soft: an employee dismissed
    // since then stays selectable with a notice. The personnel records evaluate «працює»
    // (`module_sdk_ledger::people::EMPLOYED_ON`, which is inactive without them).
    #[field(
        label = "Матеріально відповідальна особа",
        facet = "Облік",
        derived(STORE_RESPONSIBLE, &["warehouse"]),
        meta = module_sdk_ledger::people::mvo_of_card
    )]
    pub responsible: Option<Ref<Employee>>,
    #[field(
        label = "Адреса",
        ctor = text,
        derived(STORE_ADDRESS, &["warehouse"]),
        facet = "Контакти"
    )]
    pub address: Option<String>,
    /// The territory of додаток 5 to the excise return.
    #[field(
        label = "Код за КАТОТТГ",
        hint = "Для декларації з акцизного податку: код громади (третій рівень) або району міста. Порожньо — код з адреси складу магазину",
        pattern(r"^UA\d{17}$"),
        facet = "Контакти"
    )]
    pub katottg: Option<Katottg>,
    #[field(label = "Банк-еквайр", facet = "Розрахунки")]
    pub acquirer: Option<Ref<Counterparty>>,
}

/// A store resolved from the catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct Store {
    pub id: Ref<RetailStore>,
    pub org: Id,
    pub name: String,
    /// The warehouse of the store (`warehouse.kind = retail`).
    pub warehouse: Ref<Warehouse>,
    /// Accounting at sale prices on 282/285 (`priceAccounting = sale`); otherwise the store is
    /// an ordinary warehouse on 281 at cost.
    pub at_sale_prices: bool,
    /// АТТ (goods by item with quantities) or НТТ (amounts only).
    pub item_accounting: bool,
    pub cash_desk: Option<Ref<CashDesk>>,
    pub prro: String,
    /// The numbers of the other ПРРО of the shop.
    pub other_prros: Vec<String>,
    /// The agent of «Інша форма оплати» and the contract with it.
    pub payment_agent: Option<Ref<Counterparty>>,
    pub payment_agent_contract: Option<Ref<Contract>>,
    pub responsible: Option<Ref<Employee>>,
    pub address: String,
    /// The code of the territory on the card of the store ([`Store::territory`]).
    pub katottg: Option<Katottg>,
    pub acquirer: Option<Ref<Counterparty>>,
}

impl Store {
    fn from_item(item: &CatalogItem) -> Result<Store> {
        let org = item.org.ok_or_else(|| {
            Error::business(format!(
                "Магазин «{}» не прив'язаний до організації",
                item.name
            ))
        })?;
        let d = item.data_draft::<RetailStoreData>().strict()?;
        let warehouse = d.warehouse.ok_or_else(|| {
            Error::business(format!(
                "У магазині «{}» не вказано склад магазину",
                item.name
            ))
        })?;
        Ok(Store {
            id: Ref::new(item.id),
            org,
            name: item.name.clone(),
            warehouse,
            // A blank accounting method means «at sale prices», the default of the card.
            at_sale_prices: match d.price_accounting {
                Some(PriceAccounting::Cost) => false,
                Some(PriceAccounting::Sale) | None => true,
            },
            // saturate: a blank flag is АТТ, the default of the card (as in `ports/retail_pricing.rs`)
            item_accounting: d.item_accounting.unwrap_or(true),
            cash_desk: d.cash_desk,
            // saturate: a store without a PRRO has no fiscal number
            prro: d.prro_fiscal_number.unwrap_or_default(),
            other_prros: prro_list(d.other_prro_numbers.as_deref()),
            payment_agent: d.payment_agent,
            payment_agent_contract: d.payment_agent_contract,
            responsible: d.responsible,
            // saturate: a store without an address has none
            address: d.address.unwrap_or_default(),
            katottg: d.katottg,
            acquirer: d.acquirer,
        })
    }

    /// Loads a store and checks that it belongs to the organization (`field` is the error path).
    pub fn load(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        id: &Ref<RetailStore>,
        field: &str,
    ) -> Result<Store> {
        let item = ctx.catalog_item_of(RetailStore::CODE, &id.id())?;
        if item.org.as_ref() != Some(org) {
            return Err(Error::field(
                field,
                format!("Магазин «{}» належить іншій організації", item.name),
            ));
        }
        if item.deletion_mark {
            return Err(Error::field(
                field,
                format!("Магазин «{}» позначено на вилучення", item.name),
            ));
        }
        Self::from_item(&item)
    }

    /// The store of a document, from the reference in its header field `store` (`field` is the
    /// field name).
    pub fn of_ref(
        ctx: &dyn PostingReads,
        doc: &Document,
        store: Ref<RetailStore>,
        field: &str,
    ) -> Result<Store> {
        Self::load(ctx, &doc.org, &store, field)
    }

    /// The store kept on a warehouse, if any (any organization).
    pub fn by_warehouse(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        warehouse: Ref<Warehouse>,
    ) -> Result<Option<Store>> {
        match stores_on_warehouse(ctx, warehouse)?.first() {
            Some(item) => Store::from_item(item).map(Some),
            None => Ok(None),
        }
    }

    /// The store of organization `org` on a warehouse, if any. It reads only the stores of `org`,
    /// so the verdict on a document that reads it does not depend on other organizations (a verdict
    /// that read another organization's rows is never kept).
    pub fn of_org_by_warehouse(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        warehouse: Ref<Warehouse>,
    ) -> Result<Option<Store>> {
        match stores_on_warehouse_of(ctx, warehouse, Some(*org))?.first() {
            Some(item) => Store::from_item(item).map(Some),
            None => Ok(None),
        }
    }

    /// Stores of an organization (not marked for deletion), by name: the whole catalog of the
    /// organization or an error (a bounded page).
    pub fn of_org(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id) -> Result<Vec<Store>> {
        let mut out = Vec::new();
        for item in ctx.catalog_items_page(RetailStore::CODE, Some(org))? {
            out.push(Store::from_item(&item)?);
        }
        out.sort_by_cached_key(|s| module_sdk_ledger::catalog::uk_sort_key(&s.name));
        Ok(out)
    }

    /// The territory of the store for the excise return: the code of its card, or of the address of
    /// its warehouse when that code is of the level the form asks for («третім або додатковим …
    /// рівнем», примітка to додаток 5: a community, a city district; Київ and Севастополь are of
    /// the first level).
    pub fn territory(&self, ctx: &dyn module_sdk_ledger::BoundedReads) -> Result<Option<Katottg>> {
        if let Some(code) = &self.katottg {
            return Ok(Some(*code));
        }
        let card = ctx.catalog_item_of(Warehouse::CODE, &self.warehouse.id())?;
        let address = card.data_draft::<WarehouseData>().strict()?.address;
        Ok(address
            .and_then(|address| address.katottg())
            .filter(|code| matches!(code.level(), 3 | 5) || code.special_status_city()))
    }

    /// Whether the card names `prro` among the ПРРО of the shop.
    fn has_prro(&self, prro: &str) -> bool {
        self.prro == prro || self.other_prros.iter().any(|other| other == prro)
    }

    /// Why a Z-report of the ПРРО `prro` is not one of this shop: the number belongs to another shop
    /// of the organization, or the card names the ПРРО of the shop and this is none of them. `None`:
    /// the report may be booked. A card without numbers accepts any ПРРО that no other shop has.
    pub fn prro_problem(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        prro: &str,
    ) -> Result<Option<String>> {
        if prro.is_empty() || self.has_prro(prro) {
            return Ok(None);
        }
        if let Some(other) = Store::of_org(ctx, &self.org)?
            .iter()
            .find(|other| other.id != self.id && other.has_prro(prro))
        {
            return Ok(Some(format!(
                "ПРРО {prro} належить магазину «{}», а не «{}»: виберіть той магазин",
                other.name, self.name
            )));
        }
        if self.prro.is_empty() && self.other_prros.is_empty() {
            return Ok(None);
        }
        Ok(Some(format!(
            "ПРРО {prro} немає в картці магазину «{}»: перевірте номер або додайте його в поле «Інші ПРРО магазину»",
            self.name
        )))
    }

    /// Error unless the store keeps its goods at sale prices (the documents of the module).
    pub fn require_sale_prices(&self, field: &str) -> Result<()> {
        if self.at_sale_prices {
            Ok(())
        } else {
            Err(Error::field(
                field,
                format!(
                    "Магазин «{}» обліковується за собівартістю (рахунок 281): для нього \
                     використовуйте складські документи («Переміщення», «Списання», \
                     «Інвентаризація»)",
                    self.name
                ),
            ))
        }
    }
}

/// The fiscal numbers of a list separated by commas or spaces.
fn prro_list(text: Option<&str>) -> Vec<String> {
    text.into_iter()
        .flat_map(|text| text.split([',', ';', ' ']))
        .filter(|number| !number.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| c.is_ascii_digit())
}

/// Whether the warehouse already has movements of goods (retail or wholesale).
fn has_movements(ctx: &dyn PostingReads, warehouse: Ref<Warehouse>) -> Result<bool> {
    ctx.has_movements_with_dim(
        &[RetailStockRecord::CODE, module_sdk_ledger::stock::STOCK],
        1,
        &warehouse.to_string(),
    )
}

/// «Магазин (торгова точка)».
pub struct RetailStoreCatalog;

impl CatalogType for RetailStoreCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        let f = <RetailStoreData as FieldSet>::F;
        CatalogTypeMeta::of(RETAIL_STORE, "Магазин (торгова точка)", "Магазини")
            .search_by(&["code", "name", f.prro_fiscal_number.name()])
            .org_scoped()
            // Posting finds the store of a document by its warehouse (`stores_on_warehouse`), and
            // the documents name the warehouse, so a change of the store replays the keys of the
            // documents that name it (`Reads::ANY_POSTED`).
            .found_by(f.warehouse.name())
            // Semantic groups (`facet` of the fields); the warehouse is the shop itself. The cash
            // desk, the ПРРО (реєстратор розрахункових операцій) and the acquirer are the means of
            // settlements with the buyers.
            .data_of::<RetailStoreData>()
    }
}

/// The invariants of «Магазин (торгова точка)» (`module_sdk_ledger::typed::CatalogInvariants`): the
/// warehouse is retail and belongs to only one store, the cash desk belongs to the organization,
/// the fiscal number of the ПРРО is checked, and the accounting method changes only while the store
/// has no goods.
impl CatalogInvariants for RetailStore {
    type Reading = CardDraft<RetailStore>;

    fn check(
        card: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        if card.item.is_group {
            return Ok(());
        }
        let f = <RetailStoreData as FieldSet>::F;
        card.strict_problems()?;
        let item = &card.item;
        let d = &card.data;
        if let Some(wh) = d.warehouse {
            if let Some(w) = ctx.catalog_item_opt(&wh.id())?
                && w.catalog_type == Warehouse::CODE
                // saturate(input): `check` reads a form, a card or a draft before it is saved; the
                // generic check on save reports a malformed field
                && w.data_draft::<WarehouseData>().value.kind != Some(WarehouseKind::Retail)
            {
                errors.push(data_error(
                    f.warehouse,
                    format!(
                        "Склад «{}» не є роздрібним: для магазину вкажіть склад виду «Роздрібний»",
                        w.name
                    ),
                ));
            }
            for other in ctx.catalog_items(RetailStore::CODE, None)? {
                if other.id != item.id
                    && !other.deletion_mark
                    && other.data_draft::<RetailStoreData>().strict()?.warehouse == Some(wh)
                {
                    errors.push(data_error(
                        f.warehouse,
                        format!(
                            "Склад «{}» уже належить магазину «{}»",
                            ctx.repr(&wh.id().to_string())?,
                            other.name
                        ),
                    ));
                }
            }
        }
        if let Some(desk) = d.cash_desk
            && let Some(dk) = ctx.catalog_item_opt(&desk.id())?
            && dk.catalog_type == CashDesk::CODE
            && item.org.is_some()
            && dk.org != item.org
        {
            errors.push(data_error(
                f.cash_desk,
                format!("Каса «{}» належить іншій організації", dk.name),
            ));
        }
        if let Some(prro) = &d.prro_fiscal_number
            && !digits(prro, 10)
        {
            errors.push(data_error(
                f.prro_fiscal_number,
                "Фіскальний номер ПРРО має містити 10 цифр",
            ));
        }
        if prro_list(d.other_prro_numbers.as_deref())
            .iter()
            .any(|number| !digits(number, 10))
        {
            errors.push(data_error(
                f.other_prro_numbers,
                "Вкажіть фіскальні номери ПРРО по 10 цифр через кому",
            ));
        }
        if d.payment_agent.is_some() && d.payment_agent_contract.is_none() {
            errors.push(data_error(
                f.payment_agent_contract,
                "Вкажіть договір з платіжним агентом",
            ));
        }
        // The accounting method changes only while the store has no goods.
        if let Some(stored) = ctx.catalog_item_opt(&item.id)?
            && stored.catalog_type == RetailStore::CODE
        {
            // saturate: an invalid card (refused by the checks above) is not compared
            let old = Store::from_item(&stored).ok();
            // saturate: an invalid card (refused by the checks above) is not compared
            let new = Store::from_item(item).ok();
            if let (Some(old), Some(new)) = (old, new) {
                let changed = old.item_accounting != new.item_accounting
                    || old.at_sale_prices != new.at_sale_prices
                    || old.warehouse != new.warehouse;
                if changed && has_movements(ctx, old.warehouse)? {
                    const TEXT: &str = "Змінити спосіб обліку можна лише для магазину без залишків";
                    errors.push(if old.item_accounting != new.item_accounting {
                        data_error(f.item_accounting, TEXT)
                    } else if old.at_sale_prices != new.at_sale_prices {
                        data_error(f.price_accounting, TEXT)
                    } else {
                        data_error(f.warehouse, TEXT)
                    });
                }
            }
        }
        Ok(())
    }
}

/// The stores (of any organization; not groups, not marked for deletion) on `warehouse`, found by a
/// condition on their field «Склад». A warehouse is the store of at most one card, so there are
/// only a few rows and the page is never cut.
pub(crate) fn stores_on_warehouse(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    warehouse: Ref<Warehouse>,
) -> Result<Vec<CatalogItem>> {
    stores_on_warehouse_of(ctx, warehouse, None)
}

/// [`stores_on_warehouse`] limited to the organization `org` (`None`: all organizations).
fn stores_on_warehouse_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    warehouse: Ref<Warehouse>,
    org: Option<Id>,
) -> Result<Vec<CatalogItem>> {
    let mut filter = module_sdk_ledger::catalog::CatalogFilter {
        catalog_type: RetailStore::CODE.to_string(),
        org,
        is_group: Some(false),
        limit: Some(module_sdk_ledger::catalog::PAGE_MAX),
        ..Default::default()
    };
    filter.data_in.insert(
        RetailStoreData::K.warehouse.name().to_string(),
        vec![Value::String(warehouse.id().to_string())],
    );
    // The page condition tests the stored text, and the card itself then confirms it. A card whose
    // data does not parse means a damaged database, which is an error, not «another warehouse».
    let mut out = Vec::new();
    for item in ctx.catalog_page(&filter)?.0 {
        if item.data_draft::<RetailStoreData>().strict()?.warehouse == Some(warehouse) {
            out.push(item);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_digit_fiscal_numbers() {
        assert!(digits("4000123456", 10));
        assert!(!digits("400012345", 10));
        assert!(!digits("40001234ab", 10));
    }
}
