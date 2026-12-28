//! «Встановлення планової собівартості» (`production.planned_cost_setting`): the planned
//! (normative) cost of one unit of products, semi-finished products and services by cost articles,
//! valid from the document date. Posting writes the periodic register `production.planned_cost`; a
//! later setting of an item replaces its whole calculation (НП(С)БО 9 п. 21: the normative cost is
//! corrected to the actual production cost; МР 2 п. 2.20).

pub mod from_bom;

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TableId,
    TypedRow,
};

use super::common::{check_product, path, row_msg};
use crate::model::SECTION;
use crate::model::fields;
use crate::model::plan::{Plan, PlanLine, unit_cost_of};
use crate::registers::PLANNED_COST;

module_sdk_ledger::document_kind!(
    /// «Встановлення планової собівартості».
    pub PlannedCostSetting = "production.planned_cost_setting"
);
module_sdk_ledger::typed_document!(
    PlannedCostSetting => header = PlannedCostHeader, tables = PlannedCostTables,
    totals = PlannedCostTotals
);

/// Code of the document type.
pub const PLANNED_COST_SETTING: &str = PlannedCostSetting::CODE;

/// The header of «Встановлення планової собівартості».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PlannedCostHeader {
    #[field(label = "Підстава (наказ, калькуляція)", ctor = text)]
    pub basis: Option<String>,
}

/// A row of «Калькуляція»: the planned amount of an article per one unit of a product.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PlanRow {
    #[field(label = "Продукт", meta = fields::output_product)]
    pub product: Ref<Item>,
    #[field(
        label = "Стаття калькуляції",
        meta = fields::article_choices
    )]
    pub expense_item: Ref<ExpenseItem>,
    #[field(label = "Сума на одиницю")]
    pub amount: Price,
    /// The planned cost of a unit of the product: the sum of its articles, the same in each of its
    /// rows.
    #[field(
        label = "Разом на одиницю",
        read_only,
        hint = "Планова собівартість одиниці продукту — сума всіх його статей у цій калькуляції"
    )]
    pub unit_total: Option<Price>,
}

/// The table parts of «Встановлення планової собівартості».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct PlannedCostTables {
    #[table(label = "Калькуляція")]
    pub rows: Vec<PlanRow>,
}

/// The parameters of «Заповнити за специфікацією» (`production.plannedCost.fill`): the product or,
/// if empty, every product of the calculation.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PlannedFillParams {
    #[field(
        label = "Продукт",
        meta = fields::output_product,
        hint = "Порожнє — усі продукти калькуляції"
    )]
    pub item: Option<Ref<Item>>,
}

/// The totals: the number of items in the calculation.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct PlannedCostTotals {
    #[field(no_meta)]
    pub items: Option<i64>,
}

pub(crate) const ROWS: TableId<PlanRow, PlannedCostTables> = PlannedCostTables::F.rows;

/// «Встановлення планової собівартості».
pub struct PlannedCostSettingType;

impl DocumentType for PlannedCostSettingType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            PLANNED_COST_SETTING,
            "Встановлення планової собівартості",
            "Встановлення планової собівартості",
        )
        .total_of_kind(("items", "Позицій"), FieldKind::Int)
        .number_prefix("ВПС-")
        // The proposal by the specification is a command of the form.
        .command(
            DocumentCommand::new(crate::usecases::PLANNED_FILL, "Заповнити за специфікацією")
                .hint("Статті специфікації продукту («Матеріали», напівфабрикати) = норма / кількість, на яку задано норми, × собівартість матеріалу на дату документа; рядки інших статей лишаються")
                .params(PlannedFillParams::field_metas()),
        )
        .header_of::<PlannedCostHeader>()
        .tables_of::<PlannedCostTables>()
    }

    fn fill(&self, _r: &dyn module_sdk_ledger::InteractiveReads, doc: &mut Document) -> Result<()> {
        let mut articles: BTreeMap<Ref<Item>, Vec<Price>> = BTreeMap::new();
        for row in doc.table_draft(ROWS).strict()? {
            if let Some(product) = row.product {
                articles.entry(product).or_default().extend(row.amount);
            }
        }
        for row in doc.rows_mut(ROWS.name()) {
            let r = PlanRow::F;
            let total = row.read(r.product)?.and_then(|p| articles.get(&p));
            match total {
                Some(amounts) => row.write(r.unit_total, unit_cost_of(amounts.iter().copied())),
                None => {
                    row.shift_remove(r.unit_total.name());
                }
            }
        }
        PlannedCostTotals {
            items: Some(module_sdk_ledger::kernel::count::len_i64(articles.len())),
        }
        .write(&mut doc.totals);
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut by_item: BTreeMap<Ref<Item>, Vec<PlanLine>> = BTreeMap::new();
        let mut order: Vec<Ref<Item>> = Vec::new();
        for row in doc.table(ROWS)? {
            if !by_item.contains_key(&row.product) {
                order.push(row.product);
            }
            by_item.entry(row.product).or_default().push(PlanLine {
                article: row.expense_item,
                amount: row.amount,
            });
        }
        let mut set = MovementSet::new();
        for item in order {
            set.info(InfoWrite {
                register: PLANNED_COST.into(),
                org: Some(doc.org),
                period: doc.date,
                dims: vec![item.to_string()],
                // saturate: an item without lines has none
                value: Plan::to_value(by_item.get(&item).map_or(&[], Vec::as_slice))?,
            });
        }
        Ok(set)
    }
}

