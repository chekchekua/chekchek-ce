//! «Специфікація (норми витрат)» `production.bom`: materials and returnable waste per `qtyBase`
//! units of a product, semi-finished product or service. It is used to fill requisitions and the
//! output backflush, to propose the planned materials cost, and in the report «Витрати матеріалів
//! проти норм».
//!
//! Rules: one default specification per product and date; no duplicate materials; a material is
//! never the product itself, either directly or through a chain of semi-finished products (checked
//! by a depth-first search over the default specifications).

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind, Unit};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    CardDraft, CatalogFields, CatalogInvariants, DocFields, FieldSet, Kind, Ref, TypedRow,
};

use crate::model::fields;

module_sdk_ledger::catalog_kind!(
    /// «Специфікація (норми витрат)».
    pub Bom = "production.bom"
);
module_sdk_ledger::typed_catalog!(Bom => BomData);

/// Code of the catalog.
pub const BOM: &str = Bom::CODE;

/// The table «Матеріали» of a specification (an array in `data`).
pub const MATERIALS: &str = "materials";
const MATERIALS_LABEL: &str = "Матеріали";
/// The table «Зворотні відходи» of a specification.
pub const WASTE: &str = "waste";
const WASTE_LABEL: &str = "Зворотні відходи";

/// The card of a specification (`prod_bom.data`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct BomData {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(key,
        label = "Продукт",
        summary,
        hint = "Готова продукція, напівфабрикат або послуга",
        meta = product_choices
    )]
    pub product: Ref<Item>,
    #[field(
        label = "На кількість продукту",
        default_value(json!("1")),
        hint = "Норми таблиці «Матеріали» задано на цю кількість продукту"
    )]
    pub qty_base: Qty,
    #[field(label = "Підрозділ", meta = fields::division_choices)]
    pub division: Option<Ref<Division>>,
    #[field(label = "Діє з")]
    pub valid_from: Option<NaiveDate>,
    #[field(
        label = "Основна специфікація",
        default_value(json!(true)),
        hint = "Її беруть для заповнення вимог і випуску; на дату — лише одна основна специфікація продукту"
    )]
    pub is_default: bool,
    #[field(label = "Коментар", ctor = text)]
    pub comment: Option<String>,
}

/// The product of a specification: a product, a semi or a service (the text of `validate`).
fn product_choices(f: FieldMeta) -> FieldMeta {
    f.choice(fields::not_group_item()).choice(
        ChoiceParam::values(
            module_sdk_ledger::core_catalogs::ItemData::F.kind.name(),
            &fields::OUTPUT_KINDS.iter().map(|k| k.code()).collect::<Vec<_>>(),
        )
        .message(
            "«{value}» — не продукція: специфікацію складають для готової продукції, напівфабрикату або послуги (вид номенклатури)",
        ),
    )
}

/// A row of «Матеріали»: the norm of a material per `qtyBase` units of the product.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BomMaterialRow {
    #[field(label = "Матеріал", meta = material_choices)]
    pub item: Ref<Item>,
    #[field(label = "Норма")]
    pub qty: Qty,
    /// Shown beside the norm; the card of the material keeps it.
    #[field(label = "Од. вим.", read_only, computed, hint = UNIT_HINT, fill_from(Self::F.item, ItemData::F.unit))]
    pub unit: Option<Ref<Unit>>,
    #[field(
        label = "Стаття калькуляції",
        hint = "Порожньо — «Матеріали, передані у виробництво», для напівфабрикатів — «Напівфабрикати власного виробництва»",
        meta = fields::article_choices
    )]
    pub expense_item: Option<Ref<ExpenseItem>>,
}

const UNIT_HINT: &str = "Одиниця виміру з картки номенклатури: у ній задають норму";

/// Puts the unit of measure of the item's card into the rows of a table of the specification.
fn fill_units(ctx: &dyn PostingReads, item: &mut CatalogItem, table: &str) -> Result<()> {
    let r = BomMaterialRow::F;
    let rows = item.data.get_mut(table).and_then(Value::as_array_mut);
    for row in rows.into_iter().flatten().filter_map(Value::as_object_mut) {
        let card = match row.read(r.item) {
            Ok(Some(material)) => ctx.catalog_item_opt(&material.id())?,
            _ => None,
        };
        let unit = match card {
            Some(card) => card.data.read(ItemData::F.unit)?,
            None => None,
        };
        row.write_opt(r.unit, unit);
    }
    Ok(())
}

