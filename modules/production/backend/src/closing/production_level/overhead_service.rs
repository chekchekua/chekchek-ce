//! Step **B** for a division that serves workshops and makes no products itself (a design office, a
//! quality laboratory). Its overhead (91) goes to the products of the workshops: the variable part
//! between the workshops by their actual base, the fixed part by their base at the normal capacity,
//! and then inside each workshop by its own base and within its own load. Only the fixed overhead
//! the load of a workshop does not cover goes to the cost of sales (НП(С)БО 16 п. 16 абз. 3; Дт 23
//! [ЗВВ, workshop, product] Кт 91 [the serving division], Дт 901 (903) Кт 91).
//!
//! The division closes on a lower level than its workshops, so their products have the overhead
//! before the actual cost is counted.
//! The rule of the serving division is a reading of НП(С)БО 16 п. 16.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::cost_objects::ObjectCosts;
use super::division::Division;
use super::overhead::{OverheadTotals, product_share};
use crate::closing::Articles;
use crate::domain::calc::{
    Capacity, OverheadInput, OverheadLine, OverheadResult, Sub, WorkshopBase, allocate_overhead,
    split_between_workshops, sub_ref,
};
use crate::model::articles::Attrs;
use crate::model::divisions::{DivisionSettings, ServedWorkshop};
use crate::model::policy::FixedOverheadMethod;
use crate::registers::ServedShop;
use crate::rules::notices::ProductionNotice;

/// What the step knows of a served workshop.
struct Workshop {
    id: Sub,
    settings: DivisionSettings,
    /// Its own allocation base by products.
    bases: Vec<(Sub, Exact)>,
    actual: Capacity,
    /// Its weight between the workshops.
    base: WorkshopBase,
}

