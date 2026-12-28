//! What the three documents of the low-value items in use share: the holder (the responsible
//! person and the place), the rows, the quantity a holder has, the checks and the fill command.
//!
//! НП(С)БО 9 п. 23; Інструкція № 291, рахунок 22: after the value is written off, the items are
//! counted by quantity for each responsible person and place until they are worn out.

use std::collections::HashMap;

use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::{Division, Employee, Item};
use module_sdk_ledger::meta::PartyMeta;
use module_sdk_ledger::meta::derived::{DeriveScope, blank};
use module_sdk_ledger::people::MVO_ON;
use module_sdk_ledger::ports::Staffing;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::RegKey;
use module_sdk_ledger::typed::{DocFields, DocTables, Ref, RegisterRecord, TypedRow};

use super::common::{clear, not_group, stock_moment};
use super::low_value_disposal::LowValueDisposalHeader;
use super::low_value_handover::LowValueHandoverHeader;
use super::low_value_transfer::LowValueTransferHeader;
use crate::registers::LowValueRecord;

/// Label of the table of items in the three documents.
pub(crate) const ITEMS_LABEL: &str = "Предмети";

/// RPC method of the form command «Заповнити предметами особи».
pub const FILL_IN_USE: &str = "inventory.lowValue.fill";

/// The item of a row: a low-value item, not a group.
pub(crate) fn low_value_item(f: FieldMeta) -> FieldMeta {
    f.choice(not_group("«{value}» — група номенклатури, оберіть предмет"))
        .choice(
            ChoiceParam::values(ItemData::F.kind.name(), &[ItemKind::LowValue.code()]).message(
                "«{value}» — не малоцінний та швидкозношуваний предмет: в експлуатації обліковують номенклатуру виду «МШП» (рахунок 22)",
            ),
        )
}

/// The person who gives the items away: a party without a role of its own (the role has one name in
/// a document), whoever works on the date first. The condition is soft: what a dismissed employee
/// had is still written off or handed on.
pub(crate) fn former_holder(f: FieldMeta) -> FieldMeta {
    f.party(PartyMeta::default().extra()).choice(
        MVO_ON
            .by_context(ChoiceContextKey::Date)
            .soft()
            .message("«{value}» не працює в організації на дату документа: перевірте, чи предмети справді обліковуються за цією особою"),
    )
}

/// The person who receives the items: working on the date, a party without a role of its own.
pub(crate) fn new_holder(f: FieldMeta) -> FieldMeta {
    module_sdk_ledger::people::mvo(f).party(PartyMeta::default().extra())
}

/// The place where the items are used: a division, not a group.
pub(crate) fn place(f: FieldMeta) -> FieldMeta {
    f.choice(not_group(
        "«{value}» — група підрозділів, оберіть підрозділ",
    ))
}

/// The rule of the place of the person who receives the items («Місце експлуатації» of a handover,
/// «Куди» of a transfer): the division the person works in on the date.
pub(crate) const PLACE_OF_RECEIVER: &str = "inventory.lowValuePlaceOfReceiver";

/// [`PLACE_OF_RECEIVER`] for the document of `s`.
pub(crate) fn derive_place_of_receiver(
    ctx: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let (handover, transfer) = (LowValueHandoverHeader::F, LowValueTransferHeader::F);
    let holder = [handover.responsible.name(), transfer.responsible_to.name()];
    let (Some(org), Some(on), Some(person)) = (s.org, s.date, person_of(s, holder)) else {
        return Ok(None);
    };
    if posted_without_place(ctx, s, holder)? {
        return Ok(None);
    }
    let Some(staffing) = ctx.port::<dyn Staffing>() else {
        return Ok(None);
    };
    let division = staffing.division_on(ctx, &org, Ref::new(person), on)?;
    Ok(division.map(|d| Value::String(d.to_string())))
}

/// The rule of the place the items leave («Звідки» of a transfer, «Місце експлуатації» of a
/// disposal): the one the person has them in, if it is the only one.
/// What the document itself has already taken still counts: it is being drawn up again.
pub(crate) const PLACE_OF_ITEMS: &str = "inventory.lowValuePlaceOfItems";

