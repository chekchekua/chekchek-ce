//! «Стан розрахунків з контрагентами» (`trade.settlements`) with aging of debts.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::report::{Params, params_object};
use module_sdk_ledger::typed::{ColumnValue, Ref, ReportRow, ReportRowValues, ReportTotals};

use super::RECONCILIATION_ACT;
use crate::documents::common::Side;
use crate::domain::aging::{Bucket, bucket, buckets};
use crate::model::settings::AGING_INTERVALS_DAYS;
use crate::queries::settlement_debts::{ContractDebt, contract_debts, overdue_over};

/// Report code.
pub const SETTLEMENTS: &str = "trade.settlements";

/// The parameter «Лише договори з простроченням понад перший інтервал»: keeps only the contracts
/// with a debt overdue beyond the first interval of `trade.aging_intervals_days`, the debts that
/// the signals «Прострочена заборгованість покупців / постачальникам» count.
pub const OVERDUE_BEYOND_FIRST: &str = "overdueBeyondFirst";

pub struct SettlementsReport;

/// The fixed columns of a row: a side, a counterparty or a contract and its debt and advances;
/// the aging columns follow ([`term_columns`]).
#[derive(ReportRow, Debug, Default, Clone)]
struct SettlementsRow {
    #[column(label = "Контрагент / договір")]
    name: String,
    #[column(label = "Заборгованість")]
    debt: Option<Amount>,
    #[column(label = "Аванси")]
    advance: Option<Amount>,
}

/// The totals of the fixed columns (zeros kept).
#[derive(ReportTotals, Debug, Default, Clone)]
#[totals(of = SettlementsRow)]
struct SettlementsTotals {
    debt: Option<Amount>,
    advance: Option<Amount>,
}

/// The aging columns: one per bucket ([`buckets`] of the setting `trade.aging_intervals_days`),
/// the key and the label of the bucket.
fn bucket_columns(buckets: &[Bucket]) -> impl Iterator<Item = (ColumnKey<Amount>, &str)> {
    buckets
        .iter()
        .map(|b| (ColumnKey::dynamic(b.key.clone()), b.label.as_str()))
}

/// The column of the opening debts whose term nobody entered. It is on the report only when there is
/// such a debt.
const UNDATED: (&str, &str) = ("noDueDate", "Строк не вказано");

/// The columns of the debt by its term: the aging columns and, with `undated`, the one of the debts
/// without a term.
fn term_columns(buckets: &[Bucket], undated: bool) -> Vec<(ColumnKey<Amount>, &str)> {
    let mut out: Vec<_> = bucket_columns(buckets).collect();
    if undated {
        out.push((ColumnKey::dynamic(UNDATED.0.to_string()), UNDATED.1));
    }
    out
}

