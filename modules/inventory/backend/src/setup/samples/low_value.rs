//! Samples of the documents of the low-value items in use: a demo year has none. The items are
//! entered as already in use, because the demo warehouses hold no low-value items.

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kinds::{Division, Employee, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use super::{DocNew, DocParams, id_of, new_item, object};
use crate::documents::low_value::{InUseLine, InUseTables};
use crate::documents::low_value_disposal::LowValueDisposalHeader;
use crate::documents::low_value_handover::{HandoverLine, HandoverSource, LowValueHandoverHeader};
use crate::documents::low_value_transfer::LowValueTransferHeader;
use crate::documents::{LowValueDisposal, LowValueHandover, LowValueTransfer};

/// The people, the place and the item of the samples.
struct Cast {
    org: Id,
    on: Date,
    responsible: Ref<Employee>,
    division: Ref<Division>,
    item: Ref<Item>,
}

/// The posted samples.
pub(super) struct LowValue {
    pub handover: Id,
    pub transfer: Id,
    pub disposal: Id,
}

/// Posts on the day `on` a handover of five items, a transfer of two of them to a division and a
/// disposal of one.
pub(super) fn low_value(ctx: &mut WriteCtx<'_>, org: Id, on: Date) -> Result<LowValue> {
    let c = cast(ctx, org, on)?;
    let handover = save(ctx, &c, LowValueHandover::CODE, 5, |h| {
        let f = LowValueHandoverHeader::F;
        h.write(f.source, HandoverSource::InUseBefore);
        h.write(f.responsible, c.responsible);
    })?;
    let transfer = save(ctx, &c, LowValueTransfer::CODE, 2, |h| {
        let f = LowValueTransferHeader::F;
        h.write(f.responsible_from, c.responsible);
        h.write(f.responsible_to, c.responsible);
        h.write(f.division_to, c.division);
    })?;
    let disposal = save(ctx, &c, LowValueDisposal::CODE, 1, |h| {
        let f = LowValueDisposalHeader::F;
        h.write(f.responsible, c.responsible);
        // The transfer left the items of the person in two places, so the disposal names one.
        h.write(f.division, c.division);
    })?;
    Ok(LowValue {
        handover,
        transfer,
        disposal,
    })
}

/// A responsible person of a demo warehouse, the first division and a new low-value item.
fn cast(ctx: &mut WriteCtx<'_>, org: Id, on: Date) -> Result<Cast> {
    let mut responsible = None;
    for w in ctx.read().catalog_items(Warehouse::CODE, None)? {
        if responsible.is_none() {
            responsible =
                module_sdk_ledger::people::warehouse_mvo(&ctx.read(), Some(Ref::new(w.id)))?;
        }
    }
    let responsible = responsible
        .ok_or_else(|| Error::business("у демо-даних немає складу з відповідальною особою"))?;
    let division = ctx
        .read()
        .catalog_items(Division::CODE, None)?
        .into_iter()
        .find(|d| !d.is_group && !d.deletion_mark && d.org.is_none_or(|o| o == org))
        .ok_or_else(|| Error::business("у демо-даних немає підрозділів"))?;
    let item = new_item(ctx, "Калькулятор настільний", ItemKind::LowValue)?;
    Ok(Cast {
        org,
        on,
        responsible,
        division: Ref::new(division.id),
        item,
    })
}

/// Posts a document of the item with the header `fill` writes.
fn save(
    ctx: &mut WriteCtx<'_>,
    c: &Cast,
    doc_type: &str,
    qty: i64,
    fill: impl FnOnce(&mut Row),
) -> Result<Id> {
    let new = DocNew {
        doc_type,
        org: c.org,
        date: c.on,
        based_on: None,
    };
    let mut d = ctx.call_method("doc.new", serde_json::to_value(new)?)?;
    fill(object(&mut d["header"])?);
    let mut row = Row::new();
    // The rows of the three documents have the same names of the item and the quantity.
    if doc_type == LowValueHandover::CODE {
        row.write(HandoverLine::F.item, c.item);
        row.write(HandoverLine::F.qty, Qty::from_int(qty));
    } else {
        row.write(InUseLine::F.item, c.item);
        row.write(InUseLine::F.qty, Qty::from_int(qty));
    }
    d["tables"][InUseTables::F.items.name()] = Value::Array(vec![Value::Object(row)]);
    let save = DocParams {
        doc: &d,
        post: Some(true),
    };
    id_of(&ctx.call_method("doc.save", serde_json::to_value(save)?)?)
}