/// [`PLACE_OF_ITEMS`] for the document of `s`.
pub(crate) fn derive_place_of_items(
    ctx: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let (disposal, transfer) = (LowValueDisposalHeader::F, LowValueTransferHeader::F);
    let holder = [
        disposal.responsible.name(),
        transfer.responsible_from.name(),
    ];
    let (Some(org), Some(on), Some(person)) = (s.org, s.date, person_of(s, holder)) else {
        return Ok(None);
    };
    if posted_without_place(ctx, s, holder)? {
        return Ok(None);
    }
    let f = LowValueRecord::F;
    let rows = ctx.key_balance_excluding(
        LowValueRecord::CODE,
        &org,
        MomentBound::end_of_day(on),
        &RegKey::of(person),
        &[f.division.name()],
        &without(s.id),
    )?;
    let mut places = Vec::new();
    for r in rows {
        if r.qty(f.qty.name())?.is_positive() {
            places.push(r.ref_id(f.division)?);
        }
    }
    Ok(match places.as_slice() {
        [Some(only)] => Some(Value::String(only.to_string())),
        _ => None,
    })
}

/// The movements of the document `id` are left out of a balance.
fn without(id: Option<Id>) -> Exclude {
    Exclude {
        recorder: id,
        ..Exclude::none()
    }
}

/// The person of the document of `s`: the first of the fields `holder` it has.
fn person_of(s: &DeriveScope<'_>, holder: [&str; 2]) -> Option<Id> {
    holder.into_iter().find_map(|field| s.id(field))
}

/// Whether the document of `s` is posted without the place, for the same person on the same date.
/// The register counts its items without a place, and so do the documents after it: a place the
/// program adds on a later save would leave them taking what is not there. The accountant can enter
/// the place.
fn posted_without_place(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>, holder: [&str; 2]) -> Result<bool> {
    let Some(id) = s.id else {
        return Ok(false);
    };
    let Some(stored) = ctx.document_opt(&id)?.filter(Document::is_posted) else {
        return Ok(false);
    };
    let stored_value = |field: &str| stored.header.get(field).filter(|v| !blank(v));
    let same_person = holder
        .into_iter()
        .all(|field| stored_value(field) == s.get(field));
    Ok(stored_value(s.field).is_none() && same_person && Some(stored.date) == s.date)
}

/// Who has the items and where: the key of the register `inventory.low_value_in_use`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder {
    pub responsible: Ref<Employee>,
    pub division: Option<Ref<Division>>,
}

impl Holder {
    /// What the holder has in use just before `doc`, by item, without the movements of `doc` itself:
    /// a posted document moved to a later date would count its own items as already gone.
    pub fn in_use(
        self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<HashMap<Ref<Item>, Qty>> {
        let f = LowValueRecord::F;
        let key = RegKey::of(self.responsible.id());
        let key = match self.division {
            Some(d) => key.eq(f.division.name(), d.id()),
            None => key.is_null(f.division.name()),
        };
        let rows = ctx.key_balance_excluding(
            LowValueRecord::CODE,
            &doc.org,
            MomentBound::Before(stock_moment(doc)),
            &key,
            &[f.item.name()],
            &without(Some(doc.id)),
        )?;
        let mut out = HashMap::new();
        for r in rows {
            if let Some(item) = r.ref_id(f.item)? {
                out.insert(Ref::new(item), r.qty(f.qty.name())?);
            }
        }
        Ok(out)
    }

    /// «Коваль Ольга Сергіївна, Відділ продажу».
    pub fn text(self, ctx: &dyn module_sdk_ledger::BoundedReads) -> Result<String> {
        let person = ctx.repr(&self.responsible.id().to_string())?;
        Ok(match self.division {
            Some(d) => format!("{person}, {}", ctx.repr(&d.id().to_string())?),
            None => person,
        })
    }

    /// A movement of the register: `sign` +1 for items the holder receives, −1 for those that leave.
    pub(crate) fn movement(self, sign: i8, item: Ref<Item>, qty: Qty) -> RegMovement {
        LowValueRecord {
            responsible: Some(self.responsible),
            division: self.division,
            item: Some(item),
            qty,
        }
        .movement(sign)
    }
}

/// The quantity of `item` among what a holder has ([`Holder::in_use`]).
fn held_qty(held: &HashMap<Ref<Item>, Qty>, item: Ref<Item>) -> Qty {
    held.get(&item).into_iter().sum()
}

/// A row of a document that takes items from their holder: a transfer or a disposal.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InUseLine {
    #[field(label = "Номенклатура", meta = low_value_item)]
    pub item: Ref<Item>,
    #[field(
        label = "В експлуатації",
        read_only,
        skip_on_tab,
        hint = "Скільки таких предметів має ця особа в цьому місці на дату документа"
    )]
    pub in_use: Option<Qty>,
    #[field(label = "Кількість")]
    pub qty: Qty,
}

/// The table of a transfer.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct InUseTables {
    #[table(label = ITEMS_LABEL)]
    pub items: Vec<InUseLine>,
}

