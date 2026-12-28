//! Shared by the tests of the module: the stand-in for the costing of the inventory module, and an
//! organization with a workshop, its warehouses, materials and products.

use mod_production::ProductionModule;
use module_sdk_ledger::ResValue;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::seeding::ensure_catalog_item;
use module_sdk_ledger::stock::{COSTING, CostingProvider, StockKey, StockMove};
use module_sdk_ledger::testing::TestApp;

pub use module_sdk_ledger::testing::amount as a;

/// The cost of a unit of any item for [`UnitCosting`].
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

/// The calculator `inventory.costing` of the provider: it values every request at [`UNIT_COST`] for
/// a unit.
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

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &["accounting_policy"],
            cards: &[],
            posted_cards: &[],
            tables: &[],
            document_tables: &[],
        }
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &["stock"],
            accounts: &["20", "26"],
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
    set.entry(
        GlEntry::new(&request.dr_account, &request.cr_account, cost)
            .dr_resolved_of(request)
            .cr_subs([request.item.to_string(), warehouse.to_string()])
            .cr_qty(request.qty)
            .content(request.content.clone())
            .line(request.line_no),
    );
    set.movement(
        StockMove::issue(warehouse, request.item)
            .qty(request.qty)
            .amount(cost)
            .movement()
            .line(request.line_no),
    );
    tx.write_movements(recorder, set)
}

/// The stand-in for the inventory module: the costing and the article of the direct materials.
pub fn costing_stand_in(m: &mut ModuleBuilder<'_>) {
    m.predefined("expense_item", ["production_materials"]);
    m.seed(Seed::run("test.expense_items", |ctx| {
        ensure_catalog_item(
            ctx,
            "expense_item",
            "production_materials",
            "Матеріали на виробництво",
            json!({"account": "23", "kind": "DIRECT", "costElement": "801"}),
        )
        .map(|_| ())
    }));
    m.contribute::<dyn CostingProvider>(NoCosting);
    m.calculator(UnitCosting);
}

/// An organization with one workshop and its warehouses.
pub struct Plant {
    pub t: TestApp,
    pub org: Id,
    pub shop: Id,
    pub raw: Id,
    pub finished: Id,
    pub flour: Id,
    pub bread: Id,
    pub loaf: Id,
}

pub fn plant() -> Plant {
    let mut t = TestApp::builder()
        .configure(costing_stand_in)
        .module(ProductionModule)
        .today(module_sdk_ledger::testing::date("2026-12-01"))
        .build();
    let org = t.catalog(
        "organization",
        "ТОВ «Пекарня»",
        json!({"kind": "LEGAL", "edrpou": "43997005", "vatPayer": false, "taxSystem": "GENERAL",
               "hasProduction": true}),
    );
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    let shop = t.catalog("division", "Цех 1", json!({"org": org, "kind": "MAIN"}));
    let raw = t.warehouse("Склад сировини");
    let finished = t.warehouse("Склад готової продукції");
    let (kg, piece) = (t.unit("kg"), t.unit("pcs"));
    let mut item = |name: &str, kind: &str, unit: Id| {
        t.catalog("item", name, json!({"kind": kind, "unit": unit}))
    };
    let flour = item("Борошно", "MATERIAL", kg);
    let bread = item("Хліб", "PRODUCT", piece);
    let loaf = item("Батон", "PRODUCT", piece);
    Plant {
        t,
        org,
        shop,
        raw,
        finished,
        flour,
        bread,
        loaf,
    }
}

impl Plant {
    /// The article of costs with the predefined code.
    pub fn article(&self, code: &str) -> Id {
        self.t.by_code("expense_item", code)
    }

    /// Posts a document of the organization.
    #[track_caller]
    pub fn post(&mut self, kind: &str, date: &str, header: Value, tables: Value) -> Id {
        self.t.post_doc(kind, self.org, date, header, tables)
    }

    /// The settings of the workshop from the start of the year.
    #[track_caller]
    pub fn set_up(&mut self, settings: Value) {
        let mut header = json!({"division": self.shop, "closingLevel": 1});
        for (k, v) in settings.as_object().expect("the settings") {
            header[k] = v.clone();
        }
        self.post("production.division_setup", "2026-01-01", header, json!({}));
    }

