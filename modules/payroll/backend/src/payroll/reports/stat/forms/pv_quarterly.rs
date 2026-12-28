//! № 1-ПВ (квартальна): [`pv_quarterly`] by its розділи.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::thousands::Half;
use module_sdk_ledger::kernel::{OnDate, TaxPeriod};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::presented;

use super::{StatForm, before_start_error, count, dismissal_row, pv_line, start_within};
use crate::hr::{DismissalBasis, EmploymentType, WorkRate};
use crate::payroll::model::catalogs::accrual_kind::WageFund;
use crate::payroll::reports::stat::editions::{self, PV_QUARTERLY, Pv1Quarterly};
use crate::payroll::reports::stat::fund::{FundLine, MonthBy, lines};
use crate::payroll::reports::stat::hours::{LOST, MonthHours, month_hours};
use crate::payroll::reports::stat::staff::{Record, StatList, posted_of, round_even};
use crate::payroll::rules::notices::PayrollStatNotice as N;

/// № 1-ПВ (квартальна), розділи I–IV. The program does not keep розділ V (колективні договори), so
/// its cells stay blank. Column 2 of розділ I and of 7010 is women; розділ II holds hours (1) and
/// persons (2); розділ IV the average number (1), the fund (2) and the hours (3).
pub fn pv_quarterly(ctx: &ReadCtx<'_>, org: &Id, q: TaxPeriod) -> Result<StatForm<Pv1Quarterly>> {
    let (first, last) = (q.start(), q.end());
    // saturate: a report or a read method shows a missing value as empty (0 / blank); it writes
    // nothing to the books
    let (year, number) = (first.year(), q.quarter_number().unwrap_or_default());
    let edition = editions::edition(PV_QUARTERLY, first)?;
    let start = start_within(ctx, org, first)?;
    if let Some(start) = start.filter(|s| *s > last.last_day()) {
        return Err(before_start_error(
            edition.form,
            &format!("{number} квартал {year} року"),
            start,
        ));
    }

    let mut quarter = Quarter {
        ctx,
        org,
        first,
        last,
        list: StatList::load(ctx, org)?,
        form: StatForm::new(ctx, edition, first, last)?,
    };
    quarter.unknown_sex();
    if let Some(start) = start {
        quarter.started_within(start);
    }

    let moves = quarter.moves()?;
    quarter.list_on_last_day(&moves, number == 4);
    let hours = quarter.hours()?;
    quarter.lost_time(&hours);

    let all = lines(ctx, org, &quarter.list, first, last, MonthBy::Form)?;
    quarter.wage_fund(&all);
    quarter.averages(&all, &hours);
    Ok(quarter.form)
}

/// Persons: all, women.
type Persons = [i64; 2];

/// The movement of the list in the quarter (ряд. 3020–3060).
#[derive(Default)]
struct Moves {
    hired: Persons,
    left: Persons,
    /// ряд. 3050 and 3060 ([`dismissal_row`]).
    row_3050: Persons,
    row_3060: Persons,
}

/// The form of a quarter being filled.
struct Quarter<'a> {
    ctx: &'a ReadCtx<'a>,
    org: &'a Id,
    first: Period,
    last: Period,
    list: StatList,
    form: StatForm<Pv1Quarterly>,
}

