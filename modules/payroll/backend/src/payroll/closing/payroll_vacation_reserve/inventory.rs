//! The table of the inventory of the provision on 31.12: the act of the
//! inventory, a row per employee with the numbers the need is computed from.

use super::*;
use module_sdk_ledger::kernel::trace::Unit;

/// Code of the table of the inventory (`Diagnostic::table`, the act of the inventory).
pub const INVENTORY_TABLE: &str = "vacation_reserve_inventory";

/// One employee of the inventory of 31.12.
pub(super) struct InventoryRow<'a> {
    pub(super) employee: &'a Employee,
    pub(super) account: &'a str,
    pub(super) rights: &'a VacationRights,
    pub(super) daily: &'a ReserveDaily,
    pub(super) days: i64,
    pub(super) esv_rate: module_sdk_ledger::kernel::Percent,
    pub(super) sum: ReserveSum,
    pub(super) before_start: Option<&'a BeforeStart>,
}

/// The table of the reserve inventory on 31.12 has a row per employee with the numbers the need is
/// computed from: the unused days of the annual vacations (main and additional) and of the
/// additional one for employees with children, with the working years they are left from; the
/// unrounded daily average of Порядок № 100 with its base period, earnings and days; and the
/// vacation pay, the ESV and the need rounded once (Положення № 879 розд. III п. 8.2: «за
/// розрахунком, який базується на кількості днів невикористаної працівниками підприємства щорічної
/// відпустки та середньоденній оплаті праці», п. 8.6: «разом із відповідними розрахунками, а також
/// відповідні суми за даними бухгалтерського обліку»). The rows are the very values the step posts:
/// the totals of the table are the need, and the comparison with 471 is the correction.
pub(super) struct InventoryTable {
    pub(super) table: DiagnosticTable,
    pub(super) days: i64,
    pub(super) annual: FractionalDays,
    pub(super) additional: FractionalDays,
    pub(super) children: FractionalDays,
    pub(super) pay: Amount,
    pub(super) esv: Amount,
}

pub(super) fn cell(v: module_sdk_ledger::kernel::trace::Value) -> Option<String> {
    Some(v.to_string())
}

pub(super) fn days_cell(d: Decimal) -> Option<String> {
    Some(d.normalize().to_string())
}

/// The working years the days are left from: «16.11.2025–15.11.2026: 20».
fn years_left(rights: &VacationRights) -> Vec<String> {
    let mut left = vec![FractionalDays::default(); rights.work_years.len()];
    for kind in INVENTORIED_KINDS {
        let of_kind: Vec<FractionalDays> = rights
            .work_years
            .iter()
            .map(|y| {
                y.kinds
                    .iter()
                    .filter(|k| k.kind == *kind)
                    .map(|k| k.balance)
                    .sum()
            })
            .collect();
        for (sum, days) in left.iter_mut().zip(oldest_used_first(&of_kind)) {
            *sum += days;
        }
    }
    rights
        .work_years
        .iter()
        .zip(left)
        .filter(|(_, days)| !days.is_zero())
        .map(|(y, days)| {
            format!(
                "{}–{}: {}",
                module_sdk_ledger::kernel::format_date_ua(y.from),
                module_sdk_ledger::kernel::format_date_ua(y.to),
                days.decimal().normalize()
            )
        })
        .collect()
}

/// The days left of each year, the oldest first, when the years of `balances` cover one another:
/// more days used than a year has (the use before the start of accounting is entered as one row)
/// are taken from the oldest years with a balance, in the order the program writes vacations off.
/// The result adds up to the balance of all the years.
fn oldest_used_first(balances: &[FractionalDays]) -> Vec<FractionalDays> {
    let mut over: FractionalDays = balances.iter().map(|b| (-*b).positive_part()).sum();
    balances
        .iter()
        .map(|b| {
            let days = b.positive_part();
            let taken = days.min_of(over);
            over -= taken;
            days - taken
        })
        .collect()
}

impl InventoryTable {
    pub(super) fn new(on: NaiveDate) -> Self {
        let table = DiagnosticTable::new(
            INVENTORY_TABLE,
            format!(
                "Розрахунок забезпечення виплат відпусток на {}",
                module_sdk_ledger::kernel::format_date_ua(on)
            ),
        )
        .column("employee", "Працівник", Unit::Text)
        .column("tabNumber", "Табельний номер", Unit::Text)
        .column("account", "Рахунок витрат", Unit::Text)
        .column(
            "annual",
            "Невикористані дні щорічної основної відпустки",
            Unit::Days,
        )
        .column(
            "additional",
            "Невикористані дні щорічних додаткових відпусток",
            Unit::Days,
        )
        .column(
            "children",
            "Невикористані дні додаткової відпустки працівникам з дітьми (ст. 19)",
            Unit::Days,
        )
        .column("days", "Разом днів", Unit::Days)
        .column("years", "Робочі роки (залишок днів)", Unit::Text)
        .column("period", "Розрахунковий період", Unit::Text)
        .column("earnings", "Заробіток за розрахунковий період", Unit::Money)
        .column(
            "calendarDays",
            "Календарні дні періоду (без святкових)",
            Unit::Days,
        )
        .column("daily", "Середньоденна заробітна плата", Unit::MoneyExact)
        .column("pay", "Оплата невикористаних днів", Unit::Money)
        .column("esvRate", "Ставка ЄСВ", Unit::Rate)
        .column("esv", "ЄСВ", Unit::Money)
        .column("need", "Забезпечення з ЄСВ", Unit::Money)
        .column("note", "Примітка", Unit::Text);
        InventoryTable {
            table,
            days: 0,
            annual: Default::default(),
            additional: Default::default(),
            children: Default::default(),
            pay: Amount::ZERO,
            esv: Amount::ZERO,
        }
    }

