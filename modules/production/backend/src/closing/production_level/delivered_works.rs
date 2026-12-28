//! Whose work a division handed over: the works and services of a product whose costs are kept by
//! several cost objects (contracts, orders). The cost of the work handed over is the costs of its
//! own object; the costs of a contract without its revenue stay in progress (НП(С)БО 16 п. 7, 11;
//! НП(С)БО 15 п. 10, 11).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::UnassignedCosts;
use module_sdk_ledger::prelude::*;

use super::actual_cost::{ByArticle, ProductCost};
use super::cost_objects::ObjectCosts;
use super::division::Division;
use crate::closing::money;
use crate::documents::production_output::SERVICES;
use crate::queries::month_data::OutputRec;
use crate::registers::ReleaseKind;
use crate::rules::notices::ProductionNotice;

impl Division<'_> {
    /// Leaves in progress the costs of the objects that no report of the month handed over. Returns
    /// whether the product can be closed: with costs of several objects, a work handed over without
    /// its object stops the closing, because its cost is not known.
    pub(super) fn keep_undelivered(
        &self,
        ctx: &ReadCtx<'_>,
        objects: &mut ObjectCosts,
        cost: &mut ProductCost,
        out: &mut StepOutcome,
    ) -> Result<bool> {
        let costs = objects.of_product(self.d, &cost.id);
        let works: Vec<&OutputRec> = (self.data.outputs_of(self.d))
            .filter(|o| o.item == cost.id && o.kind == ReleaseKind::Service)
            .collect();
        let delivered: BTreeSet<Id> = works.iter().filter_map(|work| work.object).collect();
        let unnamed: BTreeSet<Id> = (works.iter())
            .filter(|work| work.object.is_none())
            .map(|work| work.doc)
            .collect();

        let mut undelivered = costs.clone();
        undelivered.retain(|object, _| !delivered.contains(object));
        if !unnamed.is_empty() {
            // One object is the work itself, whoever names it.
            if costs.len() < 2 || undelivered.is_empty() {
                return Ok(true);
            }
            for doc in unnamed {
                let missing = self.object_missing(ctx, cost, doc, &costs)?;
                out.diagnostics.push(missing);
            }
            return Ok(false);
        }

        let mut held: BTreeSet<Option<Id>> = undelivered.keys().copied().map(Some).collect();
        for in_progress in undelivered.values() {
            cost.leave_in_progress(in_progress);
        }
        if costs.len() > 1 && self.unassigned_stay(ctx, objects, cost, out)? {
            held.insert(None);
        }
        objects.hold(self.d, &cost.id, held);
        Ok(true)
    }

    /// The costs of the product without an object, when several objects have costs of it: the
    /// accounting policy writes them off with the work handed over or keeps them in progress.
    /// Returns whether they stay.
    fn unassigned_stay(
        &self,
        ctx: &ReadCtx<'_>,
        objects: &ObjectCosts,
        cost: &mut ProductCost,
        out: &mut StepOutcome,
    ) -> Result<bool> {
        let unassigned = objects.without_object(self.d, &cost.id);
        let amount: Amount = unassigned.values().copied().sum();
        if !amount.is_positive() {
            return Ok(false);
        }

        let stay = match ctx.app().port::<dyn UnassignedCosts>() {
            Some(policy) => {
                policy.stay_in_progress(ctx, &self.data.org, self.data.period.last_day())?
            }
            None => false,
        };
        let done = if stay {
            cost.leave_in_progress(&unassigned);
            "лишилися на рахунку 23 без об'єкта витрат"
        } else {
            "списано на 903 без об'єкта витрат разом зі зданою роботою"
        };
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ProductionNotice::CostsWithoutObject,
            format!(
                "{}: у «{}» витрати кількох об'єктів витрат, а {} проведено без об'єкта — {done}",
                self.name(),
                cost.name,
                money(amount)
            ),
        ))
        .cause("Програма не знає, котрому об'єкту належать ці витрати, тож собівартість кожного визначено без них (НП(С)БО 16 п. 11)"));
        Ok(stay)
    }

    /// The error of a report that does not name the object of its work.
    fn object_missing(
        &self,
        ctx: &ReadCtx<'_>,
        cost: &ProductCost,
        doc: Id,
        costs: &BTreeMap<Id, ByArticle>,
    ) -> Result<Diagnostic> {
        let report = ctx.document(&doc)?;
        let rows: Vec<String> = (report.table(SERVICES)?.iter().enumerate())
            .filter(|(_, row)| row.item.to_string() == cost.id && row.cost_object.is_none())
            .map(|(i, _)| (i + 1).to_string())
            .collect();
        let names = ctx.names();
        let by_object: Vec<String> = (costs.iter())
            .map(|(object, by_article)| {
                let total: Amount = by_article.values().copied().sum();
                format!("«{}» — {}", names.get(&object.to_string()), money(total))
            })
            .collect();
        let row = if rows.len() == 1 {
            "рядок"
        } else {
            "рядки"
        };

        Ok(Diagnostic::from(Notice::new(
            ProductionNotice::WorkObjectMissing,
            format!(
                "{}: «{}» має витрати за кількома об'єктами витрат ({}), а «Звіт виробництва» {} від {}, {row} {} таблиці «Роботи, послуги», не називає, роботу за яким об'єктом здано",
                self.name(),
                cost.name,
                by_object.join(", "),
                report.number,
                module_sdk_ledger::kernel::format_date_ua(report.date),
                rows.join(", "),
            ),
        ))
        .cause("Собівартість зданої роботи — витрати її об'єкта (НП(С)БО 16 п. 7, 11). Витрати договору, роботу за яким не здано, лишаються незавершеним виробництвом")
        .link(Link::Document { id: doc }))
    }
}