/// A turnover cell: a zero is blank.
fn flow(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

#[derive(Default)]
struct Totals {
    debt: Amount,
    advance: Amount,
    buckets: BTreeMap<String, Amount>,
}

impl Totals {
    /// The totals of one contract on `on`, its portions by the aging buckets.
    fn of(d: &ContractDebt, aging: &[Bucket], on: Date) -> Self {
        let mut totals = Totals {
            debt: d.debt,
            advance: d.advance,
            ..Totals::default()
        };
        for portion in &d.portions {
            let column = if portion.undated {
                UNDATED.0
            } else {
                bucket(aging, on, portion.due)
            };
            *totals
                .buckets
                .entry(column.to_string())
                .or_insert(Amount::ZERO) += portion.amount;
        }
        totals
    }

    fn add(&mut self, other: &Totals) {
        self.debt += other.debt;
        self.advance += other.advance;
        for (k, v) in &other.buckets {
            *self.buckets.entry(k.clone()).or_insert(Amount::ZERO) += *v;
        }
    }

    /// A totals row named `name` at level `level` (zeros blank).
    fn row(&self, level: u32, name: String) -> ReportRow {
        let mut row = ReportRow::of(
            level,
            &SettlementsRow {
                name,
                debt: flow(self.debt),
                advance: flow(self.advance),
            },
        );
        for (k, v) in &self.buckets {
            row = row.put(&ColumnKey::<Amount>::dynamic(k.clone()), v);
        }
        row
    }

    /// The report totals: every column, zeros kept (a bucket with no debt shows zero).
    fn put(&self, columns: &[(ColumnKey<Amount>, &str)], result: &mut ReportResult) {
        result.set_totals(&SettlementsTotals {
            debt: Some(self.debt),
            advance: Some(self.advance),
        });
        for (col, _) in columns {
            // A bucket the debt has no portion in: zero
            // saturate: a bucket the debt has no portion in: zero (the comment above).
            let v = self.buckets.get(col.key()).copied().unwrap_or(Amount::ZERO);
            result.totals.insert(col.key().to_string(), v.cell());
        }
    }
}

fn act_drill(org: &Id, on: Date, cp: &str, contract: Option<&str>) -> Drill {
    let from = module_sdk_ledger::kernel::dates::first_day_of_year(on);
    let mut params = json!({"org": org, "from": from, "to": on, "counterparty": cp});
    if let Some(c) = contract {
        params["contract"] = json!(c);
    }
    Drill::report(RECONCILIATION_ACT, params)
}

impl Report for SettlementsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(SETTLEMENTS, "Стан розрахунків з контрагентами")
            .keywords(&[
                "борг контрагента",
                "борги покупців",
                "борги постачальникам",
                "заборгованість покупців",
                "дебіторська заборгованість",
                "кредиторська заборгованість",
                "винні",
            ])
            .params(vec![
                FieldMeta::reference("org", "Організація", "organization").required(),
                FieldMeta::date("date", "На дату").required(),
                FieldMeta::enumeration(
                    "side",
                    "Розрахунки",
                    &[
                        ("CUSTOMER", "З покупцями"),
                        ("SUPPLIER", "З постачальниками"),
                    ],
                ),
                FieldMeta::reference("counterparty", "Контрагент", "counterparty"),
                FieldMeta::boolean(
                    OVERDUE_BEYOND_FIRST,
                    "Лише договори з простроченням понад перший інтервал",
                ),
            ])
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = params_object(params)?;
        let org = Params(&p).org()?;
        let on = p.get_date("date")?.unwrap_or_else(|| ctx.today());
        let side_filter = match p.opt_text_of("side", "Розрахунки")? {
            None => None,
            Some(s) => Some(
                Side::parse(&s).ok_or_else(|| Error::field("side", "Невідомий вид розрахунків"))?,
            ),
        };
        let overdue_only = p.flag_of(
            OVERDUE_BEYOND_FIRST,
            "Лише договори з простроченням понад перший інтервал",
        )?;
        let names = ctx.names();
        let intervals = AGING_INTERVALS_DAYS.get(ctx)?;
        let aging = buckets(&intervals);
        // The first interval is the threshold of the filter and of the overdue debt signals.
        // saturate: with no intervals chosen, the threshold is zero days
        let first = intervals.first().map_or(0, |d| d.get());
        let mut debts = contract_debts(
            ctx,
            &org,
            on,
            side_filter,
            p.get_id("counterparty")?.map(Ref::new),
        )?;
        if overdue_only {
            // The filter of the signals: the contracts with a debt overdue beyond the first
            // interval.
            debts.retain(|d| overdue_over(d, on, first).next().is_some());
        }
        let undated = debts.iter().flat_map(|d| &d.portions).any(|p| p.undated);
        let terms = term_columns(&aging, undated);

        let mut columns = SettlementsRow::columns();
        columns.extend(terms.iter().map(|(col, label)| col.column(label)));
        let subtitle = if overdue_only {
            format!(
                "на {}; лише прострочене понад {}",
                module_sdk_ledger::kernel::format_date_ua(on),
                module_sdk_ledger::kernel::words::counted(first, ["день", "дні", "днів"])
            )
        } else {
            format!("на {}", module_sdk_ledger::kernel::format_date_ua(on))
        };
        let mut result = ReportResult::new("Стан розрахунків з контрагентами", subtitle, columns);

        let mut sides: BTreeMap<Side, Counterparties> = BTreeMap::new();
        for d in debts {
            sides
                .entry(d.side)
                .or_default()
                // saturate: a debt without a counterparty groups under the blank key
                .entry(d.counterparty.map(|c| c.to_string()).unwrap_or_default())
                .or_default()
                .push(ContractTotals {
                    contract: d.contract.map(|c| c.to_string()),
                    totals: Totals::of(&d, &aging, on),
                });
        }

        let mut totals: BTreeMap<Side, Totals> = BTreeMap::new();
        for (side, label) in [
            (Side::Customer, "Розрахунки з покупцями"),
            (Side::Supplier, "Розрахунки з постачальниками"),
        ] {
            let Some(counterparties) = sides.get(&side) else {
                continue;
            };
            let (row, total) = side_row(&names, &org, on, &terms, label, counterparties);
            result.rows.push(row);
            totals.insert(side, total);
        }
        // saturate: a side with no debts has an empty total
        let customer = totals.remove(&Side::Customer).unwrap_or_default();
        // saturate: a side with no debts has an empty total
        let supplier = totals.remove(&Side::Supplier).unwrap_or_default();
        match side_filter {
            Some(Side::Customer) => customer.put(&terms, &mut result),
            Some(Side::Supplier) => supplier.put(&terms, &mut result),
            None => {}
        }
        result.totals.put("receivable", customer.debt);
        result.totals.put("advancesReceived", customer.advance);
        result.totals.put("payable", supplier.debt);
        result.totals.put("advancesIssued", supplier.advance);
        Ok(result)
    }
}

