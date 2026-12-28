//! The calculator's derived rows in canonical form. What a costing request writes (the movements of
//! the valued registers, GL entries) is compared with what is stored, so only the requests whose
//! rows differ are rewritten. The row types, the subconto of an account of a key and the attributes
//! of a transfer receipt come from the core's valuation storage (`module_sdk_ledger::stock`, its
//! store), which reads the stored rows into them.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{COVER_UNITS, ValuedLayout};
pub use module_sdk_ledger::stock::{EntryRow, MovRow, lot_attrs, stock_subs};

use super::chain::{CoverUnits, LISTED_STEPS};
use super::state::Portion;

/// The field of the way in the units of a correction ([`CoverUnits::path`]).
const PATH: &str = "path";

/// Adjacent portions of the same batch merged into one.
pub(crate) fn merge_by_batch(portions: &[Portion]) -> Vec<Portion> {
    let mut out: Vec<Portion> = Vec::with_capacity(portions.len());
    for p in portions {
        match out.last_mut() {
            Some(last) if last.batch == p.batch => {
                last.qty += p.qty;
                last.amount += p.amount;
                last.writedown += p.writedown;
                last.since = last.since.min(p.since);
            }
            _ => out.push(p.clone()),
        }
    }
    out
}

/// The canonical form of a movement about to be written to a valued register. `def` is the
/// definition of the register: the dimensions are taken by position, the quantity and amount by the
/// layout.
pub(crate) fn canonical_movement(
    m: &RegMovement,
    default_moment: Moment,
    def: &RegisterDef,
    layout: &ValuedLayout,
) -> Result<MovRow> {
    let dims: Vec<Option<String>> = def
        .dims
        .iter()
        .map(|d| {
            m.dims
                .iter()
                .find(|(n, _)| *n == d.name)
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty())
        })
        .collect();
    let mut qty = Qty::ZERO;
    let mut amount = Amount::ZERO;
    for (name, v) in &m.values {
        match v {
            module_sdk_ledger::ResValue::Qty(q) if name == layout.qty_name => qty = *q,
            module_sdk_ledger::ResValue::Amount(a) if name == layout.amount_name => amount = *a,
            // A resource with another name or kind is not the valued quantity or amount.
            module_sdk_ledger::ResValue::Qty(_)
            | module_sdk_ledger::ResValue::Amount(_)
            | module_sdk_ledger::ResValue::Int(_) => {}
        }
    }
    let (arrived, writedown) = lot_attrs(m.attrs.as_ref())?;
    Ok(MovRow {
        register: m.register.clone(),
        sign: i64::from(m.sign),
        dims,
        qty,
        amount,
        // saturate: a movement stored without its own moment sorts at the moment of its document
        moment: m.moment.unwrap_or(default_moment),
        arrived,
        writedown,
        cover_of: m
            .attrs
            .as_ref()
            .is_some_and(|a| a.get(module_sdk_ledger::stock::COVER_OF).is_some()),
        chain: module_sdk_ledger::stock::chain_attrs(m.attrs.as_ref()),
    })
}

/// A stored movement as the calculator compares it.
#[derive(Debug, Clone)]
pub(crate) struct StoredRow {
    /// The movement with the way of a correction in the form the calculator writes now
    /// ([`CoverUnits::normalized`]). Everything else is as it is stored.
    pub(crate) row: MovRow,
    /// The way as an earlier version wrote it, if in another form.
    former: Option<Value>,
}

/// The stored rows of the request lines (the document and the number of the line) with a way that an
/// earlier version wrote in another form.
pub(crate) type FormerRows = BTreeMap<(Id, i64), Vec<StoredRow>>;

impl StoredRow {
    pub(crate) fn read(mut row: MovRow) -> Result<StoredRow> {
        let mut former = None;
        if let Some(units) = row.chain.as_mut().and_then(|c| c.get_mut(COVER_UNITS))
            && let Some(way) = units.get(PATH)
            && way
                .as_array()
                .is_some_and(|steps| steps.len() > LISTED_STEPS)
        {
            let damaged = |e| Error::internal(format!("«{COVER_UNITS}» коригування: {e}"));
            let read: CoverUnits = serde_json::from_value(units.clone()).map_err(damaged)?;
            let now = serde_json::to_value(read.normalized().path).map_err(damaged)?;
            if now != *way {
                former = Some(std::mem::replace(&mut units[PATH], now));
            }
        }
        Ok(StoredRow { row, former })
    }

    /// Whether an earlier version wrote the way in another form.
    pub(crate) fn is_former(&self) -> bool {
        self.former.is_some()
    }
}

