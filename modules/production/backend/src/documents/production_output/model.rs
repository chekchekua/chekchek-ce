//! «Звіт виробництва» as structs: the header [`ProductionOutputHeader`], the rows of products,
//! services, materials written off by the norms and returnable waste, and the totals. The form
//! metadata is generated from them.

use module_sdk_ledger::analytics::object::AnalyticObject;
use module_sdk_ledger::kinds::{Division, Employee, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::links::Executes;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, Link, Ref};

use crate::documents::common::order_choices;
use crate::documents::production_order::ProductionOrder;
use crate::model::catalogs::prod_bom::{Bom, BomData};
use crate::model::fields;

module_sdk_ledger::document_kind!(
    /// «Звіт виробництва (випуск продукції)».
    pub ProductionOutput = "production.output"
);
module_sdk_ledger::typed_document!(
    ProductionOutput => header = ProductionOutputHeader, tables = ProductionOutputTables,
    totals = ProductionOutputTotals
);

/// The header of «Звіт виробництва».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ProductionOutputHeader {
    #[field(
        label = "Підрозділ-виробник",
        derived(crate::documents::derived::DIVISION, &["date", "order"]),
        meta = fields::division_choices
    )]
    pub division: Ref<Division>,
    #[field(
        label = "Склад продукції",
        hint = "Склад готової продукції або напівфабрикатів; обов'язковий для продукції й відходів"
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(label = "Зміна")]
    pub shift: Option<String>,
    /// The master who hands the products over and the storekeeper who accepts them: employee
    /// records working on the date of the report (Закон № 996-XIV ст. 9 ч. 2: the positions and
    /// names of the persons responsible for the operation).
    #[field(label = "Майстер (здав)", facet = "Керівництво", meta = module_sdk_ledger::people::signer)]
    pub master: Option<Ref<Employee>>,
    #[field(label = "Комірник (прийняв)", facet = "Керівництво", meta = module_sdk_ledger::people::signer)]
    pub storekeeper: Option<Ref<Employee>>,
    /// The inspector of the quality control who accepts the products: an employee record working on
    /// the report date.
    #[field(label = "Контролер ВТК", facet = "Керівництво", meta = module_sdk_ledger::people::signer)]
    pub inspector: Option<Ref<Employee>>,
    #[field(
        label = "Виробниче замовлення",
        facet = "Підстава",
        meta = |f| order_choices(f, ProductionOutputHeader::F.division)
    )]
    pub order: Option<Link<Executes, ProductionOrder>>,
    /// Whose work the document is: the materials written off by the norms go to this object on 23,
    /// and the rows of works take it (НП(С)БО 16 п. 11, 12).
    #[field(
        label = "Об'єкт витрат документа",
        hint = "Замовлення, договір чи проєкт, для якого працює документ: на нього спишуться матеріали за нормами, його отримають рядки «Роботи, послуги». Береться з виробничого замовлення. Собівартість продукції закриття рахує за видами продукції",
        facet = "Підстава",
        derived(crate::documents::derived::ORDER_OBJECT, &["date", "order"])
    )]
    pub job_object: Option<Ref<AnalyticObject>>,
    /// The document the operation is based on, printed in the form. The earlier releases printed the
    /// comment there.
    #[field(
        label = "Підстава",
        ctor = text,
        was_comment,
        hint = "Документ, за яким працювала зміна, наприклад: змінне завдання № 12. Друкується в звіті виробництва; коментар документа туди не потрапляє",
        facet = "Підстава"
    )]
    pub basis: Option<String>,
    #[field(
        label = "Списати матеріали за нормами в цьому документі",
        default_value(json!(false)),
        facet = "Облік"
    )]
    pub backflush: bool,
    #[field(
        label = "Склад матеріалів",
        facet = "Облік",
        derived(crate::documents::derived::MATERIALS_WAREHOUSE, &["division"])
    )]
    pub materials_warehouse: Option<Ref<Warehouse>>,
}

