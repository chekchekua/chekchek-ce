//! Section 3, the figures of the enterprise by its КВЕД classes, and section XI, which recodes the
//! same classes by NACE 2.1–UA.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;

use super::{Node, S3_COLUMNS};
use super::{Value, apportion_int, cell, fmt0, fmt1, line, section, total_and_lines, units1};
use crate::queries::survey::compute::{Activity, Survey, ordered_kveds};
use crate::queries::survey::nace::{self, NaceTable, NaceTarget};
use crate::queries::survey::rounding;

/// The figures of columns 2–10 of section 3.
const FIGURES: [fn(&Activity) -> Amount; 9] = [
    |a| a.revenue,
    |a| a.own_use,
    |a| a.own_invest,
    |a| a.capex,
    |a| a.materials,
    |a| a.subcontract,
    |a| a.depreciation,
    |a| a.labor,
    |a| a.social,
];

/// Section 3 in the units of the form.
pub(super) struct Activities<'a> {
    s: &'a Survey,
    /// The classes in the order of the form.
    kveds: Vec<String>,
    /// The names of the classes.
    names: Vec<String>,
    /// Column 1 by class, and its total.
    persons: Vec<i64>,
    pub total_persons: i64,
    /// Columns 2–10: the total and its lines by class.
    figures: Vec<(i64, Vec<i64>)>,
    /// Columns 11–17, of the enterprise as a whole.
    stocks: [i64; 7],
}