impl Quarter<'_> {
    fn days(&self) -> (NaiveDate, NaiveDate) {
        (self.first.first_day(), self.last.last_day())
    }

    /// The women of розділи I, IV (графа 2, 3): the sex is a fact of the individual's card
    /// (`hr::person_sex`; the card takes it from a valid РНОКПП when written). A card without it
    /// counts as a man, and the form says so.
    fn unknown_sex(&mut self) {
        let (from, to) = self.days();
        let mut unset: Vec<String> = self
            .list
            .records
            .iter()
            .filter(|r| !r.tl.clip(from, to).is_empty() || !r.contracts.is_empty())
            .filter(|r| r.sex_unset)
            .map(|r| r.name.clone())
            .collect();
        unset.sort_by_cached_key(|n| (module_sdk_ledger::catalog::uk_sort_key(n), n.clone()));
        unset.dedup();
        if !unset.is_empty() {
            self.form.notices.push(Notice::new(
                N::StatSexUnknown,
                format!(
                    "Стать не вказано в картці фізичної особи: {}. У графах «жінки» (розділ I, графа 2; розділ IV, графи 2, 3) їх не враховано. Заповніть «Стать» у картці фізичної особи",
                    unset.join(", ")
                ),
            ));
        }
    }

    /// In a quarter that starts before the accounting, the payroll of its first months is not in
    /// the database but the personnel records are, so the form is made with a warning.
    fn started_within(&mut self, start: NaiveDate) {
        let missing = Period::of(start).prev();
        let months = if missing == self.first {
            self.first.label_ua()
        } else {
            format!("{} – {}", self.first.label_ua(), missing.label_ua())
        };
        self.form.notices.push(Notice::new(N::StatBeforeAccounting, format!(
            "Облік у програмі ведеться з {}: нарахувань за {months} у базі немає. Фонд оплати праці (розділи III, IV, гр. 2) — лише з {}, а кількість працівників, середньооблікова (розділи I, IV, гр. 1) і відпрацьований час — за весь квартал, тож середня заробітна плата з цих даних занижена. Перед поданням доповніть показники даними попередньої облікової програми",
            module_sdk_ledger::kernel::format_date_ua(start),
            module_sdk_ledger::kernel::format_date_ua(start),
        )));
    }

    /// розділ I: hires by the first day, dismissals by the day of leaving the list (п. 5.5).
    fn moves(&mut self) -> Result<Moves> {
        let dismissals = posted_of(self.ctx, self.org, "hr.dismissal")?;
        let (from, to) = self.days();
        let mut m = Moves::default();
        for r in self
            .list
            .records
            .iter()
            .filter(|r| r.emp.employment == EmploymentType::Main)
        {
            for (start, end) in StatList::spans(r) {
                if from <= start && start <= to {
                    count(&mut m.hired, r);
                }
                let Some(end) = end else { continue };
                let leaves = self.list.leaves_list_on(end);
                if leaves < from || leaves > to {
                    continue;
                }
                count(&mut m.left, r);
                match row_of_dismissal(&dismissals, r, end)? {
                    Some("3050") => count(&mut m.row_3050, r),
                    Some("3060") => count(&mut m.row_3060, r),
                    _ => {}
                }
            }
        }

        self.put_persons("3020", m.hired);
        self.put_persons("3040", m.left);
        self.put_persons("3050", m.row_3050);
        self.put_persons("3060", m.row_3060);
        Ok(m)
    }

    fn put_persons(&mut self, row: &'static str, persons: Persons) {
        self.form.put(pv_line(row), 1, persons[0]);
        self.form.put(pv_line(row), 2, persons[1]);
    }

    /// The persons on the list on day `d` that `pick` takes.
    fn on_day(&self, d: NaiveDate, pick: impl Fn(&Record) -> bool) -> Persons {
        let mut c = Persons::default();
        for r in self
            .list
            .records
            .iter()
            .filter(|r| self.list.on_list(r, d) && pick(r))
        {
            count(&mut c, r);
        }
        c
    }

    fn list_on_last_day(&mut self, moves: &Moves, year_end: bool) {
        let (_, to) = self.days();
        let listed = self.on_day(to, |_| true);
        self.put_persons("3070", listed);
        if year_end {
            // станом на 31 грудня (раз на рік у звіті за IV квартал)
            let part_time = self.on_day(to, |r| {
                r.emp.part_time
                    || r.tl
                        .terms_on(to)
                        .map(OnDate::into_value)
                        .is_some_and(|t| t.rate < WorkRate::new(Decimal::ONE))
            });
            let maternity = self.on_day(to, |r| r.female && self.list.on_maternity(r, to));
            let child_care = self.on_day(to, |r| self.list.on_child_care(r, to));
            self.put_persons("3080", part_time);
            // графа 1 ряд. 3090 на бланку перекреслено
            self.form.put(pv_line("3090"), 2, maternity[1]);
            self.put_persons("3100", child_care);
        }

        // The balance of the list (Роз'яснення кв. розд. ІІ п. 6).
        let prev_end = self.first.prev().last_day();
        let before = self.on_day(prev_end, |_| true);
        if before[0] + moves.hired[0] - moves.left[0] != listed[0] {
            self.form.notices.push(Notice::new(N::StatFormControl, format!(
                "Контроль балансу: ряд. 3070 ({}) ≠ облікова кількість на {} ({}) + прийняті ({}) − звільнені ({}): працівника звільнено в останній робочий день кварталу або перед вихідними — він вибуває зі списку в наступному кварталі",
                listed[0],
                crate::domain::text::fmt_date(prev_end),
                before[0],
                moves.hired[0],
                moves.left[0]
            )));
        }
    }

    fn hours(&self) -> Result<Vec<MonthHours>> {
        self.first
            .through(self.last)
            .map(|m| month_hours(self.ctx, self.org, &self.list, m))
            .collect()
    }

    /// In розділ II, a person counts once over the quarter.
    fn lost_time(&mut self, hours: &[MonthHours]) {
        for &(code, row) in LOST {
            let mut persons = BTreeSet::new();
            let mut lost = Decimal::ZERO;
            for month in hours {
                for ((person, c), v) in &month.by_person {
                    if c == code && *v > Decimal::ZERO {
                        lost += *v;
                        persons.insert(person.clone());
                    }
                }
            }
            self.form.put(pv_line(row), 1, round_even(lost));
            self.form.put(pv_line(row), 2, persons.len());
        }
    }

    /// Builds розділ III: the fund of the staff by component (from the unrounded sums).
    ///
    /// Algorithm R presents the fund, its components and their lines under the controls of the form
    /// (5010 = 5020 + 5030 + 5060; 5030 ≥ 5040 + … + 5052; 5060 ≥ 5070 + 5080): the total from its
    /// exact value, the difference going to a component, and the lines within their component.
    /// «Від'ємних значень у формі немає» (Роз'яснення до № 1-ПВ (кв.), розд. І п. 7): a component or
    /// a line negative for the quarter (a storno above the accruals) is 0 before the rounding, and
    /// the total is the sum of the components shown, so 5010 = 5020 + 5030 + 5060 holds.
    fn wage_fund(&mut self, all: &[FundLine]) {
        let shown = |a: Amount| a.max(Amount::ZERO);
        let of_fund = |fund: WageFund| shown(staff_sum(all, |l| l.fund == fund));
        let of_row = |row: &str| shown(staff_sum(all, |l| l.fund_row.as_deref() == Some(row)));
        let basic = of_fund(WageFund::Basic);
        let additional = of_fund(WageFund::Additional);
        let incentive = of_fund(WageFund::Incentive);

        let section: Vec<(&'static str, String, Amount)> = [
            ("5010", basic + additional + incentive),
            ("5020", basic),
            ("5030", additional),
            ("5040", of_row("5040")),
            ("5050", of_row("5050")),
            ("5051", of_row("5051")),
            ("5052", of_row("5052")),
            ("5060", incentive),
            ("5070", of_row("5070")),
            ("5080", of_row("5080")),
        ]
        .into_iter()
        .map(|(row, v)| (row, format!("A{row}"), v))
        .collect();
        let exact: Vec<(&str, Amount)> = section
            .iter()
            .map(|(_, tag, v)| (tag.as_str(), *v))
            .collect();
        let presented = presented::present(
            &exact,
            &crate::payroll::regforms::stat::s0301121_checks(),
            100,
            Half::ToEven,
        );
        for (row, tag, _) in &section {
            self.form
                .put(pv_line(row), 1, presented.presented(tag).decimal());
        }
        self.form
            .money(pv_line("5090"), 1, staff_sum(all, |l| l.unworked));
    }

    /// розділ IV: the average number, the fund and the hours of the women on the staff, of the
    /// external combined jobs and of the contractors.
    fn averages(&mut self, all: &[FundLine], hours: &[MonthHours]) {
        let list = &self.list;
        let women = |person: &str| list.records.iter().any(|r| r.person == person && r.female);
        let average_women = self.average(|m| list.average(m, true));
        let worked: Decimal = hours.iter().map(|h| h.worked(|p| women(p)).value()).sum();
        let average_combined = self.average(|m| list.non_staff_average(m, true));
        let average_contractors = self.average(|m| list.non_staff_average(m, false));

        let f = &mut self.form;
        f.put(pv_line("7010"), 1, average_women);
        f.money(pv_line("7010"), 2, staff_sum(all, |l| l.female));
        f.put(pv_line("7010"), 3, round_even(worked));
        f.put(pv_line("7030"), 1, average_combined);
        let combined = non_staff_sum(all, |e| e == EmploymentType::ExternalCombo);
        f.money(pv_line("7030"), 2, combined);
        f.put(pv_line("7040"), 1, average_contractors);
        f.money(
            pv_line("7040"),
            2,
            non_staff_sum(all, EmploymentType::is_contractor),
        );
    }

    /// The quarter's average is taken from the rounded monthly averages.
    fn average(&self, of: impl Fn(Period) -> Decimal) -> i64 {
        let monthly: Vec<i64> = self
            .first
            .through(self.last)
            .map(|m| round_even(of(m)))
            .collect();
        let sum: i64 = monthly.iter().sum();
        round_even(Decimal::from(sum) / Decimal::from(monthly.len()))
    }
}

