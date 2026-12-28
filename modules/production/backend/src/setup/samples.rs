//! The module's sample documents for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`). The demo year of a trading company has no
//! production, so a small production month of December is built on top of it: a division, a
//! material, a product and every document type of the module. The module registers it with
//! `print::samples::register` ([`super::register`]); the server runs it inside a savepoint that it
//! rolls back.

use module_sdk_ledger::acc;
use std::collections::BTreeMap;

use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::core_catalogs::{
    DivisionData, DivisionKind, ItemData, ItemKind, Unit, WarehouseData, WarehouseKind,
};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{Division, Employee, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref, TypedRow};
use module_sdk_ledger::vat::VatRate;

use crate::documents;
use crate::documents::allocation_base_input::{
    AllocationBaseHeader, AllocationBaseRow, AllocationBaseTables, BasePurpose,
};
use crate::documents::aux_service_report::{
    AcceptorLine, AuxServiceHeader, AuxServiceTables, ConsumerAccount, ConsumerLine,
};
use crate::documents::defect_act::{DefectActHeader, DefectActTables, DefectKind, DefectSource};
use crate::documents::material_issue::{
    IssueAccount, MaterialIssueHeader, MaterialIssueLine, MaterialIssueTables,
};
use crate::documents::planned_cost_setting::{PlanRow, PlannedCostHeader, PlannedCostTables};
use crate::documents::prod_division_setup::DivisionSetupHeader;
use crate::documents::production_order::{OrderStatus, ProductionOrderHeader};
use crate::documents::production_output::{
    ProductLine, ProductionOutputHeader, ProductionOutputTables, WasteLine,
};
use crate::documents::wip_count::{Completion, WipCountHeader, WipCountTables, WipLine};
use crate::domain::calc::Capacity;
use crate::model::divisions::{CapacityMeasure, DirectBase, OutputKind, OverheadBase, WipMethod};

fn save(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    fill: impl FnOnce(&mut Document),
) -> Result<Id> {
    let mut doc = Document::new(ty, org, date);
    fill(&mut doc);
    let doc = ctx.recalc_document(doc)?;
    Ok(ctx.save_document(doc, true)?.id)
}

/// A quantity of a sample.
fn q(units: i64) -> Qty {
    Qty::from_int(units)
}

/// The data of an organization's sample division.
fn division_data(org: Id, kind: DivisionKind) -> Value {
    let f = DivisionData::F;
    let mut d = Row::new();
    d.write(f.org, Ref::new(org));
    d.write(f.kind, kind);
    Value::Object(d)
}

/// The data of a sample item: its kind, unit, the VAT rate and the stock account.
fn item_data(kind: ItemKind, unit: Id, stock_account: Option<Account>) -> Value {
    let f = ItemData::F;
    let mut d = Row::new();
    d.write(f.kind, kind);
    d.write(f.unit, Ref::<Unit>::new(unit));
    d.write(f.vat_rate, VatRate::Twenty);
    if let Some(a) = stock_account {
        d.write(f.stock_account, a);
    }
    Value::Object(d)
}

/// The cards that the samples share.
struct Samples {
    org: Id,
    year: i32,
    shop: Ref<Division>,
    boiler: Ref<Division>,
    raw: Ref<Warehouse>,
    flour: Ref<Item>,
    bread: Ref<Item>,
    steam: Ref<Item>,
    scrap: Ref<Item>,
    materials: Ref<ExpenseItem>,
    salary: Ref<ExpenseItem>,
}

