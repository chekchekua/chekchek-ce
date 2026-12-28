//! The warnings of «Нарахування зарплати» that read the books, the employees' history and other
//! documents ([`MonthWarnings`]).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::{Rounding, Year};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::model::AccrualLine;
use crate::domain::text::fmt_amount;
use crate::hr::{Employee, PersonInfo, Timeline};
use crate::payroll::calc::salary::salary_weeks_not_stated;
use crate::payroll::calc::{
    AccrualRow, Env, T_ACCRUALS, T_TAXES, accrual_rows, delay_compensation, indexation, taxes,
    vacation_storno,
};
use crate::payroll::closing::payroll_vacation_reserve::CHORNOBYL_KIND;
use crate::payroll::documents::piece_work::late_topup::TopupExcess;
use crate::payroll::documents::piece_work::trip::UnnamedTrip;
use crate::payroll::documents::piece_work::{shop_days, unstated_trips};
use crate::payroll::documents::salary_advance::above_month::above_the_month;
use crate::payroll::documents::{extra_work, interim};
use crate::payroll::extensions::person::Nonresident;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method};
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia::limit::limit_warnings;
use crate::payroll::rules::late_documents::payroll_notices;
use crate::payroll::rules::notices::PayrollDocNotice as N;
use crate::payroll::rules::premiums;

/// The payroll of a month whose warnings are collected into `out`, one group after another.
pub(super) struct MonthWarnings<'a> {
    ctx: &'a dyn PostingReads,
    doc: &'a Document,
    p: Period,
    env: Env<'a>,
    /// The accrual rows as the taxes read them.
    rows: Vec<AccrualRow>,
    out: &'a mut DocChecks,
}

/// An employee of the document at the first row that says something of him.
struct Named {
    row: usize,
    text: String,
}

impl<'a> MonthWarnings<'a> {
    pub fn read(
        ctx: &'a dyn PostingReads,
        doc: &'a Document,
        p: Period,
        out: &'a mut DocChecks,
    ) -> Result<Self> {
        Ok(MonthWarnings {
            ctx,
            doc,
            p,
            env: Env::load(ctx, doc.org)?,
            rows: accrual_rows(doc, p)?,
            out,
        })
    }

    pub fn collect(mut self) -> Result<()> {
        self.trips_next_to_orders()?;
        self.assumed_piece_work()?;
        self.salary_not_accrued_yet()?;
        self.combined_jobs_without_certificate()?;
        self.new_positions()?;
        self.assumed_indexation_bases()?;
        self.compensation_without_cpi()?;
        self.storno_of_advance_vacation()?;
        self.first_half_above_the_month()?;
        self.salaries_of_longer_week()?;
        let late = payroll_notices(self.ctx, &self.env, self.doc, self.p, &self.rows)?;
        self.out.notices(late);
        self.out
            .notices(premiums::above_limit(&self.env.kinds, &self.rows));
        self.weekends_out_of_timesheet()?;
        self.unexplained_absences()?;
        self.chornobyl_compensation()?;
        self.piece_topup_above_due()?;
        self.nonresidents()?;
        self.diia_city_limit()
    }

    /// The average of a trip next to the orders of its month: the first thing to decide, since one of
    /// the two sums may be paid twice.
    fn trips_next_to_orders(&mut self) -> Result<()> {
        let rows = self.numbered_rows()?;
        for trip in UnnamedTrip::of(&self.env, &rows, self.p, AnyDocRef(self.doc.id))? {
            self.at_amount(N::PieceWorkTripUnnamed, trip.row, trip.text());
        }
        Ok(())
    }

    /// The pay by the measures of other documents that rests on an assumption: the days of a seller
    /// without a timesheet, the trips of a waybill that does not state them.
    fn assumed_piece_work(&mut self) -> Result<()> {
        let rows = self.numbered_rows()?;
        for (row, text) in shop_days::without_timesheet(&self.env, &rows)? {
            self.at_amount(N::RevenueWithoutTimesheet, row, text);
        }
        for (row, text) in unstated_trips::of(&self.env, &rows)? {
            self.at_amount(N::TripsNotStated, row, text);
        }
        Ok(())
    }