/// The row of the form for the ground of the dismissal of `r` on `end`; `None` if no dismissal
/// document of that day is found or its ground has no row.
fn row_of_dismissal(
    dismissals: &[Document],
    r: &Record,
    end: NaiveDate,
) -> Result<Option<&'static str>> {
    for d in dismissals {
        if d.header.get_id("employee")? != Some(r.emp.id)
            || d.header.get_date("dismissalDate")? != Some(end)
        {
            continue;
        }
        let basis = d.header.text_of("basisCode", "Стаття звільнення")?;
        let Some(basis) = DismissalBasis::parse(&basis) else {
            return Ok(None);
        };
        let good_reason = d
            .header
            .flag_of("goodReason", "За власним бажанням з поважної причини")?;
        return Ok(dismissal_row(basis, good_reason));
    }
    Ok(None)
}

fn staff_sum(all: &[FundLine], pick: impl Fn(&FundLine) -> bool) -> Amount {
    all.iter()
        .filter(|l| l.in_staff_fund() && pick(l))
        .map(|l| l.amount)
        .sum()
}

fn non_staff_sum(all: &[FundLine], pick: impl Fn(EmploymentType) -> bool) -> Amount {
    all.iter()
        .filter(|l| l.in_fund() && pick(l.employment) && !l.in_staff_fund())
        .map(|l| l.amount)
        .sum()
}
