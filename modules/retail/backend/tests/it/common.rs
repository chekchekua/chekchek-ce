//! Shared by the tests of the module: the stand-ins for the inventory module, and a store with its
//! organization, cash desk and goods.

use mod_retail::RetailModule;
use module_sdk_ledger::Cap;
use module_sdk_ledger::ports::{
    IssuedTaxInvoice, IssuedTaxInvoices, LossBase, LossNorm, NaturalLossNorms,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{COSTING, CostingProvider, StockKey, StockMove, TRANSFER_TO};
use module_sdk_ledger::testing::{TestApp, TestAppBuilder};

pub use module_sdk_ledger::testing::amount as a;

/// The cost of a unit of any goods for [`UnitCosting`].
pub const UNIT_COST: i64 = 40;

/// The provider of the costing protocol the module requires.
struct NoCosting;

impl CostingProvider for NoCosting {
    fn preview_issues(
        &self,
        _: &dyn module_sdk_ledger::BoundedReads,
        _: &Id,
        _: Moment,
        lines: &[(StockKey, Qty)],
        _: Option<&module_sdk_ledger::typed::AnyDocRef>,
    ) -> Result<Vec<Amount>> {
        Ok(vec![Amount::ZERO; lines.len()])
    }
}

/// The calculator `inventory.costing` of the provider the module runs after: it values every
/// request at [`UNIT_COST`] for a unit.
struct UnitCosting;

impl Calculator for UnitCosting {
    fn code(&self) -> &str {
        COSTING
    }

    fn label(&self) -> Option<&str> {
        Some("Собівартість (тест)")
    }

    fn watches(&self) -> &[&str] {
        &["stock"]
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &["stock"],
            accounts: &["26", "28"],
            request_accounts: true,
            ..Writes::NOTHING
        }
    }

    fn values_costing_requests(&self) -> bool {
        true
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        for key in keys {
            let id = |i: usize| Id::parse(key.dim(i).expect("a key of the stock")).expect("an id");
            let (warehouse, item) = (id(0), id(1));
            let requests = tx.read().costing_requests(
                org,
                Some(&module_sdk_ledger::document::Loc::one(warehouse)),
                Some(module_sdk_ledger::typed::AnyItemRef(item)),
                Some(MomentBound::Before(from)),
            )?;
            for stored in requests {
                value(tx, &stored.recorder(), &stored.request, warehouse)?;
            }
        }
        Ok(())
    }
}

/// The issue and the entry of one request at [`UNIT_COST`].
fn value(
    tx: &mut DerivedTx<'_, '_>,
    recorder: &Recorder,
    request: &CostingRequest,
    warehouse: Id,
) -> Result<()> {
    tx.delete_movements(&recorder.id(), Some(request.line_no))?;
    tx.delete_gl_entries(&recorder.id(), Some(request.line_no))?;

    let cost = Price::from_int(UNIT_COST) * request.qty;
    let mut set = MovementSet::new();
    let mut entry = GlEntry::new(&request.dr_account, &request.cr_account, cost)
        .dr_resolved_of(request)
        .cr_subs([request.item.to_string(), warehouse.to_string()])
        .cr_qty(request.qty)
        .content(request.content.clone())
        .line(request.line_no);
    // A transfer between warehouses puts the goods to the other one at the same cost.
    let to = request
        .attrs
        .as_ref()
        .and_then(|attrs| attrs.get(TRANSFER_TO))
        .and_then(Value::as_str)
        .filter(|_| request.dr_account.starts_with("281"));
    if let Some(to) = to {
        entry = entry
            .dr_subs([request.item.to_string(), to.to_string()])
            .dr_qty(request.qty);
        set.movement(
            StockMove::receipt(Id::parse(to).expect("a warehouse"), request.item)
                .qty(request.qty)
                .amount(cost)
                .movement()
                .line(request.line_no),
        );
    }
    set.entry(entry);
    set.movement(
        StockMove::issue(warehouse, request.item)
            .qty(request.qty)
            .amount(cost)
            .movement()
            .line(request.line_no),
    );
    tx.write_movements(recorder, set)
}