/// A material of a specification: not a group, not a service.
fn material_choices(f: FieldMeta) -> FieldMeta {
    f.choice(fields::not_group_item()).choice(fields::kind_not(
        ItemKind::Service,
        "«{value}» — послуга, її не відпускають зі складу",
    ))
}

/// A row of «Зворотні відходи»: the returnable waste per `qtyBase` units of the product at the
/// price of its possible use.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BomWasteRow {
    #[field(label = "Відходи", meta = fields::waste_item_soft)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    /// Shown beside the quantity; the card of the waste keeps it.
    #[field(label = "Од. вим.", read_only, computed, hint = UNIT_HINT, fill_from(Self::F.item, ItemData::F.unit))]
    pub unit: Option<Ref<Unit>>,
    #[field(label = "Ціна можливого використання")]
    pub price: Price,
}

/// A specification row of a material.
#[derive(Debug, Clone, PartialEq)]
pub struct BomMaterial {
    pub item: Ref<Item>,
    pub qty: Qty,
    pub expense_item: Option<Ref<ExpenseItem>>,
}

/// A returnable waste row of a specification.
#[derive(Debug, Clone, PartialEq)]
pub struct BomWaste {
    pub item: Ref<Item>,
    pub qty: Qty,
    pub price: Price,
}

/// A specification read from the catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub id: Id,
    pub name: String,
    pub product: Ref<Item>,
    pub qty_base: Qty,
    pub division: Option<Ref<Division>>,
    pub valid_from: Option<Date>,
    pub is_default: bool,
    pub materials: Vec<BomMaterial>,
    pub waste: Vec<BomWaste>,
}

/// The rows of a table of a card (the objects of the array `data.<table>`).
fn rows(data: &Row, table: &str) -> Vec<Row> {
    data.get(table)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_object().cloned())
        .collect()
}

/// The rows of a table of a card as drafts; a malformed value is an error (as the getters were).
fn draft_rows<R: FieldSet>(data: &Row, table: &str) -> Result<Vec<R::Draft>> {
    rows(data, table)
        .iter()
        .map(|r| R::read_draft(r).strict())
        .collect()
}

impl Spec {
    pub fn of(item: &CatalogItem) -> Result<Spec> {
        let d = &item.data;
        let f = BomData::F;
        let card = BomData::read_draft(d).strict()?;
        let mut materials = Vec::new();
        for r in draft_rows::<BomMaterialRow>(d, MATERIALS)? {
            if let Some(i) = r.item {
                materials.push(BomMaterial {
                    item: i,
                    // saturate: the check of the card refuses a row without a quantity
                    qty: r.qty.unwrap_or(Qty::ZERO),
                    expense_item: r.expense_item,
                });
            }
        }
        let mut waste = Vec::new();
        for r in draft_rows::<BomWasteRow>(d, WASTE)? {
            if let Some(i) = r.item {
                waste.push(BomWaste {
                    item: i,
                    // saturate: the check of the card refuses a row without a quantity
                    qty: r.qty.unwrap_or(Qty::ZERO),
                    // saturate: waste without a price has a zero price, as in the card
                    price: r.price.unwrap_or(Price::ZERO),
                });
            }
        }
        Ok(Spec {
            id: item.id,
            name: item.name.clone(),
            product: d.read_req(f.product)?,
            // saturate: a blank base quantity of a specification is 1 (the default of the field)
            qty_base: card.qty_base.unwrap_or(Qty::from_int(1)),
            division: card.division,
            valid_from: card.valid_from,
            is_default: card.is_default == Some(true),
            materials,
            waste,
        })
    }

    /// The quantity `qty` of a row for one unit of the product.
    pub fn per_unit(&self, qty: Qty) -> Exact {
        per_base(Exact::from(qty), self.qty_base)
    }

    /// The returnable waste of one unit of the product at the price of its possible use.
    pub fn waste_per_unit(&self) -> Exact {
        let values = self.waste.iter();
        values
            .map(|w| self.per_unit(w.qty) * Exact::from(w.price))
            .fold(Exact::ZERO, |sum, value| sum + value)
    }

    /// Norm of every material for an output quantity: `norm × qty / qtyBase`, rounded to the
    /// precision of a quantity (0,001).
    pub fn norms_for(&self, qty: Qty) -> Vec<(BomMaterial, Qty)> {
        self.materials
            .iter()
            .map(|m| (m.clone(), scale(m.qty, qty, self.qty_base)))
            .collect()
    }
}

/// `norm × qty / base` at quantity precision.
pub fn scale(norm: Qty, qty: Qty, base: Qty) -> Qty {
    per_base(Exact::from(norm) * Exact::from(qty), base).to_qty()
}

