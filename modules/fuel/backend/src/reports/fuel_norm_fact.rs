//! «Витрата палива: норма і факт» (`fuel.norm_fact`): by vehicle or by driver, with the cost
//! written off and the deviation from the norm; the drill-down opens the journal of waybills.

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::Vehicle;
use module_sdk_ledger::kernel::{Exact, Percent, Rounding};
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::people::EMPLOYED_ON;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::params::read;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::typed::{
    FieldEnum, FieldSet, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, TypedRow,
};
use rust_decimal_macros::dec;

use super::fuel_waybill_journal::{self as journal, flow};
use super::{PostedWaybill, name_of, qty, waybills};
use crate::documents::waybill;
use crate::domain::norms::{Km, Tkm};
use crate::model::driver::driver_name;

/// How the rows are grouped (`groupBy`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GroupBy {
    #[default]
    #[value(code = "VEHICLE", label = "За транспортними засобами")]
    Vehicle,
    #[value(code = "DRIVER", label = "За водіями")]
    Driver,
}

/// The parameters: the period, the grouping, a vehicle and a driver.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct NormFactParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Групувати", default_value(json!(GroupBy::Vehicle.code())))]
    pub group_by: Option<GroupBy>,
    #[field(label = "Транспортний засіб")]
    pub vehicle: Option<Ref<Vehicle>>,
    #[field(
        label = "Водій",
        choice(EMPLOYED_ON.by_field(PeriodParams::F.to.name()).soft())
    )]
    pub driver: Option<Ref<Employee>>,
}

/// A row of the report after the column of the group (a vehicle or a driver).
#[derive(TypedReportRow, Debug, Clone, PartialEq)]
pub struct NormFactRow {
    #[column(label = "Пробіг, км")]
    pub km: Km,
    #[column(label = "Ткм")]
    pub tkm: Tkm,
    #[column(label = "За нормою, л")]
    pub norm_qty: Option<Qty>,
    #[column(label = "Фактично, л")]
    pub actual_qty: Option<Qty>,
    #[column(label = "Перевитрата, л")]
    pub over_norm_qty: Option<Qty>,
    #[column(label = "Економія, л")]
    pub economy_qty: Option<Qty>,
    /// (actual − norm) / norm, %, to 0,01.
    #[column(label = "Відхилення, %")]
    pub deviation_pct: Percent,
    #[column(label = "Списано, грн")]
    pub actual_amount: Option<Amount>,
    #[column(label = "Понад норму, грн")]
    pub over_norm_amount: Option<Amount>,
}

/// Totals of a group of waybills.
#[derive(Debug, Default, Clone)]
struct Sums {
    km: Km,
    tkm: Tkm,
    norm: Qty,
    actual: Qty,
    over: Qty,
    economy: Qty,
    amount: Amount,
    over_amount: Amount,
}

impl Sums {
    fn add(&mut self, ctx: &ReadCtx<'_>, w: &PostedWaybill) -> Result<()> {
        let h = &w.header;
        // saturate: a blank mileage counts as none
        self.km += h.mileage.unwrap_or_default().normalized();
        // saturate: blank transport work counts as none
        self.tkm += h.tkm.unwrap_or_default().normalized();
        self.norm += qty(h.norm_qty);
        self.actual += qty(h.actual_qty);
        self.over += qty(h.over_norm_qty);
        self.economy += qty(h.economy_qty);
        let a = waybill::amounts(ctx, &w.doc)?;
        self.amount += a.total();
        self.over_amount += a.over;
        Ok(())
    }

    /// Adds the sums of a group to the grand total.
    fn add_group(&mut self, s: &Sums) {
        self.km += s.km;
        self.norm += s.norm;
        self.actual += s.actual;
        self.over += s.over;
        self.economy += s.economy;
        self.amount += s.amount;
        self.over_amount += s.over_amount;
    }

    /// The deviation of the actual consumption from the norm in %, to 0,01 (zero without a norm),
    /// rounded by the rule of the program, half away from zero
    /// (`module_sdk_ledger::kernel::Rounding`; the hundredths of `Rounding::Kopeck`): 0,025 % →
    /// 0,03 % (scenario
    /// `fuel/norm-fact-deviation-rounding-half-away`).
    fn deviation(&self) -> Percent {
        let Some(ratio) = Exact::from(self.actual - self.norm).checked_div(Exact::from(self.norm))
        else {
            return Percent::ZERO;
        };
        if !self.norm.is_positive() {
            return Percent::ZERO;
        }
        let percent = ratio * Exact::new(dec!(100));
        Percent::new(Rounding::Kopeck.apply(percent.decimal()).normalize())
    }
}