impl<'a> Activities<'a> {
    pub fn of(s: &'a Survey) -> Activities<'a> {
        let kveds = ordered_kveds(s);
        let empty = Activity::default();
        let acts: Vec<&Activity> = kveds
            .iter()
            // saturate: a КВЕД with no figures in the year is an activity of zeros
            .map(|k| s.activities.get(k).unwrap_or(&empty))
            .collect();

        // «Усього по підприємству (рядок 300) (сума рядків за видами економічної діяльності)»
        let figures = FIGURES
            .iter()
            .map(|figure| {
                let parts: Vec<(String, Amount)> = kveds
                    .iter()
                    .zip(&acts)
                    .map(|(k, a)| (k.clone(), figure(a)))
                    .collect();
                total_and_lines("300", &parts, rounding::TENTHS)
            })
            .collect();

        let names = kveds
            .iter()
            .zip(&acts)
            .map(|(k, a)| {
                if a.name.is_empty() && *k == s.main_kved.0 {
                    s.main_kved.1.clone()
                } else {
                    a.name.clone()
                }
            })
            .collect();

        Activities {
            s,
            persons: persons_by_class(s, &acts),
            total_persons: s.workers.average.values().sum(),
            figures,
            names,
            stocks: [
                s.wip.0,
                s.wip.1,
                s.finished.0,
                s.finished.1,
                s.goods.0,
                s.goods.1,
                s.goods_bought,
            ]
            .map(units1),
            kveds,
        }
    }

    /// Column 2 «Дохід від реалізації».
    fn revenue(&self) -> &(i64, Vec<i64>) {
        &self.figures[0]
    }

    /// The total of column 6 «Матеріальні витрати та витрати на оплату послуг».
    pub fn materials(&self) -> i64 {
        self.figures[4].0
    }

    /// The total of column 9 «Витрати на оплату праці».
    pub fn labor(&self) -> i64 {
        self.figures[7].0
    }

    /// The cell of the line 300 in the column number `n`.
    fn total_cell(&self, n: usize) -> Value {
        match n {
            1 => Value::Int(self.total_persons),
            2..=10 => Value::Tenths(self.figures[n - 2].0),
            _ => Value::Tenths(self.stocks[n - 11]),
        }
    }

    /// The cell of the class `i` in the column number `n`. The stocks are of the enterprise: they
    /// stand in the line of the main class.
    fn class_cell(&self, i: usize, n: usize) -> Value {
        match n {
            1 => Value::Int(self.persons[i]),
            2..=10 => Value::Tenths(self.figures[n - 2].1[i]),
            _ if self.kveds[i] == self.s.main_kved.0 => Value::Tenths(self.stocks[n - 11]),
            _ => Value::Tenths(0),
        }
    }

    pub fn section(&self, checks: &mut Vec<String>) -> Node {
        let mut out = section(format!(
            "{}. Розподіл основних показників за видами економічної діяльності (тис. грн з одним десятковим знаком; графа 1 — осіб)",
            self.s.edition.section_number(3)
        ));

        let mut total = line("300", "Усього по підприємству", None);
        for (n, (col, label, _)) in (1..).zip(S3_COLUMNS) {
            total = total.child(cell("300", col, label, self.total_cell(n)));
        }
        out = out.child(total);

        for (i, k) in self.kveds.iter().enumerate() {
            let mut row = line(k, self.names[i].as_str(), None);
            for (n, (col, label, _)) in (1..).zip(S3_COLUMNS) {
                row = row.child(cell(k, col, label, self.class_cell(i, n)));
            }
            out = out.child(row);

            let unpaid = self.revenue().1[i] > 0 && self.persons[i] == 0;
            if unpaid && self.s.inputs.unpaid_owners == 0 {
                checks.push(format!(
                "Вид діяльності {k}: є дохід (графа 2), але немає працівників (графа 1) — вкажіть КВЕД у картках працівників, що працюють у цьому виді діяльності (Роз'яснення, розд. IV.3)"
            ));
            }
        }

        self.check_totals(checks);
        out
    }

    fn check_totals(&self, checks: &mut Vec<String>) {
        let (g6, g9) = (self.materials(), self.labor());
        let (g7, g10) = (self.figures[5].0, self.figures[8].0);

        if g7 > 0 && g7 >= g6 {
            checks.push("Графа 7 розділу 3 має бути менша за графу 6".into());
        }
        if g10 > 0 && g10 >= g9 {
            checks.push("Графа 10 розділу 3 має бути менша за графу 9".into());
        }
        if (self.total_persons > 0) != (g9 > 0) {
            checks.push("Графа 1 і графа 9 розділу 3 заповнюються разом: є працівники — є витрати на оплату праці і навпаки (Роз'яснення, розд. IV.2)".into());
        }
    }

    /// Section XI (№ 202): the recoding of the classes by NACE 2.1–UA.
    pub fn recoding_section(&self, nace_table: &NaceTable, checks: &mut Vec<String>) -> Node {
        let table = match &nace_table.edition {
            Some(date) => format!("таблиця відповідності Держстату від {date}"),
            None => nace::NOT_LOADED.to_string(),
        };
        let mut out = section(format!(
            "{}. Перекодування видів економічної діяльності підприємства у зв'язку з впровадженням NACE 2.1–UA ({table})",
            self.s.edition.section_number(11),
        ));
        let total = line("1111", "Усього по підприємству", None)
            .child(cell(
                "1111",
                "1",
                "Середня кількість працівників, осіб",
                Value::Int(self.total_persons),
            ))
            .child(cell(
                "1111",
                "2",
                "Дохід від реалізації, тис. грн",
                Value::Tenths(self.revenue().0),
            ));
        out = out.child(total);

        for (i, k) in self.kveds.iter().enumerate() {
            match nace_table.targets(k) {
                [target] if target.is_unique() => out = out.child(self.recoded_row(i, target)),
                [] => checks.push(format!(
                    "Розділ XI: класу {k} немає в таблиці відповідності КВЕД-2010 → NACE 2.1-UA"
                )),
                many => {
                    out = out.child(choice_row(k, many));
                    checks.push(format!(
                        "Розділ XI: клас {k} відповідає кільком класам NACE 2.1-UA ({}) — оберіть коди й оцініть розподіл графи 1 ({}) і графи 2 ({})",
                        many.iter().map(|t| t.code.as_str()).collect::<Vec<_>>().join(", "),
                        fmt0(self.persons[i]),
                        fmt1(self.revenue().1[i])
                    ));
                }
            }
        }
        out
    }

    /// The row of the class `i` that one NACE class replaces.
    fn recoded_row(&self, i: usize, t: &NaceTarget) -> Node {
        let k = &self.kveds[i];
        line(
            k,
            format!("{k} → {} {} ({})", t.code, t.name, t.change),
            None,
        )
        .child(cell(k, "А", "Код за КВЕД-2010", Value::Text(k.clone())))
        .child(cell(
            k,
            "Б",
            "Назва за NACE 2.1–UA",
            Value::Text(t.name.clone()),
        ))
        .child(cell(
            k,
            "В",
            "Код за NACE 2.1–UA",
            Value::Text(t.code.clone()),
        ))
        .child(cell(
            k,
            "1",
            "Середня кількість працівників, осіб",
            Value::Int(self.persons[i]),
        ))
        .child(cell(
            k,
            "2",
            "Дохід від реалізації, тис. грн",
            Value::Tenths(self.revenue().1[i]),
        ))
    }
}

/// Column 1: the annual average of each kind of workers spread over the classes.
fn persons_by_class(s: &Survey, acts: &[&Activity]) -> Vec<i64> {
    let mut persons = vec![0i64; acts.len()];
    for (kind, average) in &s.workers.average {
        let shares: Vec<Exact> = acts
            .iter()
            // saturate: an activity without worker-days of the kind gets zero
            .map(|a| a.worker_days.get(kind).copied().unwrap_or_default())
            .collect();
        for (i, v) in apportion_int(*average, &shares).into_iter().enumerate() {
            persons[i] += v;
        }
    }
    persons
}

/// The row of a class that several NACE classes replace: the accountant chooses.
fn choice_row(kved: &str, targets: &[NaceTarget]) -> Node {
    let codes: Vec<String> = targets
        .iter()
        .map(|t| format!("{} {}", t.code, t.name))
        .collect();
    line(
        kved,
        format!(
            "{kved}: оберіть класи NACE 2.1–UA і розподіліть показники ({})",
            codes.join("; ")
        ),
        None,
    )
}