/// `value / base` for the base quantity of a specification.
fn per_base(value: Exact, base: Qty) -> Exact {
    value
        .checked_div(Exact::from(base))
        // saturate: the base quantity is positive (the card check rejects any other), so the
        // division does not fail
        .unwrap_or(Exact::ZERO)
}

/// Every specification of an organization (not marked for deletion).
pub fn all_specs(ctx: &dyn module_sdk_ledger::PostingReads, org: &Id) -> Result<Vec<Spec>> {
    let mut out = Vec::new();
    for item in ctx.catalog_items(BOM, Some(org))? {
        if item.is_group || item.deletion_mark {
            continue;
        }
        // The error names a card that cannot be read; it is never left out, or the norms, cycles
        // and expected yields would come from the other specifications only.
        out.push(Spec::of(&item)?);
    }
    Ok(out)
}

/// The specification of a product on a date: among the specifications valid on the date (no
/// `validFrom` or `validFrom ≤ date`) the default one wins, then the latest.
///
/// Reads the organization's specifications of the product through the owner index (the product owns
/// its specifications).
pub fn spec_for(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    product: Ref<Item>,
    date: Date,
) -> Result<Option<Spec>> {
    let specs = specs_of(ctx, org, product)?;
    Ok(in_force(&specs, product, date).cloned())
}

/// Every specification of a product in an organization, whatever its dates.
pub fn specs_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    product: Ref<Item>,
) -> Result<Vec<Spec>> {
    let mut specs = Vec::new();
    for item in ctx.catalog_items_of_owner(BOM, &product.id())? {
        if item.org != Some(*org) {
            continue;
        }
        // The error names a card that cannot be read; otherwise another specification of the
        // product would silently be taken in its place.
        specs.push(Spec::of(&item)?);
    }
    Ok(specs)
}

/// The specification of a product in force on a date among `specs` (the rule of [`spec_for`]).
pub fn in_force(specs: &[Spec], product: Ref<Item>, date: Date) -> Option<&Spec> {
    specs
        .iter()
        .filter(|s| s.product == product && s.valid_from.is_none_or(|d| d <= date))
        .max_by_key(|s| (s.is_default, s.valid_from, s.id))
}

/// Path of a row field of the catalog item.
fn path(table: &str, i: usize, field: &str) -> String {
    format!("data.{table}[{i}].{field}")
}

/// Path of a field of the card.
fn data_path(field: &str) -> String {
    format!("data.{field}")
}

fn row_msg(label: &str, i: usize, msg: &str) -> String {
    format!("{label}, рядок {}: {msg}", i + 1)
}

/// The catalog type.
pub struct BomCatalog;

impl CatalogType for BomCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        CatalogTypeMeta::of(BOM, "Специфікація (норми витрат)", "Специфікації")
            .owner(BomData::F.product.name(), &[Item::CODE])
            .org_scoped()
            .data_of::<BomData>()
            .table(TableMeta::new(
                MATERIALS,
                MATERIALS_LABEL,
                BomMaterialRow::field_metas(),
            ))
            .table(TableMeta::new(
                WASTE,
                WASTE_LABEL,
                BomWasteRow::field_metas(),
            ))
    }

    fn fill(&self, r: &dyn PostingReads, item: &mut CatalogItem) -> Result<()> {
        if item.is_group {
            return Ok(());
        }
        let f = BomData::F;
        if !item.data.contains_key(f.is_default.name()) {
            item.data.write(f.is_default, true);
        }
        fill_units(r, item, MATERIALS)?;
        fill_units(r, item, WASTE)
    }
}

/// The invariants of «Специфікація» (`module_sdk_ledger::typed::CatalogInvariants`): a production
/// product, a positive base quantity, the materials (stock items, each listed once, never the
/// product itself) and the waste, one default specification per product and date, no cycle through
/// semi-finished products.
impl CatalogInvariants for Bom {
    type Reading = CardDraft<Bom>;

    fn check(
        card: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let item = &card.item;
        if item.is_group {
            return Ok(());
        }
        card.strict_problems()?;
        let product = card.data.product;
        check_output(product, ctx, errors)?;
        if card.data.qty_base.is_some_and(|qty| !qty.is_positive()) {
            errors.push(FieldError::new(
                data_path(BomData::F.qty_base.name()),
                "Кількість продукту, на яку задано норми, має бути більшою за нуль",
            ));
        }
        check_material_rows(item, product, ctx, errors)?;
        check_waste_rows(item, errors)?;
        if let (Some(product), Some(org)) = (product, item.org) {
            let others: Vec<Spec> = all_specs(ctx, &org)?
                .into_iter()
                .filter(|spec| spec.id != item.id)
                .collect();
            check_one_default(&card.data, product, &others, errors);
            check_no_cycle(item, &others, ctx, errors)?;
        }
        Ok(())
    }
}