/// The message of row `i`: «Предмети, рядок 1: …».
pub(crate) fn row_msg(i: usize, text: &str) -> String {
    format!("{ITEMS_LABEL}, рядок {}: {text}", i + 1)
}

/// The path of a field of row `i`: `items[0].qty`.
pub(crate) fn path(i: usize, field: &str) -> String {
    format!("{}[{i}].{field}", InUseTables::F.items.name())
}

/// The recalculation of the rows: what the holder has of each item.
pub(crate) fn fill_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    holder: Option<Holder>,
) -> Result<()> {
    let held = match holder {
        Some(h) => h.in_use(ctx, doc)?,
        None => HashMap::new(),
    };
    let l = InUseLine::F;
    let rows = doc
        .tables
        .entry(InUseTables::F.items.name().to_string())
        .or_default();
    for row in rows.iter_mut() {
        match row.read(l.item)? {
            Some(item) if holder.is_some() => {
                row.write(l.in_use, held_qty(&held, item));
            }
            Some(_) | None => clear(row, l.in_use),
        }
    }
    Ok(())
}

/// The checks of the rows without the holder: at least one row, a positive quantity, every item
/// once.
pub(crate) fn check_rows(rows: &[(Option<Ref<Item>>, Option<Qty>)], errors: &mut Vec<FieldError>) {
    let l = InUseLine::F;
    if rows.is_empty() {
        errors.push(FieldError::new(
            InUseTables::F.items.name(),
            "Додайте хоча б один предмет",
        ));
    }
    for (i, (item, qty)) in rows.iter().enumerate() {
        if !qty.is_some_and(|q| q.is_positive()) {
            errors.push(FieldError::new(
                path(i, l.qty.name()),
                row_msg(i, "кількість має бути більшою за нуль"),
            ));
        }
        if item.is_some()
            && let Some(first) = rows[..i].iter().position(|(other, _)| other == item)
        {
            errors.push(FieldError::new(
                path(i, l.item.name()),
                row_msg(i, &format!("цей предмет уже є в рядку {}", first + 1)),
            ));
        }
    }
}

/// The checks of the rows that take items from `holder`: [`check_rows`] and no more than the holder
/// has on the date (НП(С)БО 9 п. 23). A document in the past that takes what a later one already
/// used is refused by the negative balance control of the register.
pub(crate) fn check_taken(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    holder: Option<Holder>,
    rows: &[InUseLineDraft],
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let pairs: Vec<_> = rows.iter().map(|r| (r.item, r.qty)).collect();
    check_rows(&pairs, errors);
    let Some(holder) = holder else {
        return Ok(());
    };
    let held = holder.in_use(ctx, doc)?;
    for (i, row) in rows.iter().enumerate() {
        let (Some(item), Some(qty)) = (row.item, row.qty) else {
            continue;
        };
        let has = held_qty(&held, item);
        if qty > has {
            errors.push(FieldError::new(
                path(i, InUseLine::F.qty.name()),
                row_msg(
                    i,
                    &format!(
                        "«{}» ({}) — в експлуатації {}, більше взяти не можна",
                        ctx.repr(&item.id().to_string())?,
                        holder.text(ctx)?,
                        format::qty(has),
                    ),
                ),
            ));
        }
    }
    Ok(())
}

/// The command «Заповнити предметами особи»: adds every item the holder has that is not in the rows
/// yet, with the whole quantity.
pub(crate) fn fill_in_use(
    ctx: &ReadCtx<'_>,
    doc: &mut Document,
    holder: Option<Holder>,
) -> Result<()> {
    let holder = holder.ok_or_else(|| {
        Error::validation("Оберіть відповідальну особу, предметами якої заповнити документ")
    })?;
    let l = InUseLine::F;
    let table = InUseTables::F.items.name();
    let mut present = Vec::new();
    for r in doc.rows(table) {
        present.extend(r.read(l.item)?);
    }
    let names = ctx.names();
    let mut missing: Vec<(String, Ref<Item>, Qty)> = holder
        .in_use(ctx, doc)?
        .into_iter()
        .filter(|(item, qty)| qty.is_positive() && !present.contains(item))
        .map(|(item, qty)| (names.sort_key(&item.id().to_string()), item, qty))
        .collect();
    missing.sort();
    for (_, item, qty) in missing {
        let mut row = Row::new();
        row.write(l.item, item);
        row.write(l.qty, qty);
        doc.tables.entry(table.to_string()).or_default().push(row);
    }
    Ok(())
}