/// A provider of the natural loss norms, which the module requires (the tests apply none).
struct NoNorms;

impl NaturalLossNorms for NoNorms {
    fn load(&self, _: &dyn module_sdk_ledger::posting::PostingReads, id: &Id) -> Result<LossNorm> {
        Err(Error::business(format!("норми {id} немає")))
    }

    fn in_effect(
        &self,
        _: &dyn module_sdk_ledger::posting::BoundedReads,
        _: Date,
        _: LossBase,
        _: Option<Id>,
    ) -> Result<Vec<LossNorm>> {
        Ok(Vec::new())
    }

    fn regrading_group(
        &self,
        _: &dyn module_sdk_ledger::posting::BoundedReads,
        _: &Id,
    ) -> Result<Option<String>> {
        Ok(None)
    }
}

/// A stand-in for the norms catalog (with the capability the write-off fields name).
struct NormsCatalog;

impl CatalogType for NormsCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        CatalogTypeMeta::new("test_loss_norm", "Норма", "Норми").capability(Cap::NaturalLossNorms)
    }
}

/// The check of one value for a test predicate that selects nothing.
fn holds_none(
    _: &dyn module_sdk_ledger::InteractiveReads,
    _q: &module_sdk_ledger::ChoiceHolds<'_>,
) -> module_sdk_ledger::Result<bool> {
    Ok(false)
}

fn no_norms(
    _: &ReadCtx<'_>,
    _: &Id,
    _: &Value,
    _: Option<Date>,
) -> Result<std::collections::HashSet<Id>> {
    Ok(Default::default())
}

/// The term of an adjustment to a tax invoice, which the VAT module knows: 1095 days (ПКУ п. 192.1).
struct AdjustmentTerm;

impl IssuedTaxInvoices for AdjustmentTerm {
    fn tax_invoices(
        &self,
        _: &dyn PostingReads,
        _: &Id,
        _: Date,
        _: Date,
    ) -> Result<Vec<IssuedTaxInvoice>> {
        Ok(Vec::new())
    }

    fn adjustment_last_day(
        &self,
        _: &dyn module_sdk_ledger::posting::BoundedReads,
        invoice_date: Date,
    ) -> Result<Date> {
        Ok(invoice_date + chrono::Days::new(1095))
    }
}

/// Stand-ins for the inventory module (they come before the retail module): the costing protocol
/// and its calculator, the natural loss norms with their catalog and predicate.
pub fn inventory_stand_ins(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn CostingProvider>(NoCosting);
    m.calculator(UnitCosting);
    m.contribute::<dyn NaturalLossNorms>(NoNorms);
    m.catalog(NormsCatalog);
    m.contribute::<module_sdk_ledger::app::ChoicePredicates>(ChoicePredicate {
        code: module_sdk_ledger::ports::natural_loss::LOSS_NORM_OF_ITEM,
        target: "test_loss_norm",
        label: "Норма для групи товару",
        eval: no_norms,
        holds: holds_none,
    });
}

fn builder() -> TestAppBuilder {
    TestApp::builder()
        .configure(|m| {
            inventory_stand_ins(m);
            m.contribute::<dyn IssuedTaxInvoices>(AdjustmentTerm);
        })
        .module(RetailModule)
        .today(module_sdk_ledger::testing::date("2026-12-01"))
}

/// A register movement as the tests compare it: the register, the sign, the item, the amounts by
/// the names asked for.
pub type Moved = (String, i8, Option<Id>, Vec<Amount>);

/// An organization with one store at sale prices and two kinds of goods.
pub struct Shop {
    pub t: TestApp,
    pub org: Id,
    pub warehouse: Id,
    pub store: Id,
    pub kettle: Id,
    pub cup: Id,
}