impl Division<'_> {
    pub(super) fn overhead_to_workshops(
        &mut self,
        ctx: &ReadCtx<'_>,
        articles: &Articles,
        attrs: &mut Attrs<'_, '_>,
        lines: &[OverheadLine],
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut workshops = Vec::new();
        for served in &self.s.serves {
            let workshop = self.workshop(ctx, served, attrs, out)?;
            if workshop.settings.closing_level <= self.s.closing_level {
                out.diagnostics.push(self.closed_too_late(&workshop));
                return Ok(());
            }
            workshops.push(workshop);
        }
        let bases: Vec<WorkshopBase> = workshops.iter().map(|w| w.base).collect();
        let Some(split) = split_between_workshops(lines, &bases)? else {
            return self.all_to_sales(ctx, articles, lines, out);
        };

        let chart = self.chart(ctx)?;
        let mut credits = Vec::new();
        let mut total = OverheadResult::default();
        for (workshop, part) in workshops.iter().zip(&split) {
            let result = allocate_overhead(&OverheadInput {
                lines: part,
                bases: &workshop.bases,
                actual_capacity: workshop.actual,
                normal_capacity: workshop.settings.normal_capacity,
                // The normative rate of a workshop covers its own fixed overhead only.
                method: FixedOverheadMethod::CapacityRatio,
                fixed_norm: None,
            })?;
            let shop = Division::new(self.data, &workshop.id, &workshop.settings);
            credits.extend(shop.overhead_debits(&chart, articles, &result)?);
            shop.missing_settings(&result, &OverheadTotals::of(part, &result), out);
            let served = sub_ref(&workshop.id)?;
            for share in &result.shares {
                let part = product_share(self.d, share, &workshop.bases)?;
                out.movements.movement(match served {
                    Some(shop) => part.with(&ServedShop(shop)),
                    None => part,
                });
            }
            total.shares.extend(result.shares);
            total.allocated.extend(result.allocated);
            total.unallocated.extend(result.unallocated);
        }
        for entry in self.credit91_by_rows(&chart, credits)? {
            out.movements.entry(entry);
        }
        self.record_overhead(lines, &total, out)?;
        out.diagnostics
            .push(self.overhead_allocated(Capacity::ZERO, &OverheadTotals::of(lines, &total)));
        Ok(())
    }

    /// Reads a workshop: its base and load as its own closing will see them. The direct costs
    /// without a product are allocated in memory only (step A of the workshop posts them on its
    /// level).
    fn workshop(
        &self,
        ctx: &ReadCtx<'_>,
        served: &ServedWorkshop,
        attrs: &mut Attrs<'_, '_>,
        out: &mut StepOutcome,
    ) -> Result<Workshop> {
        let id: Sub = Some(served.division.id().to_string());
        let settings = self.data.settings(&id)?;
        // The entries and the messages of the workshop belong to its own level.
        let mut own = StepOutcome::default();
        let mut shop = Division::new(self.data, &id, &settings);
        let mut objects = ObjectCosts::new(self.data);
        shop.above_norm_to_sales(ctx, &mut objects, &mut own)?;
        let development = objects.hold_development(self.data, &id);
        shop.step_a(ctx, attrs, &development, &mut own)?;
        let mut weight = Exact::ZERO;
        for product in shop.recipients() {
            weight += shop.overhead_weight(self.s.overhead_base, &product, attrs)?;
        }
        let bases = shop.overhead_bases(attrs, &mut own)?;
        let actual = shop.actual_capacity(&bases, attrs)?;
        let normal_capacity = settings.normal_capacity.filter(|c| c.is_positive());
        let base = WorkshopBase::new(
            weight,
            served.normal_base.map(Amount::exact),
            actual,
            normal_capacity,
        );
        if base.normal.is_zero() {
            out.diagnostics.push(self.no_normal_base(&settings));
        }
        Ok(Workshop {
            id,
            settings,
            bases,
            actual,
            base,
        })
    }

    /// No workshop has a base: the overhead goes to the cost of sales, as for a division without
    /// output.
    fn all_to_sales(
        &mut self,
        ctx: &ReadCtx<'_>,
        articles: &Articles,
        lines: &[OverheadLine],
        out: &mut StepOutcome,
    ) -> Result<()> {
        let result = allocate_overhead(&OverheadInput {
            lines,
            bases: &[],
            actual_capacity: Capacity::ZERO,
            normal_capacity: None,
            method: FixedOverheadMethod::CapacityRatio,
            fixed_norm: None,
        })?;
        let chart = self.chart(ctx)?;
        let credits = self.overhead_debits(&chart, articles, &result)?;
        for entry in self.credit91_by_rows(&chart, credits)? {
            out.movements.entry(entry);
        }
        self.record_overhead(lines, &result, out)?;
        out.diagnostics
            .push(self.no_base(&OverheadTotals::of(lines, &result))?);
        Ok(())
    }

    /// The workshop closes before the division that serves it: its products would miss the
    /// overhead.
    fn closed_too_late(&self, workshop: &Workshop) -> Diagnostic {
        Diagnostic::from(
            Notice::new(
                ProductionNotice::ServiceLevelOrder,
                format!(
                    "{}: рівень закриття {} не нижчий за рівень {} цеху «{}», який підрозділ обслуговує",
                    self.name(),
                    self.s.closing_level,
                    workshop.settings.closing_level,
                    workshop.settings.name
                ),
            )
            .cause("Витрати підрозділу мають потрапити на вироби цеху до того, як закриється сам цех"),
        )
    }

    /// The workshop stood idle and its base at the normal capacity is not set.
    fn no_normal_base(&self, workshop: &DivisionSettings) -> Diagnostic {
        Diagnostic::from(
            Notice::new(
                ProductionNotice::ServiceNormalBaseMissing,
                format!(
                    "{}: на цех «{}» витрат не розподілено — у місяці в нього немає бази розподілу",
                    self.name(),
                    workshop.name
                ),
            )
            .cause("Постійні витрати розподіляються за базою при нормальній потужності (НП(С)БО 16 п. 16); для цеху, який простояв місяць, програма її не знає, тож частку цього цеху несуть інші"),
        )
    }
}