    /// The planned cost of a unit of `product`: `(article, amount)`.
    #[track_caller]
    pub fn plan(&mut self, product: Id, amounts: &[(&str, &str)]) {
        let rows: Vec<Value> = amounts
            .iter()
            .map(|(code, amount)| {
                json!({"product": product, "expenseItem": self.article(code), "amount": amount})
            })
            .collect();
        self.post(
            "production.planned_cost_setting",
            "2026-11-01",
            json!({}),
            json!({"rows": rows}),
        );
    }

    /// Costs of the workshop in November from a supplier: `(account, article, product, amount)`.
    #[track_caller]
    pub fn spend(&mut self, costs: &[(&str, &str, Option<Id>, &str)]) {
        let shop = self.shop;
        let rows: Vec<Value> = costs
            .iter()
            .map(|(account, article, product, amount)| {
                json!({"dr": account, "drSub1": self.article(article), "drSub2": shop,
                       "drSub3": product, "cr": "631", "amount": amount})
            })
            .collect();
        let mut doc = self.t.doc_json(
            "manual_operation",
            self.org,
            "2026-11-10",
            json!({}),
            json!({"entries": rows}),
        );
        doc["comment"] = json!("Витрати цеху");
        self.t.save_doc(doc, true);
    }

    /// An output of the workshop on 20.11.2026: `(product, qty)`.
    #[track_caller]
    pub fn release(&mut self, products: &[(Id, i64)]) -> Id {
        let rows: Vec<Value> = products
            .iter()
            .map(|(item, qty)| json!({"item": item, "qty": qty}))
            .collect();
        let header = json!({"division": self.shop, "warehouse": self.finished});
        self.post(
            "production.output",
            "2026-11-20",
            header,
            json!({"products": rows}),
        )
    }

    /// The entries of a document: `(debit, credit, amount)`.
    pub fn entries(&self, doc: Id) -> Vec<(String, String, Amount)> {
        self.t.entry_triples(doc)
    }

    /// The outcome of a closing step for November, not written.
    #[track_caller]
    pub fn close(&mut self, step: &str) -> StepOutcome {
        let org = self.org;
        self.t.write(|ctx| {
            let step = ctx
                .app()
                .closing_steps()
                .iter()
                .find(|s| s.code() == step)
                .cloned()
                .expect("a step of the module");
            module_sdk_ledger::testing::run_closing_step(
                ctx,
                step.as_ref(),
                &org,
                "2026-11".parse().unwrap(),
            )
        })
    }
}

/// The expected entries, in the order of [`booked`].
pub fn book(rows: &[(&str, &str, &str)]) -> Vec<(String, String, Amount)> {
    let mut book: Vec<(String, String, Amount)> = rows
        .iter()
        .map(|(dr, cr, amount)| (dr.to_string(), cr.to_string(), a(amount)))
        .collect();
    book.sort();
    book
}

/// The entries of a step sorted: the step goes by the ids of the articles and products, which are
/// new in every run.
pub fn booked(outcome: &StepOutcome) -> Vec<(String, String, Amount)> {
    let mut entries: Vec<(String, String, Amount)> = outcome
        .movements
        .gl
        .iter()
        .map(|e| (e.dr.to_string(), e.cr.to_string(), e.amount))
        .collect();
    entries.sort();
    entries
}

/// The codes of the diagnostics of a step.
pub fn diagnostics(outcome: &StepOutcome) -> Vec<String> {
    outcome
        .diagnostics
        .iter()
        .map(|d| d.code().to_string())
        .collect()
}

/// The sums of the resource `resource` in the movements of `register`, sorted.
pub fn moved(outcome: &StepOutcome, register: &str, resource: &str) -> Vec<Amount> {
    let mut amounts: Vec<Amount> = outcome
        .movements
        .regs
        .iter()
        .filter(|m| m.register == register)
        .map(|m| {
            m.values
                .iter()
                .find_map(|(name, value)| match value {
                    ResValue::Amount(amount) if name == resource => Some(*amount),
                    _ => None,
                })
                .unwrap_or(Amount::ZERO)
        })
        .collect();
    amounts.sort();
    amounts
}