/// The store of a VAT payer, the goods at sale prices by item.
pub fn shop() -> Shop {
    shop_of(json!({}), true)
}

/// The store of an organization that does not pay VAT.
pub fn shop_without_vat() -> Shop {
    shop_of(json!({}), false)
}

/// The store that keeps its goods at cost.
pub fn shop_at_cost() -> Shop {
    shop_of(json!({"priceAccounting": "COST"}), true)
}

fn shop_of(card: Value, vat_payer: bool) -> Shop {
    let mut t = builder().build();
    let org = if vat_payer {
        t.org("ТОВ «Магазин»")
    } else {
        t.catalog(
            "organization",
            "ТОВ «Магазин»",
            json!({"kind": "LEGAL", "edrpou": "43997005", "vatPayer": false,
                   "taxSystem": "GENERAL"}),
        )
    };
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    let desk = t.cash_desk(org, "Каса магазину", "UAH");
    let warehouse = t.retail_warehouse("Склад магазину");
    let mut data = json!({"org": org, "warehouse": warehouse, "cashDesk": desk});
    for (k, v) in card.as_object().expect("the fields of a card") {
        data[k] = v.clone();
    }
    let store = t.catalog("retail.store", "Магазин №1", data);
    let kettle = t.goods("Чайник");
    let cup = t.goods("Чашка");
    Shop {
        t,
        org,
        warehouse,
        store,
        kettle,
        cup,
    }
}

impl Shop {
    /// Goods of the store on 31.10.2026: `(item, qty, sale price, cost of all)`.
    #[track_caller]
    pub fn open(&mut self, goods: &[(Id, i64, &str, &str)]) -> Id {
        let rows: Vec<Value> = goods
            .iter()
            .map(|(item, qty, price, cost)| {
                json!({"item": item, "qty": qty, "price": price, "cost": cost})
            })
            .collect();
        self.post(
            "retail.opening",
            "2026-10-31",
            json!({}),
            json!({"goods": rows}),
        )
    }

    /// A Z-report of the store: the payments in the header, the rows in the tables.
    #[track_caller]
    pub fn z(&mut self, date: &str, number: &str, payments: Value, tables: Value) -> Id {
        let mut header = json!({"prroFiscalNumber": "4000123456", "zFiscalNumber": number});
        for (k, v) in payments.as_object().expect("the payments") {
            header[k] = v.clone();
        }
        self.post("retail.sales_report", date, header, tables)
    }

    /// Posts a document of the store.
    #[track_caller]
    pub fn post(&mut self, kind: &str, date: &str, header: Value, tables: Value) -> Id {
        let mut full = json!({"store": self.store});
        for (k, v) in header.as_object().expect("the header") {
            full[k] = v.clone();
        }
        self.t.post_doc(kind, self.org, date, full, tables)
    }

    /// The entries of a document: `(debit, credit, amount)`.
    pub fn entries(&self, doc: Id) -> Vec<(String, String, Amount)> {
        self.t.entry_triples(doc)
    }

    /// The movements of a document on `register` with the resources `resources`.
    pub fn moved(&self, doc: Id, register: &str, resources: &[&str]) -> Vec<Moved> {
        self.t
            .read(|ctx| ctx.recorder_movements(&doc))
            .into_iter()
            .filter(|m| m.register == register)
            .map(|m| {
                let amounts = resources
                    .iter()
                    .map(|r| m.row.amount(r).expect("a resource of the register"))
                    .collect();
                (
                    m.register.clone(),
                    m.sign,
                    m.row.dim_id("item").ok().flatten(),
                    amounts,
                )
            })
            .collect()
    }
}

/// The expected entries of a document.
pub fn book(rows: &[(&str, &str, &str)]) -> Vec<(String, String, Amount)> {
    rows.iter()
        .map(|(dr, cr, amount)| (dr.to_string(), cr.to_string(), a(amount)))
        .collect()
}