/// The contracts of one counterparty with their totals, by counterparty.
type Counterparties = BTreeMap<String, Vec<ContractTotals>>;

/// The totals of one contract; none is the settlements without a contract.
struct ContractTotals {
    contract: Option<String>,
    totals: Totals,
}

/// The rows of one side: its total over the counterparties by name, and their contracts.
fn side_row(
    names: &module_sdk_ledger::Names<'_>,
    org: &Id,
    on: Date,
    terms: &[(ColumnKey<Amount>, &str)],
    label: &str,
    counterparties: &Counterparties,
) -> (ReportRow, Totals) {
    let f = SettlementsRow::F;
    // Every column of a contract row drills down into the reconciliation act.
    let drilled: Vec<&str> = [f.name.name(), f.debt.name(), f.advance.name()]
        .into_iter()
        .chain(terms.iter().map(|(col, _)| col.key()))
        .collect();
    let mut side_total = Totals::default();
    let mut rows: Vec<(String, ReportRow)> = Vec::new();
    for (cp, contracts) in counterparties {
        let mut total = Totals::default();
        let mut children = Vec::new();
        for ContractTotals { contract, totals } in contracts {
            total.add(totals);
            let label = match contract {
                Some(c) => names.get(c),
                None => "Без договору".to_string(),
            };
            let drill = act_drill(org, on, cp, contract.as_deref());
            children.push(totals.row(2, label).drill_cells(&drilled, &drill));
        }
        side_total.add(&total);

        let name = names.get(cp);
        let mut row = total
            .row(1, name.clone())
            .style(RowStyle::Group)
            .drill(f.name.name(), act_drill(org, on, cp, None));
        row.children = children;
        rows.push((name, row));
    }
    rows.sort_by_cached_key(|(name, _)| module_sdk_ledger::catalog::uk_sort_key(name));

    let mut row = side_total.row(0, label.to_string()).style(RowStyle::Group);
    row.children = rows.into_iter().map(|(_, r)| r).collect();
    (row, side_total)
}