/// The invariants of «Встановлення планової собівартості»
/// (`module_sdk_ledger::typed::DocInvariants`): production products, expense articles, one row per
/// product and article, a planned cost of a product not below zero (a deducted article, such as
/// return waste or a by-product, is negative) and one posted setting of a product per date.
impl DocInvariants for PlannedCostSetting {
    type Reading = DocDraft<PlannedCostSetting>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let rows = &doc.tables.rows;
        if rows.is_empty() {
            errors.push(FieldError::new(
                ROWS.name(),
                "Додайте статті планової калькуляції",
            ));
        }
        let mut seen = BTreeSet::new();
        for (i, row) in rows.iter().enumerate() {
            check_row(ctx, i, row, errors)?;
            if let (Some(product), Some(article)) = (row.product, row.expense_item)
                && !seen.insert((product, article))
            {
                errors.push(row_error(
                    i,
                    PlanRow::F.expense_item.name(),
                    "стаття для цього продукту вже є — об'єднайте рядки",
                ));
            }
        }
        check_totals(rows, errors);
        check_one_setting(ctx, doc, errors)
    }
}

/// An error of a field of a plan row, with the row named in the message.
fn row_error(row: usize, field: &str, message: &str) -> FieldError {
    FieldError::new(
        path(ROWS.name(), row, field),
        row_msg(ROWS.label(), row, message),
    )
}

/// The product and the expense article of a row.
fn check_row(
    ctx: &dyn PostingReads,
    i: usize,
    row: &<PlanRow as FieldSet>::Draft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    check_product(
        ctx,
        &path(ROWS.name(), i, PlanRow::F.product.name()),
        Some((ROWS.label(), i)),
        row.product,
        fields::OUTPUT_KINDS,
        errors,
    )?;
    if let Some(article) = row.expense_item
        && let Some(card) = ctx.catalog_item_opt(&article.id())?
        && (card.catalog_type != ExpenseItem::CODE || card.is_group)
    {
        errors.push(row_error(
            i,
            PlanRow::F.expense_item.name(),
            &format!("«{}» — не стаття витрат, оберіть статтю", card.name),
        ));
    }
    Ok(())
}

/// The planned cost of a product is not below zero. An article that is deducted (the return waste,
/// a by-product) is negative by its nature: the product as a whole is not.
fn check_totals(rows: &[<PlanRow as FieldSet>::Draft], errors: &mut Vec<FieldError>) {
    struct Total {
        first_row: usize,
        sum: Exact,
    }
    let mut totals: BTreeMap<Ref<Item>, Total> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(product) = row.product else {
            continue;
        };
        let total = totals.entry(product).or_insert(Total {
            first_row: i,
            sum: Exact::ZERO,
        });
        if let Some(amount) = row.amount {
            total.sum += Exact::from(amount);
        }
    }
    for total in totals.values() {
        if total.sum.decimal().is_sign_negative() && !total.sum.decimal().is_zero() {
            errors.push(row_error(
                total.first_row,
                PlanRow::F.amount.name(),
                "планова собівартість продукту від'ємна: статті, що вираховуються (зворотні відходи, супутня продукція), більші за витрати",
            ));
        }
    }
}

/// One posted setting per product and date: a second one would silently replace the first.
fn check_one_setting(
    ctx: &dyn PostingReads,
    draft: &DocDraft<PlannedCostSetting>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let doc = &draft.doc;
    let mut products: BTreeSet<Ref<Item>> = draft
        .tables
        .rows
        .iter()
        .filter_map(|row| row.product)
        .collect();
    let posted_on_date = DocFilter {
        org: Some(doc.org),
        from: Some(doc.date),
        to: Some(doc.date),
        status: Some(DocStatus::Posted),
        limit: None,
        ..Default::default()
    };
    for other in ctx.find::<PlannedCostSetting>(&posted_on_date)? {
        if other.doc.id == doc.id || other.doc.deletion_mark {
            continue;
        }
        for row in &other.tables.rows {
            if products.remove(&row.product) {
                errors.push(FieldError::new(
                    "date",
                    format!(
                        "На {} планову собівартість «{}» уже встановлено документом {}. Змініть той документ або оберіть іншу дату",
                        module_sdk_ledger::kernel::format_date_ua(doc.date),
                        ctx.repr(&row.product.to_string())?,
                        other.doc.number
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// Registers the document type with its invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(PlannedCostSettingType)
        .place(SECTION, 70)
        .typed::<PlannedCostSetting>()
        .invariants();
}
