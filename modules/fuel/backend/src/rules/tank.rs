//! `fuel.tank_bounds`: the fuel in the tank of a vehicle never exceeds the capacity of the tank
//! named in the card of the vehicle, at every moment.
//!
//! **Basis.** The tank is a place of fuel stock (Інструкція № 291, субрах. 203; МР № 2 п. 5.3 — the
//! quantity of inventories by storage places); the physical capacity of the tank bounds the fuel
//! that can be in it, the waybill records the fuel in the tank at departure and at return (наказ
//! Мінтрансу № 43 «Норми витрат палива» **(unverified:** реквізити подорожнього листа**)**). The
//! waybill checks its own refuelling and the fuel at return; the rule keeps the balance of the tank
//! right whatever moves the fuel (a refuel by another document, a back-dated waybill). The lower
//! bound (≥ 0) is the negative balance control of `stock`.
//!
//! **What is checked.** For every tank of a vehicle (a place «Бак транспортного засобу» of a
//! vehicle with «Місткість бака») whose fuel a document moves: the running quantity of each fuel in
//! the tank over all its movements ≤ the capacity, on the date of the document and later. An excess
//! is the fault of the document only if the document itself leaves more fuel in the tank by that
//! moment: a waybill that burns fuel is posted whatever refuels are entered after it. Later dates
//! are checked up to the last issue from the tank: the refuels of a month are entered from the
//! report of the filling stations before the waybills, and after the last waybill the balance still
//! lacks the consumption.

use module_sdk_ledger::kernel;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RecorderData,
    RuleMeta,
};

use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Ref, ResourceValue};

use crate::documents::waybill::DOC_TYPE;
use crate::model::catalogs::warehouse::fuel_place_of;
use crate::model::catalogs::{FuelPlace, FuelVehicle};
use crate::model::tank::tank_owner;

/// Code of the rule.
pub const CODE: &str = "fuel.tank_bounds";

/// See the module documentation.
pub struct TankBounds;

/// Whether the place is the tank of a vehicle, read once per check: the rule judges every recorder
/// with movements of `stock`, including write-offs of goods.
fn is_tank(ctx: &CheckCtx<'_>, place: &Id) -> Result<bool> {
    type Places = RefCell<HashMap<Id, bool>>;
    let memo = ctx.shared_typed::<Places>("fuel.tank_places", Default::default);
    if let Some(t) = memo.borrow().get(place) {
        return Ok(*t);
    }
    let tank = match ctx.read.catalog_item_opt(place)? {
        Some(w) => fuel_place_of(&w)? == Some(FuelPlace::Tank),
        None => false,
    };
    memo.borrow_mut().insert(*place, tank);
    Ok(tank)
}

/// More fuel in the tank than it holds: the moment and the quantity in the tank.
struct Excess {
    moment: Moment,
    qty: Qty,
}

/// What a moment changes in the tank.
#[derive(Default)]
struct Change {
    /// All the movements of the moment.
    all: Qty,
    /// Those of the document being judged.
    own: Qty,
}

/// The first excess over `capacity` that the document with the movements `own` answers for (see the
/// module documentation); `others` are the movements of the other documents.
fn first_excess<'m>(
    others: &[StoredMovement],
    own: impl Iterator<Item = &'m StoredMovement>,
    capacity: Qty,
) -> Result<Option<Excess>> {
    let name = StockRecord::F.qty.name();
    let mut changes: BTreeMap<Moment, Change> = BTreeMap::new();
    // The last moment through which the balance of the tank is entered.
    let mut entered: Option<Moment> = None;
    for (m, is_own) in others
        .iter()
        .map(|m| (m, false))
        .chain(own.map(|m| (m, true)))
    {
        let q = <Qty as ResourceValue>::get(&m.row, name)?;
        let change = changes.entry(m.moment).or_default();
        let signed = if m.sign < 0 { -q } else { q };
        change.all += signed;
        if is_own {
            change.own += signed;
        }
        if m.sign < 0 || is_own {
            entered = entered.max(Some(m.moment));
        }
    }
    let (mut qty, mut added) = (Qty::ZERO, Qty::ZERO);
    for (moment, change) in changes {
        qty += change.all;
        added += change.own;
        if qty > capacity && added.is_positive() && Some(moment) <= entered {
            return Ok(Some(Excess { moment, qty }));
        }
    }
    Ok(None)
}