/// A flow cell of an amount: zero is left blank.
fn flow_amount(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

/// «Витрата палива: норма і факт».
pub struct NormFact;

impl Report for NormFact {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("fuel.norm_fact", "Витрата палива: норма і факт")
            .params(NormFactParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: NormFactParams = read(params)?;
        let (from, to) = p.period.range()?;
        let org = p.period.org();
        let docs = waybills(ctx, org, (from, to), p.vehicle, p.driver)?;
        // saturate: a blank grouping means the default of the field
        let by = p.group_by.unwrap_or_default();
        let pf = NormFactParams::F;
        // The column of the group is keyed as the parameter it filters by (the drill-down).
        let (key, label, subtitle) = match by {
            GroupBy::Driver => (
                ColumnKey::<String>::flow(pf.driver.name()),
                "Водій",
                "за водіями",
            ),
            GroupBy::Vehicle => (
                ColumnKey::<String>::flow(pf.vehicle.name()),
                "Транспортний засіб",
                "за транспортними засобами",
            ),
        };
        let mut columns = vec![key.column(label)];
        columns.extend(NormFactRow::columns());
        let mut r = ReportResult::new(
            "Витрата палива: норма і факт",
            format!("{}, {subtitle}", period_subtitle(from, to)),
            columns,
        );
        let mut groups: BTreeMap<(String, Option<Id>), (String, Sums)> = BTreeMap::new();
        for w in &docs {
            let (id, name) = match by {
                // Without an id: the waybills of the entrepreneur who drives himself.
                GroupBy::Driver => (
                    w.header.driver.map(|d| d.id()),
                    driver_name(ctx, &org, w.header.driver)?,
                ),
                GroupBy::Vehicle => {
                    let id = w.header.vehicle.map(|v| v.id());
                    (id, name_of(ctx, id)?)
                }
            };

            let sort_key = module_sdk_ledger::catalog::uk_sort_key(&name);
            let (_, sums) = groups
                .entry((sort_key, id))
                .or_insert_with(|| (name, Sums::default()));
            sums.add(ctx, w)?;
        }
        let f = NormFactRow::F;
        let mut total = Sums::default();
        for ((_, id), (name, s)) in groups {
            let line = NormFactRow {
                km: s.km.normalized(),
                tkm: s.tkm.normalized(),
                norm_qty: flow(s.norm),
                actual_qty: flow(s.actual),
                over_norm_qty: flow(s.over),
                economy_qty: flow(s.economy),
                deviation_pct: s.deviation(),
                actual_amount: flow_amount(s.amount),
                over_norm_amount: flow_amount(s.over_amount),
            };
            let mut row = ReportRow::new(0).put(&key, &name);
            row.cells.extend(line.cells());
            // The journal filters by an employee record, so the group of the entrepreneur has no
            // drill-down.
            if let Some(id) = id {
                let mut filter = Row::new();
                filter.insert(key.key().to_string(), Value::String(id.to_string()));
                let drill = Drill::report(
                    journal::CODE,
                    module_sdk_ledger::report::std_params(&org, from, to, Value::Object(filter)),
                );
                row = row.drill_cells(
                    &[key.key(), f.actual_qty.name(), f.actual_amount.name()],
                    &drill,
                );
            }
            r.rows.push(row);
            total.add_group(&s);
        }
        r.totals.write(f.km, total.km.normalized());
        r.totals.write(f.norm_qty, total.norm);
        r.totals.write(f.actual_qty, total.actual);
        r.totals.write(f.over_norm_qty, total.over);
        r.totals.write(f.economy_qty, total.economy);
        r.totals.write(f.deviation_pct, total.deviation());
        r.totals.write(f.actual_amount, total.amount);
        r.totals.write(f.over_norm_amount, total.over_amount);
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (40,01 − 40) / 40 × 100 = 0,025 % → 0,03 %: half away from zero, not to the even (0,02).
    #[test]
    fn the_deviation_rounds_half_away_from_zero() {
        let s = Sums {
            norm: "40".parse().unwrap(),
            actual: "40.01".parse().unwrap(),
            ..Default::default()
        };
        assert_eq!(s.deviation(), Percent::new(dec!(0.03)));
        assert_eq!(Sums::default().deviation(), Percent::ZERO);
    }
}