/// The product of a specification is a product, a semi-finished product or a service.
fn check_output(
    product: Option<Ref<Item>>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let Some(product) = product else {
        return Ok(());
    };
    let Some(card) = ctx.catalog_item_opt(&product.id())? else {
        return Ok(());
    };
    let kind = ItemKind::of(&card)?;
    let field = data_path(BomData::F.product.name());
    if card.catalog_type != Item::CODE || card.is_group {
        errors.push(FieldError::new(
            field,
            "Оберіть продукт з довідника «Номенклатура»",
        ));
    } else if !fields::OUTPUT_KINDS.contains(&kind) {
        errors.push(FieldError::new(
            field,
            format!(
                "«{}» — не продукція: специфікацію складають для готової продукції, напівфабрикату або послуги (вид номенклатури)",
                card.name
            ),
        ));
    }
    Ok(())
}

/// The materials: stock items, each listed once, never the product itself, with a norm.
fn check_material_rows(
    item: &CatalogItem,
    product: Option<Ref<Item>>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = BomMaterialRow::F;
    let error = |row: usize, field: &str, message: &str| {
        FieldError::new(
            path(MATERIALS, row, field),
            row_msg(MATERIALS_LABEL, row, message),
        )
    };
    let mut seen: HashSet<Ref<Item>> = HashSet::new();
    let rows = draft_rows::<BomMaterialRow>(&item.data, MATERIALS)?;
    for (i, row) in rows.iter().enumerate() {
        if let Some(material) = row.item {
            if Some(material) == product {
                errors.push(error(
                    i,
                    f.item.name(),
                    "матеріал не може бути самим продуктом специфікації",
                ));
            } else if !seen.insert(material) {
                errors.push(error(
                    i,
                    f.item.name(),
                    "матеріал уже є в специфікації — об'єднайте рядки",
                ));
            } else if let Some(card) = ctx.catalog_item_opt(&material.id())?
                && card.catalog_type == Item::CODE
                && !ItemKind::of(&card)?.is_stock()
            {
                errors.push(error(
                    i,
                    f.item.name(),
                    &format!("«{}» — послуга, її не відпускають зі складу", card.name),
                ));
            }
        }
        if !row.qty.is_some_and(|qty| qty.is_positive()) {
            errors.push(error(i, f.qty.name(), "норма має бути більшою за нуль"));
        }
    }
    Ok(())
}

fn check_waste_rows(item: &CatalogItem, errors: &mut Vec<FieldError>) -> Result<()> {
    let f = BomWasteRow::F;
    let rows = draft_rows::<BomWasteRow>(&item.data, WASTE)?;
    for (i, row) in rows.iter().enumerate() {
        if !row.qty.is_some_and(|qty| qty.is_positive()) {
            errors.push(FieldError::new(
                path(WASTE, i, f.qty.name()),
                row_msg(WASTE_LABEL, i, "кількість має бути більшою за нуль"),
            ));
        }
        if row.price.is_some_and(|price| price.is_negative()) {
            errors.push(FieldError::new(
                path(WASTE, i, f.price.name()),
                row_msg(WASTE_LABEL, i, "ціна не може бути від'ємною"),
            ));
        }
    }
    Ok(())
}

/// A product has one default specification from a date.
fn check_one_default(
    data: &<BomData as FieldSet>::Draft,
    product: Ref<Item>,
    others: &[Spec],
    errors: &mut Vec<FieldError>,
) {
    if data.is_default != Some(true) {
        return;
    }
    let same = others.iter().find(|spec| {
        spec.product == product && spec.is_default && spec.valid_from == data.valid_from
    });
    if let Some(same) = same {
        errors.push(FieldError::new(
            data_path(BomData::F.is_default.name()),
            format!(
                "Продукт уже має основну специфікацію «{}» з тією самою датою початку дії. Зніміть позначку «Основна» або вкажіть іншу дату «Діє з»",
                same.name
            ),
        ));
    }
}

/// A specification without errors makes no cycle through semi-finished products.
fn check_no_cycle(
    item: &CatalogItem,
    others: &[Spec],
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if !errors.is_empty() {
        return Ok(());
    }
    if let Some(chain) = cycle(others, &Spec::of(item)?) {
        let names = ctx.names();
        let text: Vec<String> = chain.iter().map(|id| names.get(&id.to_string())).collect();
        errors.push(FieldError::new(
            data_path(MATERIALS),
            format!(
                "Специфікація утворює цикл: {}. Продукт не може входити до власної специфікації через напівфабрикати",
                text.join(" → ")
            ),
        ));
    }
    Ok(())
}

