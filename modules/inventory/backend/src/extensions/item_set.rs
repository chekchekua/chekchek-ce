//! The composition of a goods set on the card of a core item (`item`, the extension `Of<Item>`).
//!
//! A set whose card lists its parts is not kept in stock: a sale writes the parts off at their cost
//! (НП(С)БО 9 п. 16) to the cost of the set (Інструкція № 291, субрах. 902), because one item is
//! sold for one price. A set put together beforehand by «Комплектація» has no composition on its
//! card: it is in stock itself.
//!
//! The parts are bought goods, materials and low-value items: the minimum VAT base of a product of
//! the enterprise is its ordinary price, not a purchase price (ПКУ п. 188.1). All of them are sold
//! under the VAT of the set: a line of a tax invoice has one rate, and an exemption cannot be
//! waived (ПКУ п. 30.4, 194.1).

use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::ports::item_sets::other_vat;
use module_sdk_ledger::ports::{ItemSets, SetPart};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DataTables, DocFields, DocTables, FieldSet, NoFields, Ref, TypedRow,
};

use crate::documents::common::stock_item;

/// A part of a set: how much of an item one set takes.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SetPartRow {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість", hint = "На один набір")]
    pub qty: Qty,
}

/// The table that «Склад» adds to an item card.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SetTables {
    #[table(
        label = "Склад набору (реалізація списує складові)",
        rename = "setParts"
    )]
    pub parts: Vec<SetPartRow>,
}

/// The rows of the composition as the card stores them: a blank field is `None`, a malformed value
/// is an error.
fn part_rows(data: &Row) -> Result<Vec<<SetPartRow as FieldSet>::Draft>> {
    data.table_rows(SetTables::F.parts)
        .into_iter()
        .map(|r| SetPartRow::read_draft(r).strict())
        .collect()
}

/// What the message about a part of another VAT advises.
pub const OTHER_VAT_FIX: &str =
    "зберіть набір документом «Комплектація» або продайте складові окремими рядками";

/// The composition of a goods set.
pub struct SetOfItem;

impl Extension for SetOfItem {
    type On = Of<Item>;
    type Fields = NoFields;
    type Tables = SetTables;

    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let rows = part_rows(&on.item.data)?;
        if rows.is_empty() {
            return Ok(());
        }
        let (table, f) = (SetTables::F.parts, SetPartRow::F);
        if on.item.data.read(ItemData::F.kind)? != Some(ItemKind::Goods) {
            out.error_table(table, "Склад набору заповнюють лише в картці товару");
        }
        for (i, row) in rows.iter().enumerate() {
            if !row.qty.is_some_and(Qty::is_positive) {
                out.error_in(
                    table,
                    i,
                    f.qty,
                    "Кількість складової має бути більшою за нуль",
                );
            }
            let Some(item) = row.item else {
                out.error_in(table, i, f.item, "Оберіть складову");
                continue;
            };
            if let Some(problem) = part_problem(r, &on.item, item)? {
                out.error_in(table, i, f.item, problem);
            }
        }
        Ok(())
    }
}

/// Why `part` cannot be a part of `set`; `None` if it can.
fn part_problem(
    r: &dyn module_sdk_ledger::BoundedReads,
    set: &CatalogItem,
    part: Ref<Item>,
) -> Result<Option<String>> {
    if part.id() == set.id {
        return Ok(Some("Набір не може складатися із самого себе".into()));
    }
    let Some(card) = r.catalog_item_opt(&part.id())? else {
        return Ok(None);
    };
    match ItemKind::of(&card)? {
        ItemKind::Goods | ItemKind::Material | ItemKind::LowValue => {}
        ItemKind::Semi | ItemKind::Product | ItemKind::Service => {
            return Ok(Some(format!(
                "«{}» — не куплений запас: набір із власною продукцією зберіть документом «Комплектація»",
                card.name
            )));
        }
    }
    if !part_rows(&card.data)?.is_empty() {
        return Ok(Some(format!(
            "«{}» — теж набір, що списує складові: додайте сюди його складові",
            card.name
        )));
    }
    if other_vat(set, &card)? {
        return Ok(Some(format!(
            "Ставка ПДВ або код пільги «{}» інші, ніж у набору, а в податковій накладній набір — один рядок з однією ставкою (п. 30.4, 194.1 ПКУ): {OTHER_VAT_FIX}",
            card.name
        )));
    }
    Ok(None)
}

/// The parts of an item card; empty if it has no composition. A blank row is refused when the card
/// is saved.
fn parts_of_card(card: &CatalogItem) -> Result<Vec<SetPart>> {
    Ok(part_rows(&card.data)?
        .into_iter()
        .filter_map(|r| r.item.zip(r.qty))
        .map(|(item, qty)| SetPart { item, qty })
        .collect())
}

/// The provider of the port of goods sets.
pub struct InventorySets;

impl ItemSets for InventorySets {
    fn parts(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: Ref<Item>,
    ) -> Result<Vec<SetPart>> {
        match ctx.catalog_item_opt(&item.id())? {
            Some(card) => parts_of_card(&card),
            None => Ok(Vec::new()),
        }
    }
}