    /// The accrual rows of a known kind, each with its place in the document.
    fn numbered_rows(&self) -> Result<Vec<(usize, AccrualRow)>> {
        let mut rows = Vec::new();
        for (i, row) in self.doc.rows(T_ACCRUALS).iter().enumerate() {
            if let Some(r) = AccrualRow::from_row(row, self.p)?
                && self.env.kinds.get(&r.kind).is_some()
            {
                rows.push((i, r));
            }
        }
        Ok(rows)
    }

    /// A document of one-off sums takes the month: the salary of the employees is accrued in this
    /// very document, because the month has one ([`super::check_only_payroll_of_month`]).
    fn salary_not_accrued_yet(&mut self) -> Result<()> {
        let kinds: Vec<&AccrualKind> = self.known_rows()?.into_iter().map(|r| r.3).collect();
        if kinds.is_empty() || kinds.iter().any(|k| k.method != Method::Manual) {
            return Ok(());
        }

        let last = self.p.last_day();
        let mut employed = 0;
        for records in self.env.persons.values() {
            let mut works = false;
            for emp in records.iter().filter(|e| !e.employment.is_contractor()) {
                let tl = Timeline::load(self.ctx, &self.doc.org, emp)?;
                works |= tl.employed_any(last, last);
            }
            employed += i32::from(works);
        }

        if employed > 0 {
            let month = self.p.label_ua();
            self.at_table(
                N::OneOffTakesMonth,
                T_ACCRUALS,
                format!(
                    "У документі лише разові суми, а «Нарахування зарплати» за {month} може бути одне. Зарплату за {month} (працює осіб: {employed}) теж нараховуйте в цьому документі: кнопка «Заповнити». Дату документа після виплати не можна буде перенести на пізнішу"
                ),
            );
        }
        Ok(())
    }

    /// Warns at the amount of row `row` of the accruals.
    fn at_amount(&mut self, code: N, row: usize, text: String) {
        let field = format!("{T_ACCRUALS}[{row}].amount");
        self.out
            .notice(Notice::on(code, FieldError::new(field, text)));
    }

    fn at_table(&mut self, code: N, table: &str, text: String) {
        self.out
            .notice(Notice::on(code, FieldError::new(table, text)));
    }

    /// The rows of the document with an employee and a known kind: the number of the row, the row,
    /// the employee and the kind.
    fn known_rows(&self) -> Result<Vec<(usize, &'a Row, Id, &AccrualKind)>> {
        let mut out = Vec::new();
        for (i, row) in self.doc.rows(T_ACCRUALS).iter().enumerate() {
            let employee = row.read(AccrualLine::F.employee)?;
            if let (Some(kind), Some(employee)) = (self.env.kinds.of_row(row)?, employee) {
                out.push((i, row, employee.id(), kind));
            }
        }
        Ok(out)
    }

    /// The top-up to the minimum wage of a past month a late piece-rate order made excessive.
    fn piece_topup_above_due(&mut self) -> Result<()> {
        for e in TopupExcess::of(&self.env, &self.rows, self.p, AnyDocRef(self.doc.id))? {
            self.at_table(N::PieceTopupAboveDue, T_ACCRUALS, e.text());
        }
        Ok(())
    }

    /// The employees who are nonresidents on the last day of the month.
    fn nonresidents(&mut self) -> Result<()> {
        let employees: BTreeSet<Id> = self.known_rows()?.iter().map(|(_, _, e, _)| *e).collect();
        for employee in employees {
            let emp = Employee::load(self.ctx, &employee)?;
            if let Some(n) = Nonresident::of(self.ctx, &emp, self.p.last_day())? {
                self.taxes_of_nonresident(&emp, &n)?;
            }
            if let Some(text) = self.benefit_after_residence_loss(&emp)? {
                self.at_table(N::PspAfterResidenceLoss, T_TAXES, text);
            }
        }
        Ok(())
    }

    /// The rate the wages of a nonresident are taxed at: of a treaty by his card, or of the Code.
    fn taxes_of_nonresident(&mut self, emp: &Employee, nonresident: &Nonresident) -> Result<()> {
        let income = Year::of(self.p.last_day());
        let of_code = Rates::of_month(self.ctx, &self.doc.org, self.p)?;
        let applied = of_code.of_person(self.ctx, emp, self.p)?;
        let rates = (applied.pdfo_percent_for(emp), of_code.pdfo_percent_for(emp));

        match nonresident.treaty_text(&emp.name, income, rates) {
            Some(text) => self.at_table(N::WageTreatyRate, T_TAXES, text),
            None => {
                let text = nonresident.text(&emp.name, income);
                self.at_table(N::NonresidentAsResident, T_TAXES, text);
            }
        }
        Ok(())
    }