impl Samples {
    /// Creates the cards, with the suffix «(зразок)».
    fn create_cards(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Samples> {
        let pcs = ctx.read().require_catalog_by_code(Unit::CODE, "pcs")?.id;
        let kg = ctx.read().require_catalog_by_code(Unit::CODE, "kg")?.id;
        let shop: Ref<Division> = Ref::new(
            ctx.create_catalog_item(
                Division::CODE,
                "",
                "Цех випічки (зразок)",
                division_data(org, DivisionKind::Main),
            )?
            .id,
        );
        let boiler: Ref<Division> = Ref::new(
            ctx.create_catalog_item(
                Division::CODE,
                "",
                "Котельня (зразок)",
                division_data(org, DivisionKind::Auxiliary),
            )?
            .id,
        );
        let mut wh = Row::new();
        wh.write(WarehouseData::F.kind, WarehouseKind::Wholesale);
        let raw: Ref<Warehouse> = Ref::new(
            ctx.create_catalog_item(
                Warehouse::CODE,
                "",
                "Комора цеху (зразок)",
                Value::Object(wh),
            )?
            .id,
        );
        let mut item = |name: &str, data: Value| -> Result<Ref<Item>> {
            Ok(Ref::new(
                ctx.create_catalog_item(Item::CODE, "", name, data)?.id,
            ))
        };
        let flour = item(
            "Борошно пшеничне (зразок)",
            item_data(ItemKind::Material, kg, None),
        )?;
        let bread = item(
            "Хліб житній (зразок)",
            item_data(ItemKind::Product, pcs, None),
        )?;
        let steam = item("Пара (зразок)", item_data(ItemKind::Service, pcs, None))?;
        let scrap = item(
            "Відходи тіста (зразок)",
            item_data(
                ItemKind::Material,
                kg,
                Some(module_sdk_ledger::acc::OTHER_MATERIALS.account()),
            ),
        )?;
        let read = ctx.read();
        let materials: Ref<ExpenseItem> = Ref::new(
            read.require_catalog_by_code(
                ExpenseItem::CODE,
                crate::model::articles::code::PRODUCTION_MATERIALS,
            )?
            .id,
        );
        let salary: Ref<ExpenseItem> = Ref::new(
            read.require_catalog_by_code(ExpenseItem::CODE, "salary")?
                .id,
        );
        Ok(Samples {
            org,
            year,
            shop,
            boiler,
            raw,
            flour,
            bread,
            steam,
            scrap,
            materials,
            salary,
        })
    }

    /// A day of December.
    fn day(&self, day: u32) -> Result<Date> {
        Date::from_ymd_opt(self.year, 12, day)
            .ok_or_else(|| Error::internal("некоректна дата зразка"))
    }

    /// The person named in a document: an employee record of the demo year who works on its date.
    /// Without such a record, none is set (the form prints blank lines).
    fn signer(&self, ctx: &mut WriteCtx<'_>, day: u32) -> Result<Option<Ref<Employee>>> {
        module_sdk_ledger::people::working_signer(&ctx.read(), &self.org, &[], self.day(day)?)
    }

    /// The opening stock of the flour: a document of the core, by its JSON.
    fn opening_stock(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        save(ctx, "opening_balance", self.org, self.day(1)?, |doc| {
            let opening = serde_json::json!([
                ["stock", [{"warehouse": self.raw, "item": self.flour, "qty": "500", "amount": "10000", "account": acc::RAW_MATERIALS.code()}]],
                ["accounts", [{"account": acc::SHARE_CAPITAL.code(), "cr": "10000"}]]
            ]);
            for t in opening.as_array().into_iter().flatten() {
                if let (Some(k), Some(rows)) = (t[0].as_str(), t[1].as_array()) {
                    doc.tables.insert(
                        k.to_string(),
                        rows.iter().filter_map(|r| r.as_object().cloned()).collect(),
                    );
                }
            }
        })
    }

    /// The rules of the main division.
    fn division_setup(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        save(
            ctx,
            documents::DIVISION_SETUP,
            self.org,
            self.day(1)?,
            |doc| {
                DivisionSetupHeader {
                    division: self.shop,
                    closing_level: 2,
                    warehouse: Some(self.raw),
                    wip_method: WipMethod::PlannedCost,
                    direct_base: DirectBase::DirectMaterials,
                    overhead_base: OverheadBase::DirectWages,
                    capacity_measure: CapacityMeasure::OutputQty,
                    normal_capacity: Some(Capacity::new(Exact::from(q(1000)))),
                    fixed_overhead_norm: None,
                    output_kind: OutputKind::Products,
                }
                .write(&mut doc.header);
            },
        )
    }

    /// The planned cost of the bread.
    fn planned_cost(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        save(
            ctx,
            documents::PLANNED_COST_SETTING,
            self.org,
            self.day(1)?,
            |doc| {
                PlannedCostHeader {
                    basis: Some("Калькуляція на грудень".into()),
                }
                .write(&mut doc.header);
                doc.set_table(
                    PlannedCostTables::F.rows,
                    &[
                        PlanRow {
                            product: self.bread,
                            expense_item: self.materials,
                            amount: Price::from_scaled(105_000),
                            unit_total: None,
                        },
                        PlanRow {
                            product: self.bread,
                            expense_item: self.salary,
                            amount: Price::from_scaled(42_500),
                            unit_total: None,
                        },
                    ],
                );
            },
        )
    }

    /// An order for the bread.
    fn order(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let due = self.day(20)?;
        save(
            ctx,
            documents::PRODUCTION_ORDER,
            self.org,
            self.day(1)?,
            |doc| {
                ProductionOrderHeader {
                    division: self.shop,
                    product: self.bread,
                    qty: q(1000),
                    due_date: Some(due),
                    bom: None,
                    status: OrderStatus::Open,
                    cost_object: None,
                }
                .write(&mut doc.header);
            },
        )
    }

    /// The flour issued to the shop.
    fn material_issue(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let signer = self.signer(ctx, 3)?;
        save(
            ctx,
            documents::MATERIAL_ISSUE,
            self.org,
            self.day(3)?,
            |doc| {
                MaterialIssueHeader {
                    warehouse: self.raw,
                    division: self.shop,
                    expense: CostAddress::new(
                        IssueAccount::Production.account(),
                        Default::default(),
                    ),
                    product: Some(self.bread),
                    output_qty: None,
                    order: None,
                    defect_act: None,
                    basis: None,
                    requested_by: signer,
                    approved_by: signer,
                    issued_by: signer,
                    received_by: signer,
                }
                .write(&mut doc.header);
                doc.set_table(
                    MaterialIssueTables::F.materials,
                    &[MaterialIssueLine {
                        item: self.flour,
                        requested_qty: None,
                        qty: q(300),
                        product: None,
                        expense_item: None,
                        above_norm_reason: None,
                        above_norm_note: None,
                        amount_estimate: None,
                    }],
                );
            },
        )
    }

    /// The bread received and the returned waste.
    fn output(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let signer = self.signer(ctx, 18)?;
        save(
            ctx,
            documents::PRODUCTION_OUTPUT,
            self.org,
            self.day(18)?,
            |doc| {
                ProductionOutputHeader {
                    division: self.shop,
                    warehouse: Some(self.raw),
                    shift: Some("1".into()),
                    master: signer,
                    storekeeper: signer,
                    inspector: signer,
                    order: None,
                    job_object: None,
                    basis: None,
                    backflush: false,
                    materials_warehouse: None,
                }
                .write(&mut doc.header);
                doc.set_table(
                    ProductionOutputTables::F.products,
                    &[ProductLine {
                        item: self.bread,
                        qty: q(550),
                        bom: None,
                        planned_price: None,
                        planned_amount: None,
                        by_product: false,
                        by_product_value: None,
                        main_product: None,
                    }],
                );
                doc.set_table(
                    ProductionOutputTables::F.waste,
                    &[WasteLine {
                        item: self.scrap,
                        qty: q(5),
                        price: Price::from_int(2),
                        product: None,
                        amount: None,
                    }],
                );
            },
        )
    }

    /// The steam of the auxiliary division and its consumers.
    fn aux_services(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let signer = self.signer(ctx, 31)?;
        // The consumers: the overhead of the shop (91 [division]) and the administration (92).
        let overhead = CostAddress::by_kind(
            ConsumerAccount::Overhead.account(),
            [(Division::CODE, self.shop.id())],
        )?;
        let admin = CostAddress::new(ConsumerAccount::Admin.account(), Default::default());
        save(
            ctx,
            documents::AUX_SERVICE_REPORT,
            self.org,
            self.day(31)?,
            |doc| {
                AuxServiceHeader {
                    aux_division: self.boiler,
                    service: self.steam,
                    handed_by: signer,
                }
                .write(&mut doc.header);
                let consumer = |expense: CostAddress, qty| ConsumerLine {
                    expense,
                    qty,
                    planned_amount: None,
                };
                if let Some(employee) = signer {
                    doc.set_table(
                        AuxServiceTables::F.accepted_by,
                        &[AcceptorLine { employee }],
                    );
                }
                doc.set_table(
                    AuxServiceTables::F.consumers,
                    &[
                        consumer(overhead.clone(), q(40)),
                        consumer(admin.clone(), q(10)),
                    ],
                );
            },
        )
    }

    /// The rejected bread.
    fn defect(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let signer = self.signer(ctx, 20)?;
        // The commissions: the employee records of the organization working on the date.
        let defect_commission = module_sdk_ledger::people::working_commission(
            &ctx.read(),
            &self.org,
            &[],
            None,
            self.day(20)?,
            3,
        )?;
        save(ctx, documents::DEFECT_ACT, self.org, self.day(20)?, |doc| {
            DefectActHeader {
                division: self.shop,
                product: self.bread,
                qty: q(4),
                defect_kind: DefectKind::Final,
                within_norm: true,
                source: DefectSource::Production,
                warehouse: None,
                reason: Some("Порушення режиму випікання".into()),
                customer_claim_number: None,
                customer_claim_date: None,
                conditional_supply: None,
                conditional_base: None,
                culpable_person: None,
                recovery_amount: None,
                supplier: None,
                claim_amount: None,
                shop_head: signer,
            }
            .write(&mut doc.header);
            doc.set_table(DefectActTables::F.commission, &defect_commission);
        })
    }

    /// The count of the work in progress.
    fn wip_count(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let (order_day, count_day) = (self.day(28)?, self.day(31)?);
        // The materially responsible person is an employee record of the demo year who works on the
        // date of the count; without such a record, none is set.
        let mvo: Option<Ref<Employee>> =
            module_sdk_ledger::people::working_mvo(&ctx.read(), &self.org, &[], count_day)?;
        let count_commission = module_sdk_ledger::people::working_commission(
            &ctx.read(),
            &self.org,
            &[],
            mvo,
            count_day,
            3,
        )?;
        save(ctx, documents::WIP_COUNT, self.org, count_day, |doc| {
            WipCountHeader {
                division: self.shop,
                responsible: mvo,
                order_number: Some("12".into()),
                order_date: Some(order_day),
                start_date: Some(count_day),
                end_date: Some(count_day),
                conditional_supply: None,
            }
            .write(&mut doc.header);
            doc.set_table(WipCountTables::F.commission, &count_commission);
            doc.set_table(
                WipCountTables::F.items,
                &[WipLine {
                    product: self.bread,
                    stage: Some("Вистоювання тіста".into()),
                    book_qty: None,
                    qty: q(40),
                    deviation: None,
                    difference_amount: None,
                    shortage_account: None,
                    conditional_base: None,
                    completion: Some(Completion::of_percent(Exact::from(q(60)))),
                    materials_amount: None,
                    planned_price: None,
                    amount: None,
                }],
            );
        })
    }

    /// The machine hours of the shop.
    fn allocation_base(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        save(
            ctx,
            documents::ALLOCATION_BASE_INPUT,
            self.org,
            self.day(31)?,
            |doc| {
                AllocationBaseHeader {
                    division: self.shop,
                    purpose: BasePurpose::Overhead,
                    unit: Some("машино-години".into()),
                }
                .write(&mut doc.header);
                doc.set_table(
                    AllocationBaseTables::F.rows,
                    &[AllocationBaseRow {
                        product: Some(self.bread),
                        value: q(120),
                    }],
                );
            },
        )
    }
}

/// Builds and posts one document of every type of the module for an organization in December of
/// `year`, and returns them by type. It creates the catalog items it needs with the suffix
/// «(зразок)».
pub fn build_samples(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    year: i32,
) -> Result<BTreeMap<&'static str, Id>> {
    let samples = Samples::create_cards(ctx, org, year)?;
    let division_setup = samples.division_setup(ctx)?;
    samples.opening_stock(ctx)?;
    Ok(BTreeMap::from([
        (documents::DIVISION_SETUP, division_setup),
        (documents::PLANNED_COST_SETTING, samples.planned_cost(ctx)?),
        (documents::PRODUCTION_ORDER, samples.order(ctx)?),
        (documents::MATERIAL_ISSUE, samples.material_issue(ctx)?),
        (documents::PRODUCTION_OUTPUT, samples.output(ctx)?),
        (documents::AUX_SERVICE_REPORT, samples.aux_services(ctx)?),
        (documents::DEFECT_ACT, samples.defect(ctx)?),
        (documents::WIP_COUNT, samples.wip_count(ctx)?),
        (
            documents::ALLOCATION_BASE_INPUT,
            samples.allocation_base(ctx)?,
        ),
    ]))
}