impl Invariant for TankBounds {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> &str {
        "Пальне в баку транспортного засобу не перевищує місткості бака"
    }

    fn norm(&self) -> &str {
        "Інструкція № 291, субрах. 203; МР № 2 п. 5.3 (облік запасів за місцями зберігання)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    /// L2 of the module (`Cm·Bus`).
    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(
                "Методичні рекомендації з бухгалтерського обліку запасів, наказ Мінфіну від 10.01.2007 № 2",
                "п. 5.3",
                2022,
                10,
                18,
            ))
            .also(Basis::verified(
                "Інструкція № 291",
                "субрах. 203",
                2025,
                12,
                23,
            ))
            .area("fuel")
            .level(Level::L2)
            .gate(Gate::Commit)
            .outcome(Outcome::Business)
            .since("0.5.0")
            .cost(Cost::PerRecorder)
            .registers(&[StockRecord::CODE])
            .legal_paths(&[DOC_TYPE])
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let s = StockRecord::F;
        let (warehouse, item_dim) = (s.warehouse.name(), s.item.name());
        let mut tanks: BTreeSet<(String, String)> = BTreeSet::new();
        for m in doc
            .movements
            .iter()
            .filter(|m| m.register == StockRecord::CODE)
        {
            let (Some(wh), Some(item)) = (m.row.dim(warehouse), m.row.dim(item_dim)) else {
                continue;
            };
            tanks.insert((wh.to_string(), item.to_string()));
        }
        for (wh, item) in tanks {
            let Some(tank) = module_sdk_ledger::stored_id(Some(&wh), "склад регістру запасів")?
            else {
                continue;
            };
            if !is_tank(ctx, &tank)? {
                continue;
            }
            let Some(owner) = tank_owner(&ctx.read, &doc.org, Ref::new(tank), None)? else {
                continue;
            };
            let Some(capacity) = FuelVehicle::load(&ctx.read, &owner.id)?.and_then(|v| v.capacity)
            else {
                continue;
            };
            let others = ctx.read.movements(
                &MovementQuery::new(StockRecord::CODE, doc.org)
                    .filter(DimFilter::new().eq(warehouse, &wh).eq(item_dim, &item))
                    .exclude_recorder(doc.id),
            )?;
            let own = doc.movements.iter().filter(|m| {
                m.register == StockRecord::CODE
                    && m.row.dim(warehouse) == Some(wh.as_str())
                    && m.row.dim(item_dim) == Some(item.as_str())
            });
            if let Some(Excess { moment, qty }) = first_excess(&others, own, capacity)? {
                out.push(
                    Finding::new(format!(
                        "Бак «{}» ТЗ «{}»: на {} у баку {} л пального «{}» — більше за місткість бака {} л",
                        ctx.name(&wh),
                        owner.name,
                        kernel::format_date_ua(moment.date),
                        kernel::format_qty_ua(qty),
                        ctx.name(&item),
                        kernel::format_qty_ua(capacity),
                    ))
                    .field(crate::documents::waybill::meta::WaybillTables::F.refuels.name())
                    .at(moment.date)
                    .key(json!({"tank": wh, "item": item}))
                    .magnitude((qty - capacity).decimal())
                    .details(json!({
                        "tank": wh,
                        "item": item,
                        "qty": qty,
                        "capacity": capacity,
                        "at": moment.date,
                    })),
                );
            }
        }
        Ok(())
    }
}