    /// What the loss of the status of a resident does to the social tax benefit of an employee with
    /// an application: it ends after the month of the loss, and the return needs a new application.
    fn benefit_after_residence_loss(&self, emp: &Employee) -> Result<Option<String>> {
        let info = PersonInfo::of(self.ctx, emp)?;
        if !emp.psp && info.psp_benefits.is_empty() {
            return Ok(None);
        }
        let Some(loss) = info.residence_loss_before(emp, self.p) else {
            return Ok(None);
        };
        let lost = module_sdk_ledger::kernel::format_date_ua(loss.on);
        Ok(match loss.back {
            None => Some(format!(
                "{}: податкову соціальну пільгу не застосовано. Статус резидента втрачено з {lost}, останній місяць пільги — {} (пп. 169.3.4 ПКУ)",
                emp.name,
                Period::of(loss.on).label_ua(),
            )),
            Some(back) if Period::of(back) == self.p => Some(format!(
                "{}: статус резидента відновлено з {}. Щоб застосовувати податкову соціальну пільгу, отримайте від працівника нову заяву (пп. 169.2.2 ПКУ): пільга за попередньою закінчилася з утратою статусу {lost}. Якщо нової заяви немає, приберіть пільгу в картці працівника",
                emp.name,
                module_sdk_ledger::kernel::format_date_ua(back),
            )),
            Some(_) => None,
        })
    }

    /// An external combined job without the certificate of the main place of work.
    fn combined_jobs_without_certificate(&mut self) -> Result<()> {
        let mut found: Vec<(Id, Named)> = Vec::new();
        for (i, row, employee, kind) in self.known_rows()? {
            if !kind.indexation_base || found.iter().any(|(id, _)| *id == employee) {
                continue;
            }
            let emp = Employee::load(self.ctx, &employee)?;
            let income = row.read_or_default(AccrualLine::F.amount)?;
            if indexation::external_without_certificate(
                self.ctx,
                &self.doc.org,
                &emp,
                self.p,
                income,
            )? {
                found.push((
                    employee,
                    Named {
                        row: i,
                        text: emp.name,
                    },
                ));
            }
        }
        for (_, Named { row, text: name }) in found {
            self.at_amount(
                N::IndexationComboNoCertificate,
                row,
                format!(
                    "{name}: індексацію за зовнішнім сумісництвом не нараховано — немає довідки з основного місця роботи про дохід, що підлягає індексації (п. 7 Порядку № 1078: індексація за сумісництвом провадиться на підставі цієї довідки в межах прожиткового мінімуму з урахуванням заробітної плати за основним місцем). Коли довідку отримано, позначте її в картці працівника («Довідка з основного місця») і вкажіть суму в полі «Дохід з довідки»"
                ),
            );
        }
        Ok(())
    }

    /// The base month assumed by the provisional rule for a new position is reported in every month
    /// of the employee, with or without an indexation row (the month of hiring has none).
    fn new_positions(&mut self) -> Result<()> {
        let (ctx, org) = (self.ctx, &self.doc.org);
        let mut seen = BTreeSet::new();
        for (row, line) in self.doc.rows(T_ACCRUALS).iter().enumerate() {
            let Some(employee) = line.read(AccrualLine::F.employee)?.map(|r| r.id()) else {
                continue;
            };
            if !seen.insert(employee) {
                continue;
            }
            let emp = Employee::load(ctx, &employee)?;
            let Some((month, hired)) =
                indexation::assumed_new_position_base(ctx, org, &emp, self.p)?
            else {
                continue;
            };
            let card = match indexation::position_on(ctx, org, &emp, hired)? {
                Some(position) => ctx.catalog_item_opt(&position)?,
                None => None,
            };
            // What differs from one employee to another goes before the colon: the rest is the
            // same, so the form says it once with the list of the employees.
            let position = match card {
                Some(item) => format!(", посада «{}»", item.name),
                None => String::new(),
            };
            self.at_amount(
                N::IndexationNewPositionBase,
                row,
                format!(
                    "{} (прийнято {}{}): базовий місяць індексації — {}, місяць прийняття. Штатного розпису в програмі немає, а посаду в цій базі раніше ніхто не обіймав, тож програма вважає її новою: оклад установлено в місяці її запровадження (п. 10-2 Порядку № 1078). Якщо посада існувала раніше або її оклад установлено чи підвищено в іншому місяці, зазначте цей місяць у картці посади («Місяць установлення (підвищення) окладу посади») або задайте базовий місяць у картці працівника",
                    emp.name,
                    module_sdk_ledger::kernel::format_date_ua(hired),
                    position,
                    month.label_ua()
                ),
            );
        }
        Ok(())
    }