/// A cycle «product → … → product» through the default specifications (the edited one replaces
/// its stored version): the chain of items, or `None`.
pub fn cycle(others: &[Spec], this: &Spec) -> Option<Vec<Ref<Item>>> {
    let mut graph: HashMap<Ref<Item>, Vec<Ref<Item>>> = HashMap::new();
    for s in others.iter().filter(|s| s.is_default) {
        if s.product == this.product {
            continue;
        }
        graph
            .entry(s.product)
            .or_default()
            .extend(s.materials.iter().map(|m| m.item));
    }
    graph.insert(
        this.product,
        this.materials.iter().map(|m| m.item).collect(),
    );
    let mut path = vec![this.product];
    let mut visited = HashSet::new();
    dfs(&graph, this.product, this.product, &mut path, &mut visited).then_some(path)
}

fn dfs(
    graph: &HashMap<Ref<Item>, Vec<Ref<Item>>>,
    node: Ref<Item>,
    target: Ref<Item>,
    path: &mut Vec<Ref<Item>>,
    visited: &mut HashSet<Ref<Item>>,
) -> bool {
    for next in graph.get(&node).into_iter().flatten() {
        if *next == target {
            path.push(*next);
            return true;
        }
        if visited.insert(*next) {
            path.push(*next);
            if dfs(graph, *next, target, path, visited) {
                return true;
            }
            path.pop();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Ref<Item> {
        Ref::new(Id::new())
    }

    fn spec(product: Ref<Item>, materials: &[Ref<Item>]) -> Spec {
        Spec {
            id: Id::new(),
            name: "s".into(),
            product,
            qty_base: Qty::from_int(1),
            division: None,
            valid_from: None,
            is_default: true,
            materials: materials
                .iter()
                .map(|m| BomMaterial {
                    item: *m,
                    qty: Qty::from_int(1),
                    expense_item: None,
                })
                .collect(),
            waste: vec![],
        }
    }

    #[test]
    fn cycles_through_semis_are_found() {
        let (a, b, c, steel) = (item(), item(), item(), item());
        // A ← B ← C, and now C wants A, closing the cycle A → B → C → A.
        let others = vec![spec(a, &[b]), spec(b, &[c, steel])];
        let chain = cycle(&others, &spec(c, &[a])).expect("cycle");
        assert_eq!(chain, vec![c, a, b, c]);
        assert!(cycle(&others, &spec(c, &[steel])).is_none());
        // A non-default specification does not take part.
        let mut b2 = spec(b, &[c]);
        b2.is_default = false;
        assert!(cycle(&[spec(a, &[steel]), b2], &spec(c, &[a])).is_none());
    }

    #[test]
    fn norms_scale_to_the_output() {
        let flour = item();
        let mut s = spec(item(), &[flour]);
        s.qty_base = Qty::from_int(100);
        s.materials[0].qty = "52.5".parse().unwrap();
        // 52,5 kg per 100 loaves → 600 loaves need 315 kg
        assert_eq!(s.norms_for(Qty::from_int(600))[0].1, Qty::from_int(315));
        assert_eq!(
            scale(Qty::from_int(1), Qty::from_int(1), Qty::from_int(3)),
            "0.333".parse().unwrap()
        );
        assert_eq!(
            scale(Qty::from_int(1), Qty::from_int(1), Qty::ZERO),
            Qty::ZERO
        );
    }

    #[test]
    fn the_default_and_latest_specification_wins() {
        let p = item();
        let mut old = spec(p, &[]);
        old.valid_from = Some("2026-01-01".parse().unwrap());
        let mut new = spec(p, &[]);
        new.valid_from = Some("2026-11-01".parse().unwrap());
        let mut alt = spec(p, &[]);
        alt.is_default = false;
        alt.valid_from = Some("2026-12-01".parse().unwrap());
        let date = "2026-11-15".parse().unwrap();
        let all = [old.clone(), new.clone(), alt.clone()];
        let got = in_force(&all, p, date).unwrap();
        assert_eq!(got.id, new.id);
        let without_new = [old.clone(), alt.clone()];
        let got = in_force(&without_new, p, "2026-12-15".parse().unwrap()).unwrap();
        assert_eq!(got.id, old.id);
        assert!(in_force(&[new], p, "2026-10-01".parse().unwrap()).is_none());
    }
}