/// A row of «Продукція»: a product or semi-finished product received into stock, or a by-product.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ProductLine {
    #[field(label = "Продукт", meta = product_of_line)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(
        label = "Специфікація",
        choice(
            ChoiceParam::field(BomData::F.product.name(), Self::F.item)
                .message("специфікація «{value}» складена для іншого продукту")
        ),
        auto_fill
    )]
    pub bom: Option<Ref<Bom>>,
    #[field(
        label = "Облікова (планова) ціна",
        read_only,
        hint = "Планова собівартість одиниці на дату документа; 0 — планової немає, випуск оцінить закриття місяця"
    )]
    pub planned_price: Option<Price>,
    #[field(label = "Сума за плановою", read_only)]
    pub planned_amount: Option<Amount>,
    #[field(label = "Супутня продукція", default_value(json!(false)))]
    pub by_product: bool,
    #[field(
        label = "Оцінка супутньої продукції",
        hint = "Справедлива вартість або вартість можливого використання; зменшує собівартість основного продукту"
    )]
    pub by_product_value: Option<Amount>,
    #[field(
        label = "Основний продукт",
        hint = "Для супутньої продукції: собівартість якого продукту вона зменшує; порожньо — єдиний основний продукт документа"
    )]
    pub main_product: Option<Ref<Item>>,
}

/// The product of a row: a product or a semi; a by-product may also be a material or a
/// low-value item (НП(С)БО 16 п. 11).
fn product_of_line(f: FieldMeta) -> FieldMeta {
    let by = ProductLine::F.by_product;
    f.choice(fields::not_group_item())
        .choice(
            fields::kind_in(fields::PRODUCT_KINDS).when(Condition::field_in(by, &["false", ""])),
        )
        .choice(fields::kind_in(fields::BYPRODUCT_KINDS).when(Condition::field_in(by, &["true"])))
}

/// A row of «Роботи, послуги».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ServiceLine {
    #[field(label = "Послуга", meta = fields::service_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    /// Whose work is handed over: the closing writes off the costs of this object only (НП(С)БО 16
    /// п. 7, 11).
    #[field(
        label = "Об'єкт витрат",
        hint = "Договір, замовлення чи проєкт, роботу за яким здано: закриття місяця спише на собівартість лише його витрати. Потрібен, коли витрати послуги ведуть за кількома об'єктами; єдиний об'єкт програма підставляє сама",
        derived(crate::documents::derived::DELIVERED_OBJECT, &["item", "jobObject"])
    )]
    pub cost_object: Option<Ref<AnalyticObject>>,
}

/// A row of «Списано матеріалів за нормами» (the backflush).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BackflushLine {
    #[field(label = "Матеріал", meta = fields::material_choices)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(label = "Продукт", meta = fields::output_product_soft)]
    pub product: Option<Ref<Item>>,
    #[field(label = "Стаття калькуляції", meta = fields::article_choices)]
    pub expense_item: Option<Ref<ExpenseItem>>,
    #[field(
        label = "Сума",
        read_only,
        hint = "У проведеному документі — собівартість за проводками, у чернетці — орієнтовна"
    )]
    pub amount_estimate: Option<Amount>,
}

/// A row of «Зворотні відходи».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WasteLine {
    #[field(label = "Відходи", meta = fields::waste_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    /// The price of possible use, derived from the specification of the row's product
    /// (`documents::derived::WASTE_BY_SPEC`, НП(С)БО 16 п. 12) until the accountant changes it.
    #[field(
        label = "Ціна можливого використання",
        derived(crate::documents::derived::WASTE_BY_SPEC, &["item", "product"])
    )]
    pub price: Price,
    /// The product whose specification gives the waste: derived when exactly one main product
    /// of the document gives this item (`documents::derived::WASTE_BY_SPEC`).
    #[field(
        label = "Від продукту",
        meta = fields::stock_product_soft,
        derived(crate::documents::derived::WASTE_BY_SPEC, &["item"])
    )]
    pub product: Option<Ref<Item>>,
    #[field(label = "Сума", read_only)]
    pub amount: Option<Amount>,
}

/// The table parts of «Звіт виробництва».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ProductionOutputTables {
    #[table(label = "Продукція")]
    pub products: Vec<ProductLine>,
    #[table(label = "Роботи, послуги")]
    pub services: Vec<ServiceLine>,
    #[table(label = "Списано матеріалів за нормами")]
    pub materials: Vec<BackflushLine>,
    #[table(label = "Зворотні відходи")]
    pub waste: Vec<WasteLine>,
}

/// The totals: the planned value of the output (the sum of its lines).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ProductionOutputTotals {
    #[field(no_meta)]
    pub total: Option<Amount>,
}