    /// The base months of the indexation taken from the budget law. One warning per kind of
    /// assumption with the list of the employees, not one per employee (six of them took half of
    /// the form); the first row is the place.
    fn assumed_indexation_bases(&mut self) -> Result<()> {
        let (ctx, org, p) = (self.ctx, &self.doc.org, self.p);
        let mut before_start: BTreeMap<(Period, Date), (usize, Vec<String>)> = BTreeMap::new();
        let mut new_hires: BTreeMap<Period, (usize, Vec<String>)> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for (i, row, employee, kind) in self.known_rows()? {
            // saturate: a row without its own action period acts in the month of the document
            let action = row.read(AccrualLine::F.action_period)?.unwrap_or(p);
            if kind.method != Method::Indexation || action != p || !seen.insert(employee) {
                continue;
            }
            let emp = Employee::load(ctx, &employee)?;
            if let Some(base) = indexation::assumed_base(ctx, org, &emp, p)? {
                let (_, names) = before_start.entry(base).or_insert((i, Vec::new()));
                names.push(emp.name);
            } else if let Some((law, hired)) = indexation::assumed_new_hire_base(ctx, org, &emp, p)?
            {
                let (_, names) = new_hires.entry(law).or_insert((i, Vec::new()));
                names.push(format!(
                    "{} (прийнято {})",
                    emp.name,
                    module_sdk_ledger::kernel::format_date_ua(hired)
                ));
            }
        }

        for ((law, start), (row, names)) in before_start {
            let (from, to) = (law.next(), Period::of(start).prev());
            let gap = if from == to {
                from.label_ua()
            } else {
                format!("{} – {}", from.label_ua(), to.label_ua())
            };
            self.at_amount(
                N::IndexationAssumedBudgetBase,
                row,
                format!(
                    "{}: базовий місяць індексації не задано, взято {} — місяць, установлений законом про бюджет. Облік у програмі ведеться з {}, тож підвищення окладу в період «{gap}» програмі невідоме: якщо оклад підвищувався, місяць підвищення стає базовим (п. 5 Порядку № 1078) — задайте його в картці працівника («Базовий місяць індексації») або документом «Встановлення базового місяця індексації»",
                    names.join(", "),
                    law.label_ua(),
                    module_sdk_ledger::kernel::format_date_ua(start)
                ),
            );
        }
        for (law, (row, names)) in new_hires {
            self.at_amount(
                N::IndexationAssumedHireBase,
                row,
                format!(
                    "{}: базовий місяць індексації не задано, взято {} — місяць, установлений законом про бюджет. Для новоприйнятого базовий місяць — місяць останнього підвищення окладу за посадою (п. 10-2 Порядку № 1078), а штатний розпис у програмі його не показує. Якщо оклад посади підвищувався пізніше або посаду (робоче місце) створено разом із прийняттям (тоді базовим є місяць прийняття — зазначте «Дату створення нового робочого місця» в наказі про прийняття), зазначте місяць у картці посади («Місяць установлення (підвищення) окладу посади»), задайте базовий місяць у картці працівника («Базовий місяць індексації») або документом «Встановлення базового місяця індексації»",
                    names.join(", "),
                    law.label_ua()
                ),
            );
        }
        Ok(())
    }