/// Puts the way of a correction back in the form it is stored in, when the correction `m` about to
/// be written (`row` in canonical form) is one of the `former` rows, which it leaves: a rewritten line
/// keeps the rows that say the same as they were, in a closed period too.
pub(crate) fn keep_form(m: &mut RegMovement, row: &MovRow, former: &mut Vec<StoredRow>) {
    let Some(same) = former.iter().position(|s| s.row == *row) else {
        return;
    };
    if let Some(way) = former.remove(same).former
        && let Some(units) = m.attrs.as_mut().and_then(|a| a.get_mut(COVER_UNITS))
    {
        units[PATH] = way;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use module_sdk_ledger::accounts::AccountKind;
    use module_sdk_ledger::stock::{STOCK_VALUED, ValuedRegister};
    use pretty_assertions::assert_eq;

    use crate::domain::costing::{STOCK, StockKey};

    fn account(subconto: &[&str]) -> Account {
        Account {
            code: "x".into(),
            name: "x".into(),
            kind: AccountKind::Active,
            parent_code: None,
            quantitative: true,
            currency: false,
            off_balance: false,
            subconto: subconto.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn stock_def() -> RegisterDef {
        <module_sdk_ledger::stock::register::StockRecord as module_sdk_ledger::typed::RegisterRecord>::register_def()
    }

    fn stock_layout() -> ValuedLayout {
        ValuedLayout::of_def(&STOCK_VALUED, &stock_def()).unwrap()
    }

    #[test]
    fn stock_subconto_follows_the_account_order() {
        let layout = stock_layout();
        let key = StockKey::new(
            module_sdk_ledger::typed::Ref::new(Id::new()),
            module_sdk_ledger::typed::Ref::new(Id::new()),
        );
        let (w, i) = (
            Some(key.warehouse().unwrap().unwrap().to_string()),
            Some(key.item.to_string()),
        );
        // 281: item, warehouse
        assert_eq!(
            stock_subs(&layout, Some(&account(&["item", "warehouse"])), &key),
            [i.clone(), w.clone(), None]
        );
        // 285: warehouse, item
        assert_eq!(
            stock_subs(&layout, Some(&account(&["warehouse", "item"])), &key),
            [w, i.clone(), None]
        );
        // 212: item only; unknown kinds stay empty
        assert_eq!(
            stock_subs(
                &layout,
                Some(&account(&["item", module_sdk_ledger::assets::FIXED_ASSET])),
                &key
            ),
            [i, None, None]
        );
        assert_eq!(stock_subs(&layout, None, &key), [None, None, None]);
    }

    #[test]
    fn the_subconto_of_a_location_of_several_dimensions_come_by_their_kinds() {
        const AGENTS: ValuedRegister = ValuedRegister {
            register: "consignment.stock_at_agents",
            location: &["counterparty", "contract", "kind"],
            item: "item",
            batch: "batch",
            qty: "qty",
            amount: "amount",
            zero_rule: None,
        };
        // Has the shape of `consignment.stock_at_agents` (mod-consignment `AgentStockRecord`; a
        // code dimension `kind` beside the references).
        #[derive(module_sdk_ledger::typed::RegisterRecord, Debug, Clone, PartialEq)]
        #[register(
            code = "consignment.stock_at_agents",
            label = "Запаси в комісіонерів",
            balance
        )]
        struct AgentsRecord {
            #[dim(label = "Контрагент")]
            counterparty:
                Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Counterparty>>,
            #[dim(label = "Договір")]
            contract: Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Contract>>,
            #[dim(label = "Вид")]
            kind: Option<String>,
            #[dim(label = "Номенклатура")]
            item: Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Item>>,
            #[dim(label = "Партія")]
            batch: Option<module_sdk_ledger::typed::AnyDocRef>,
            #[resource(label = "Кількість")]
            qty: Qty,
            #[resource(label = "Сума")]
            amount: Amount,
        }
        use module_sdk_ledger::typed::RegisterRecord as _;
        let def = AgentsRecord::register_def();
        let layout = ValuedLayout::of_def(&AGENTS, &def).unwrap();
        let (cp, contract, item) = (Id::new(), Id::new(), Id::new());
        let key = StockKey::at(
            "consignment.stock_at_agents",
            module_sdk_ledger::stock::Loc::of([
                cp.to_string(),
                contract.to_string(),
                "COMMISSION".into(),
            ]),
            item,
        );
        // 283: item, counterparty, contract
        assert_eq!(
            stock_subs(
                &layout,
                Some(&account(&["item", "counterparty", "contract"])),
                &key
            ),
            [
                Some(item.to_string()),
                Some(cp.to_string()),
                Some(contract.to_string())
            ]
        );
        let m = AgentsRecord {
            counterparty: Some(module_sdk_ledger::typed::Ref::new(cp)),
            contract: Some(module_sdk_ledger::typed::Ref::new(contract)),
            kind: Some("COMMISSION".into()),
            item: Some(module_sdk_ledger::typed::Ref::new(item)),
            batch: None,
            qty: Qty::from_int(1),
            amount: Amount::from_int(5),
        }
        .receipt();
        let moment = Moment::new(NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(), 9);
        let row = canonical_movement(&m, moment, &def, &layout).unwrap();
        assert_eq!(row.key(&layout).unwrap(), Some(key));
        assert_eq!(row.dims[4], None);
    }

    #[test]
    fn canonical_form_of_a_movement() {
        let moment = Moment::new(NaiveDate::from_ymd_opt(2026, 2, 3).unwrap(), 9);
        let f = module_sdk_ledger::stock::register::StockRecord::F;
        let m = RegMovement::expense(STOCK)
            .dim(f.warehouse.name(), "w")
            .dim(f.item.name(), "i")
            .dim(f.batch.name(), "")
            .qty(f.qty.name(), Qty::from_int(2))
            .amount(f.amount.name(), Amount::from_int(7));
        let row = canonical_movement(&m, moment, &stock_def(), &stock_layout()).unwrap();
        assert_eq!(row.sign, -1);
        assert_eq!(row.dims[2], None, "an empty batch is stored as NULL");
        assert_eq!(
            (row.qty, row.amount),
            (Qty::from_int(2), Amount::from_int(7))
        );
        assert_eq!(row.moment, moment);
    }
}
