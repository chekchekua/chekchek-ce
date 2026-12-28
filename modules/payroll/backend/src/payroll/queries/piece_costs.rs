//! The pay by the piece-work orders of a month and the labour costs that go with it
//! ([`module_sdk_ledger::ports::LaborHours::piece_work`]).
//!
//! An order names the product, and the row of the payroll names the order (`sourceDoc`), so the pay
//! of an employee is traced to the products (НП(С)БО 16 п. 13). The part of a brigade's member is
//! split between the works of the order by their amounts. The top-up to the minimum wage and the ЄСВ
//! name no product: they follow the pay of the same employee (a provisional decision).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::ports::{PieceWork, PieceWorkPay};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow as _};

use super::labor_costs::{PostedPay, costs_of_month, place_of};
use crate::payroll::documents::interim::ADVANCE_DOC;
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::documents::piece_work::PIECE_WORK_ORDER;
use crate::payroll::documents::piece_work::model::WORKS;
use crate::payroll::model::catalogs::accrual_kind::{Kinds, Method};

/// The works of an order by product with their amounts.
type Works = Vec<(Option<Ref<Item>>, Amount)>;

/// The pay of an employee at a place for a product.
type PayKey = (Id, CarriedSide, Option<Ref<Item>>);

/// The pay by the orders of `period` with the costs of the employees who have them.
pub fn piece_work(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<PieceWork> {
    let mut pay = Pay {
        ctx,
        kinds: Kinds::load(ctx)?,
        orders: HashMap::new(),
        sums: BTreeMap::new(),
    };
    let mut costs = costs_of_month(ctx, org, period, &mut |posted| pay.add(&posted))?;

    let with_orders: BTreeSet<Id> = pay
        .sums
        .iter()
        .filter(|((_, _, product), sum)| product.is_some() && sum.is_positive())
        .map(|((employee, _, _), _)| *employee)
        .collect();
    costs.retain(|c| with_orders.contains(&c.employee.id()));
    let pay = pay
        .sums
        .into_iter()
        .filter(|((employee, _, _), _)| with_orders.contains(employee))
        .map(|((employee, place, product), amount)| PieceWorkPay {
            employee: Ref::new(employee),
            place,
            product,
            amount,
        })
        .collect();
    Ok(PieceWork { pay, costs })
}

/// The pay of the month being added up.
struct Pay<'a> {
    ctx: &'a dyn PostingReads,
    kinds: Kinds,
    orders: HashMap<Id, Works>,
    sums: BTreeMap<PayKey, Amount>,
}

impl Pay<'_> {
    fn add(&mut self, posted: &PostedPay<'_>) -> Result<()> {
        let kind = match posted.row {
            Some(row) => self.kinds.of_row(row)?,
            None => None,
        };
        let method = kind.map(|k| k.method);
        if method == Some(Method::Topup) {
            return Ok(());
        }

        // The monthly payroll accrues the orders of the first half again and takes the accrual of
        // the first half off in one sum, so only its rows say what the pay is for.
        let monthly = posted.document.is_none_or(|d| d.doc_type != ADVANCE_DOC);
        let order = match posted.row {
            Some(row) if monthly && method == Some(Method::PieceWork) => {
                row.read(AccrualLine::F.source_doc.any())?
            }
            _ => None,
        };
        let works = match order {
            Some(order) => self.works(&order.id())?,
            None => vec![(None, posted.amount)],
        };

        let place = place_of(posted.side);
        let weights: Vec<_> = works.iter().map(|(_, a)| a.decimal()).collect();
        let parts = Amount::allocate(posted.amount, &weights)
            .map_err(|e| Error::internal(e.to_string()))?;
        for ((product, _), part) in works.into_iter().zip(parts) {
            *self
                .sums
                .entry((posted.employee, place.clone(), product))
                .or_default() += part;
        }
        Ok(())
    }

    /// The works of an order; the whole order without a product when it has no paid work.
    fn works(&mut self, order: &Id) -> Result<Works> {
        if let Some(works) = self.orders.get(order) {
            return Ok(works.clone());
        }
        let mut works = Works::new();
        if let Some(doc) = self.ctx.document_opt(order)?
            && doc.doc_type == PIECE_WORK_ORDER
        {
            for row in doc.table(WORKS)? {
                if row.amount.is_positive() {
                    works.push((row.product, row.amount));
                }
            }
        }
        if works.is_empty() {
            works.push((None, Amount::from_int(1)));
        }
        self.orders.insert(*order, works.clone());
        Ok(works)
    }
}