    /// The wages of an earlier month paid late in this month, whose compensation needs a CPI not
    /// entered yet (ст. 3 Закону № 2050-III, п. 4 Порядку № 159).
    fn compensation_without_cpi(&mut self) -> Result<()> {
        for (employee, income, missing) in
            delay_compensation::missing_cpi(self.ctx, &self.doc.org, self.p)?
        {
            let name = Employee::load(self.ctx, &employee)?.name;
            let text = format!(
                "{name}: зарплату за {} виплачено із затримкою (місяць виплати — {}), але ІСЦ за {} ще не внесено — компенсацію втрати частини заробітної плати не нараховано (ст. 2–4 Закону № 2050-III, п. 4 Порядку № 159). Оновіть програму: ІСЦ Держстату за місяць додає оновлення, — і перерахуйте зарплату",
                income.label_ua(),
                self.p.label_ua(),
                missing.label_ua()
            );
            self.at_table(N::DelayCompensationCpiMissing, T_ACCRUALS, text);
        }
        Ok(())
    }

    /// The storno of the vacation pay for days granted in advance: the debt above 20 % stays on 661
    /// (ч. 1 ст. 128 КЗпП). A storno above the income of the month decreases the income and the taxes
    /// of 4ДФ to zero only; the rest is the debt of the employee.
    ///
    /// The form warns through the verdict of the document (`judge`) that posting would reject stored
    /// taxes behind the current state ([`super::taxes_stale`]).
    fn storno_of_advance_vacation(&mut self) -> Result<()> {
        if !self.rows.iter().any(vacation_storno::is_storno) {
            return Ok(());
        }
        let taxes = taxes::compute_taxes(&self.env, self.doc, self.p)?;
        for d in taxes.storno.iter().filter(|d| d.unwithheld.is_positive()) {
            let name = Employee::load(self.ctx, &d.employee)?.name;
            let text = format!(
                "{name}: борг за відпускні за дні, надані авансом, — {} (сторно {} мінус ПДФО і військовий збір, які воно зняло). Утримано {} — не більше 20 % заробітної плати до виплати {} з урахуванням інших утримань (ч. 1 ст. 128 КЗпП); {} не утримано: сума лишається дебетовим сальдо 661 за працівником — він повертає її добровільно або за рішенням суду",
                fmt_amount(d.debt),
                fmt_amount(d.storno),
                fmt_amount(d.withheld),
                fmt_amount(d.net),
                fmt_amount(d.unwithheld),
            );
            self.at_table(N::AdvanceVacationDebt, T_TAXES, text);
        }

        for t in &taxes.employees {
            let income = t.accrued + t.other_accrued;
            if income.is_negative() {
                let emp = Employee::load(self.ctx, &t.employee)?;
                let name = &emp.name;
                let rest = -income;
                let rates = Rates::of_month(self.ctx, &self.doc.org, self.p)?;
                let rates = rates.of_person(self.ctx, &emp, self.p)?;
                let pdfo = rest.percent(rates.pdfo_percent_for(&emp), Rounding::Kopeck);
                let levy = rest.percent(rates.military_levy_rate, Rounding::Kopeck);
                let debt = t.to_pay - (t.accrued - t.pdfo - t.military_levy - t.deductions);
                let text = format!(
                    "{name}: сторно відпускних за дні, надані авансом, більше за нараховане в місяці звільнення на {}. У 4ДФ за цей місяць нарахований дохід, ПДФО і військовий збір — 0,00: податки з решти сторно програма не повертає. Борг працівника на дебеті 661 — {}, з нього податки, утримані в місяці відпустки, — {} (ПДФО {}, військовий збір {}), решта {} — отримане на руки. Програма сама цей борг не списує й не стягує. Коли працівник поверне гроші, 4ДФ місяця повернення покаже їх у графі 3 з мінусом",
                    fmt_amount(rest),
                    fmt_amount(debt),
                    fmt_amount(pdfo + levy),
                    fmt_amount(pdfo),
                    fmt_amount(levy),
                    fmt_amount(debt - pdfo - levy),
                );
                self.at_table(N::AdvanceVacationNegativeMonth, T_ACCRUALS, text);
            }
        }
        Ok(())
    }

    /// The pay for the first half of the month is more than the pay of the whole month.
    fn first_half_above_the_month(&mut self) -> Result<()> {
        for text in above_the_month(&self.env, self.p, &self.rows)? {
            self.at_table(N::FirstHalfAboveMonth, T_TAXES, text);
        }
        Ok(())
    }

    /// The salaries of a longer week whose schedule does not say what week they are set for.
    fn salaries_of_longer_week(&mut self) -> Result<()> {
        let employees: BTreeSet<Id> = self.rows.iter().map(|r| r.employee).collect();
        for text in salary_weeks_not_stated(&self.env, &employees, self.p.last_day())? {
            self.at_table(N::SalaryWeekNotStated, T_ACCRUALS, text);
        }
        Ok(())
    }