    pub(super) fn push(&mut self, r: InventoryRow<'_>) {
        use module_sdk_ledger::kernel::trace::Value;
        let kind = |k: &str| {
            r.rights
                .total(k)
                // saturate: a kind of vacation the employee has no right to has no balance: 0 days in the inventory
                .map_or(Decimal::ZERO, |t| t.balance.positive_part().decimal())
        };
        let (annual, additional, children) = (kind("ANNUAL"), kind("ADDITIONAL"), kind("CHILDREN"));
        let years = years_left(r.rights);
        // The vacation pay of the days is rounded to the kopeck, and the ESV is the rest of the
        // need, which is rounded once: need = round(daily × days × (1 + rate)).
        let (pay, esv, need) = (r.sum.pay, r.sum.esv, r.sum.total());
        let a = &r.daily.average;
        // The months the estimate takes and those it lacks.
        let estimate = match &r.daily.estimate {
            None => None,
            Some((missing, known)) => {
                let mut lacking: Vec<Period> = missing
                    .unknown
                    .iter()
                    .chain(&missing.not_accrued)
                    .copied()
                    .collect();
                lacking.sort();
                lacking.dedup();
                Some(format!(
                    "Оцінка за неповними даними: взято {}, без даних {}",
                    if known.is_empty() {
                        "оклад".to_string()
                    } else {
                        months_span(known)
                    },
                    months_span(&lacking)
                ))
            }
        };
        let notes: Vec<String> = estimate
            .into_iter()
            .chain(r.before_start.map(BeforeStart::note))
            .collect();
        let note = (!notes.is_empty()).then(|| notes.join(". "));
        let period = match a.from {
            Some(from) => format!(
                "{}–{}",
                module_sdk_ledger::kernel::format_date_ua(from),
                module_sdk_ledger::kernel::format_date_ua(a.to)
            ),
            None => "за окладом (заробітку в розрахунковому періоді немає)".to_string(),
        };
        self.table.row(vec![
            Some(r.employee.name.clone()),
            Some(r.employee.code.clone()),
            Some(r.account.to_string()),
            days_cell(annual),
            days_cell(additional),
            days_cell(children),
            cell(Value::of(Unit::Days, Decimal::from(r.days))),
            Some(years.join("; ")),
            Some(period),
            cell(Value::money(r.daily.earnings)),
            cell(Value::of(Unit::Days, Decimal::from(r.daily.days))),
            cell(Value::money_exact(r.daily.daily.decimal())),
            cell(Value::money(pay)),
            cell(Value::rate(r.esv_rate.fraction())),
            cell(Value::money(esv)),
            cell(Value::money(need)),
            note,
        ]);
        self.days += r.days;
        self.annual += FractionalDays::new(annual);
        self.additional += FractionalDays::new(additional);
        self.children += FractionalDays::new(children);
        self.pay += pay;
        self.esv += esv;
    }

    /// The table with its totals: the need, and in the label the balance of 471 and the
    /// correction.
    pub(super) fn finish(mut self, need: Amount, balance: Amount, diff: Amount) -> DiagnosticTable {
        use module_sdk_ledger::kernel::trace::Value;
        self.table.total("employee", "Разом");
        self.table
            .total("annual", self.annual.decimal().normalize().to_string());
        self.table.total(
            "additional",
            self.additional.decimal().normalize().to_string(),
        );
        self.table
            .total("children", self.children.decimal().normalize().to_string());
        self.table.total(
            "days",
            Value::of(Unit::Days, Decimal::from(self.days)).to_string(),
        );
        self.table.total("pay", Value::money(self.pay).to_string());
        self.table.total("esv", Value::money(self.esv).to_string());
        self.table.total("need", Value::money(need).to_string());
        self.table.label = format!(
            "{}: потрібно {} грн, за даними обліку (471) {} грн, {} {} грн",
            self.table.label,
            module_sdk_ledger::kernel::format_amount_ua(need),
            module_sdk_ledger::kernel::format_amount_ua(balance),
            if diff.is_negative() {
                "сторно надлишку"
            } else {
                "донарахування"
            },
            module_sdk_ledger::kernel::format_amount_ua(diff.abs())
        );
        self.table
    }
}
