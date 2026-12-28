//! Samples of the documents of kits: a demo year has none. A kit of two goods of a demo warehouse
//! is put together and one of the two kits is taken apart.

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};

use super::{DocNew, DocParams, goods_in_stock, id_of, new_item, object};
use crate::documents::kit_assembly::{KitAssemblyHeader, KitAssemblyTables, KitComponentLine};
use crate::documents::kit_disassembly::{KitDisassemblyHeader, KitDisassemblyTables, KitPartLine};
use crate::documents::{KitAssembly, KitDisassembly};

/// The posted samples.
pub(super) struct Kits {
    pub assembly: Id,
    pub disassembly: Id,
}

/// Posts on the day `on` the assembly of two kits and the disassembly of one.
pub(super) fn kits(ctx: &mut WriteCtx<'_>, org: Id, on: Date) -> Result<Kits> {
    let stock = goods_in_stock(ctx, org, on)?;
    let enough = |qty: Qty| qty >= Qty::from_int(2);
    // The two goods lie in one warehouse: the largest balance and its first neighbour.
    let (warehouse, first, second) = stock
        .iter()
        .filter(|(_, _, qty, _)| enough(*qty))
        .find_map(|(w, item, _, _)| {
            let second = stock
                .iter()
                .find(|(w2, i2, qty, _)| w2 == w && i2 != item && enough(*qty))?;
            Some((*w, *item, second.1))
        })
        .ok_or_else(|| Error::business("у демо-даних немає складу з двома товарами"))?;
    let kit = new_item(ctx, "Набір подарунковий", ItemKind::Goods)?;

    let new = DocNew {
        doc_type: KitAssembly::CODE,
        org,
        date: on,
        based_on: None,
    };
    let mut d = ctx.call_method("doc.new", serde_json::to_value(new)?)?;
    let h = object(&mut d["header"])?;
    h.write(KitAssemblyHeader::F.warehouse, warehouse);
    h.write(KitAssemblyHeader::F.kit, kit);
    h.write(KitAssemblyHeader::F.qty, Qty::from_int(2));
    let rows = [first, second].map(|item| {
        let mut row = Row::new();
        row.write(KitComponentLine::F.item, item);
        row.write(KitComponentLine::F.qty, Qty::from_int(2));
        Value::Object(row)
    });
    d["tables"][KitAssemblyTables::F.components.name()] = Value::Array(rows.into());
    let assembly = post(ctx, &d)?;

    let new = DocNew {
        doc_type: KitDisassembly::CODE,
        org,
        date: on,
        based_on: Some(assembly),
    };
    let mut d = ctx.call_method("doc.new", serde_json::to_value(new)?)?;
    object(&mut d["header"])?.write(KitDisassemblyHeader::F.qty, Qty::from_int(1));
    let table = KitDisassemblyTables::F.parts;
    if let Some(rows) = d["tables"][table.name()].as_array_mut() {
        for row in rows {
            object(row)?.write(KitPartLine::F.qty, Qty::from_int(1));
        }
    }
    Ok(Kits {
        assembly,
        disassembly: post(ctx, &d)?,
    })
}

fn post(ctx: &mut WriteCtx<'_>, doc: &Value) -> Result<Id> {
    let save = DocParams {
        doc,
        post: Some(true),
    };
    id_of(&ctx.call_method("doc.save", serde_json::to_value(save)?)?)
}