    /// A day off in an order that the timesheet does not confirm is not paid. The discrepancy is
    /// reported so that the primary documents are checked.
    fn weekends_out_of_timesheet(&mut self) -> Result<()> {
        for (r, sheet) in extra_work::unconfirmed_weekend(&self.env, self.p)? {
            let name = Employee::load(self.ctx, &r.employee)?.name;
            let text = format!(
                "{name}: за наказом «Робота понад норму» № {} — робота у вихідний день {} ({} год), але в табелі № {sheet} цього дня немає відпрацьованих годин (РВ). Оплату нараховано за табелем — цей день не оплачено (ст. 30 Закону «Про оплату праці», ст. 107 КЗпП). Перевірте первинні документи: якщо працівник працював, внесіть години в табель; якщо ні — скасуйте наказ",
                r.number,
                module_sdk_ledger::kernel::format_date_ua(r.date),
                r.hours.value().normalize()
            );
            self.at_table(N::ExtraWorkWeekendNotInTimesheet, T_ACCRUALS, text);
        }
        Ok(())
    }

    /// The absences «НЗ» of the timesheet are not paid: the accountant finds out the reason before
    /// the salary is paid.
    fn unexplained_absences(&mut self) -> Result<()> {
        let mut employees: Vec<Id> = Vec::new();
        for r in &self.rows {
            if !employees.contains(&r.employee) {
                employees.push(r.employee);
            }
        }
        for employee in employees {
            let Some(sheet) = self.env.sheet_hours(&employee, self.p)? else {
                continue;
            };
            if sheet.unexplained.is_empty() {
                continue;
            }
            let days: Vec<String> = sheet
                .unexplained
                .iter()
                .map(|d| module_sdk_ledger::kernel::format_date_ua(*d))
                .collect();
            let text = format!(
                "{}: у табелі № {} — нез'ясована неявка (НЗ) {}. За цей час оклад не нараховано. З'ясуйте причину: виправте код у табелі або введіть документ відсутності й перерахуйте нарахування",
                Employee::load(self.ctx, &employee)?.name,
                sheet.number,
                days.join(", ")
            );
            self.at_table(N::TimesheetUnexplainedAbsence, T_ACCRUALS, text);
        }
        Ok(())
    }

    /// Budget money for the Chornobyl leave is recognized in the month of the expense (Дт 377 Кт
    /// 718). The employer gets it on its calculation submitted to the body of the Pension Fund
    /// (Порядок № 936, п. 5, 6), so the accountant is reminded to file it.
    fn chornobyl_compensation(&mut self) -> Result<()> {
        let compensated: Amount = interim::load_month(self.ctx, &self.doc.org, self.p)?
            .iter()
            .filter(|d| d.vacation_kind.as_deref() == Some(CHORNOBYL_KIND))
            .flat_map(|d| d.rows.iter().map(|r| r.amount))
            .sum();
        if compensated.is_positive() {
            let text = format!(
                "«Чорнобильська» відпустка: компенсацію з державного бюджету визнано в цьому місяці — Дт 377 [Пенсійний фонд України] Кт 718 на відпускні {} і ЄСВ на них. Кошти надходять через орган ПФУ за розрахунком роботодавця: подайте його у строк, встановлений п. 6 Порядку № 936 (Закон № 796-XII, ст. 63)",
                fmt_amount(compensated)
            );
            self.at_table(N::ChornobylBudgetCompensation, T_ACCRUALS, text);
        }
        Ok(())
    }

    /// The annual limit of 240 000 € of a specialist of a Дія Сіті resident (ПКУ пп. 170.14¹.3).
    fn diia_city_limit(&mut self) -> Result<()> {
        let mut preferential: Vec<(Id, Amount)> = Vec::new();
        for r in &self.rows {
            let kind = self.env.kinds.require(&r.kind)?;
            if kind.diia_preferential && kind.pdfo {
                preferential.push((r.employee, r.amount));
            }
        }
        let warnings = limit_warnings(self.ctx, self.doc, self.p, &preferential, T_TAXES)?;
        self.out.notices(warnings);
        Ok(())
    }
}
