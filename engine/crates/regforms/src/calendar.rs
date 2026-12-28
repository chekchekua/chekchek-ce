//! The calendar of the reporting: the tax calendar of a payer of the single tax extended to every
//! organization — what to file and what to pay by which date.
//!
//! * **A report** — a registered form the organization files ([`crate::audience`]: by its profile
//!   with the tax status of the period; [`FormPackage::filed_for`]: the periods its module keeps),
//!   with the last day of filing of its package ([`FormPackage::deadlines_for`]: п. 49.18, 49.20
//!   ПКУ, the dated norms and the calendars of Держстат of the module that owns the form). Its
//!   state is the state of its filing in the journal of submissions ([`crate::filing`], the same
//!   for the grid of «Регламентована звітність» and the declaration document): «не вивантажено»,
//!   «XML вивантажено», «подано» (the receipt «прийнято», the mark the accountant puts by one press
//!   — [`crate::filing::mark`] — or the opening data) or «прострочено» (not exported and not filed
//!   after the last day). The forms whose module has a calendar of its own (the single tax, the
//!   local taxes: [`FormPackage::own_calendar`]) and the forms made for a document are not here.
//! * **A payment** — a tax a form declares ([`FormPackage::pays`]) with its last day of payment
//!   ([`PayTerm`]) and the sum from the books: accrued by the period — the credit of the account of
//!   the tax by its subconto `tax` less the debits that are no payment (a tax credit, a refund of
//!   the withheld) — in whole hryvnias for a form that declares it so (the profit tax:
//!   [`TaxPayment::whole_hryvnias`]) or as the rounded lines of the return make it (VAT:
//!   [`TaxPayment::declared`]), paid — the debits from the cash and the accounts (30, 31),
//!   allocated to the obligations in the order of their last days, as the tax calendar of a payer
//!   of the single tax does. Its state: «сплачено», «очікується», «прострочено».
//!
//!   A tax withheld from an income paid out is due with the payout (пп. 168.1.2, 168.1.4 ПКУ), so it
//!   has a line of its own for each such day ([`FormPackage::due_with_payouts`]); the last day of the
//!   return is for the tax of the income accrued and not paid (пп. 168.1.5).
//!
//!   A tax of a form filed for a quarter with its months (F0500111 of a ФОП-роботодавець) has a line
//!   for each month ([`FormPackage::pays_by_months`]).
//!
//! The deadlines of a module's own tax calendar ([`FormPackage::own_calendar`]: the single tax, the
//! levy and the ЄСВ of a ФОП) join the screen by the point [`crate::own_calendar::OwnCalendars`]
//! ([`all_lines`]); the panel takes them from the module itself, so [`lines`] is without them.
//!
//! **The horizon**: the last days of the current and the next month; a payment not made stays
//! overdue from 1 January of the previous year on (the tax calendar of a ФОП keeps the debt of the
//! previous year too). A report whose last day passed in one of the months before stays while it
//! still asks for something — «прострочено» (not exported, not filed) or «XML вивантажено» (its
//! receipt not marked) — or was marked filed in the window (the mark can be taken off where it was
//! put) — for as many months before the month of the window as the point [`OverdueReports`] says (3
//! months, a setting of the program); an older one is not in the calendar any more: the marks are
//! new, and every report of a base with history would be overdue («Обмеження»).
//!
//! **The panel «Потребує уваги»**: [`deadline_of`] makes a line not filed and not paid a deadline;
//! the source and the group «Строки звітів і податків» with the setting of how many days ahead (the
//! one of the whole panel, `review.attention_horizon_days`) are the module `statements`
//! (`mod-statements/src/review/calendar.rs`), and so is the setting of the months of
//! [`OverdueReports`]: a setting of the program is not read in the crate of the regulated reports
//! (`cargo xtask check-deps`, settings-scope), the module that keeps it contributes the point.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use engine::calendar::{FilingPeriod, NormCalendar, PaymentCount};
use engine::kinds::Tax;
use engine::prelude::*;
use engine::review::{Deadline, DeadlineAction};
use engine::typed::Kind;
use kernel::Year;
use schemars::JsonSchema;
use serde::Serialize;

use crate::declared::{DeclaredAmount, TaxReturn};
use crate::filing::{FilingBook, FilingKind, FilingState};
use crate::journal;
use crate::own_calendar::{OwnDue, OwnLine};
use crate::package::{FormPackage, PayTerm, PayoutTax, TaxPayment};
use crate::period::ReportPeriod;
use crate::registry::{self, RegisteredForm};

/// The code of the screen «Календар звітності» in «Звітність».
pub const SCREEN: &str = "reporting.calendar";

/// How many months an unfiled report stays in the calendar after the month of its last day (a
/// program setting, 3 months): a function of the module that keeps the setting
/// (`statements.calendar_overdue_months`). This crate reads no settings (settings-scope), so the
/// module contributes it; without a contribution there are none, and the calendar starts with the
/// current month.
pub type OverdueMonthsFn = std::sync::Arc<dyn Fn(&ReadCtx<'_>) -> Result<u32> + Send + Sync>;

/// The point of [`OverdueMonthsFn`] (`Optional`), declared by [`crate::RegformsModule`].
pub struct OverdueReports {
    pub months: OverdueMonthsFn,
}

// surface: the regforms point through which statements gives the number of months an unfiled report
// stays in the reporting calendar; regforms reads no program setting (settings-scope)
impl engine::app::Point for OverdueReports {
    type Item = OverdueReports;
    type Arity = engine::app::Optional;
    const NAME: &'static str = "regforms_overdue_reports";

    /// The function runs as the module that contributed it.
    fn scoped(
        item: std::sync::Arc<OverdueReports>,
        scope: engine::platform::acting::ModuleScope,
    ) -> std::sync::Arc<OverdueReports> {
        let months = std::sync::Arc::clone(&item.months);
        std::sync::Arc::new(OverdueReports {
            months: std::sync::Arc::new(move |ctx| scope.run(|| months(ctx))),
        })
    }
}

/// The earliest day from which a report due before the window start `from` is still in the
/// calendar: [`OverdueReports`] months before the month of `from`, but not before `floor` (the
/// first day of the years the calendar reads).
fn overdue_from(ctx: &ReadCtx<'_>, from: NaiveDate, floor: NaiveDate) -> Result<NaiveDate> {
    let months = match ctx.port::<OverdueReports>() {
        Some(p) => (p.months)(ctx)?,
        None => 0,
    };
    let months = i32::try_from(months)
        .map_err(|_| Error::internal("календар звітності: забагато місяців прострочених звітів"))?;
    Ok(Period::of(from)
        .add_months(-months)
        .first_day()
        .max(floor)
        .min(from))
}

/// What a line of the calendar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "RegformCalendarKind")]
pub enum LineKind {
    /// Подати звіт.
    File,
    /// Сплатити податок.
    Pay,
}

/// The state of a line on the business date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "RegformCalendarState")]
pub enum LineState {
    /// A report: no XML in the journal, not marked filed, the last day not passed.
    NotExported,
    /// A report: the XML is in the journal, its receipt not marked.
    Exported,
    /// A report: the receipt «прийнято» is marked, or the accountant marked it filed.
    Filed,
    /// A payment: nothing left to pay.
    Paid,
    /// A payment: the last day has not passed (including when nothing is accrued yet).
    Expected,
    /// After the last day: a report not exported and not filed, or a payment not made.
    Overdue,
    /// A payment: the return of the ended period declares a negative value, so there is nothing to
    /// pay (п. 200.1, 200.4 ПКУ).
    NothingToPay,
    /// A report of Держстат the organization does not file: not a respondent of its survey, the
    /// accountant switched the form off ([`crate::journal::set_form_filed`]).
    NotFiled,
}

impl LineState {
    /// The label of the state.
    pub fn label(self) -> &'static str {
        match self {
            LineState::NotExported => "не вивантажено",
            LineState::Exported => "XML вивантажено",
            LineState::Filed => "подано",
            LineState::Paid => "сплачено",
            LineState::Expected => "очікується",
            LineState::Overdue => "прострочено",
            LineState::NothingToPay => "платити нічого",
            LineState::NotFiled => "не подаємо",
        }
    }

    /// Nothing more to do.
    pub fn done(self) -> bool {
        matches!(
            self,
            LineState::Filed | LineState::Paid | LineState::NothingToPay | LineState::NotFiled
        )
    }
}

/// A line of the calendar.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformCalendarLine")]
pub struct CalendarLine {
    pub kind: LineKind,
    /// The form: the report to file, or the one that declares the tax; empty when the program has
    /// no such form.
    pub form: String,
    /// The line is of a module's own tax calendar (the taxes of a ФОП): its page has the details.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// «Податкова декларація з податку на додану вартість», «ПДВ».
    pub title: String,
    /// The reporting period of the form; of a payment, the period the tax is owed for (a month of the
    /// quarter of F0500111).
    pub period: ReportPeriod,
    pub period_label: String,
    /// The last day to file or to pay.
    pub due: NaiveDate,
    pub state: LineState,
    pub state_label: String,
    /// To whom and how the last day is counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Звіт: стан подання з журналу подань.
    // ([`crate::filing`]): the export day, the date and receipt of the filing, and whether the
    // accountant's mark can be removed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filing: Option<FilingState>,
    /// A report of Держстат: the accountant may switch the form off for the organization (filed
    /// only by a respondent of the survey) and back on.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub switchable: bool,
    /// A payment: the tax code from the catalog `tax`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tax: Option<String>,
    /// A payment: accrued by the period, paid of it, left to pay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accrued: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
    /// VAT: the negative value that the return of the ended period declares.
    // (the credit above the liabilities, with that of the earlier periods, п. 200.1, 200.4 ПКУ)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub negative_value: Option<Amount>,
}

/// The calendar window (horizon) on `today`: from the first day of its month to the last day of the
/// next one.
pub fn horizon(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let month = Period::of(today);
    (month.first_day(), month.next().last_day())
}

/// Who has lines of the forms in the calendar: a legal entity always, a ФОП as an employer or a VAT
/// payer (its own taxes are on the panel by the source of its module). The condition of the group on
/// the panel; the screen is for every organization.
pub fn applies() -> engine::Visibility {
    use engine::{ProfileFlag, Visibility};
    Visibility::any([
        Visibility::legal_entity(),
        Visibility::flag(ProfileFlag::VatPayer),
        Visibility::all([
            Visibility::flag(ProfileFlag::HasEmployees),
            Visibility::flag(ProfileFlag::SingleTax1).not(),
        ]),
    ])
}

/// A form the organization files for a period, with its last day of filing.
struct Filing {
    form: std::sync::Arc<RegisteredForm>,
    period: ReportPeriod,
    nominal: NaiveDate,
    submit: NaiveDate,
}

/// The periods of a form's period kinds that end in `years`, ordered by end date.
fn periods_of(p: &FormPackage, years: std::ops::RangeInclusive<i32>) -> Vec<ReportPeriod> {
    let mut out = Vec::new();
    for y in years {
        let Ok(year) = Year::new(y) else {
            continue;
        };
        for kind in &p.period_kinds {
            match kind {
                kernel::TaxPeriodKind::Month => out.extend(
                    kernel::Month::all().map(|m| ReportPeriod::month(Period::from_parts(year, m))),
                ),
                kernel::TaxPeriodKind::Quarter => out.extend(
                    kernel::Month::all()
                        .map(|m| Period::from_parts(year, m))
                        .filter(|m| m.is_quarter_end())
                        .map(ReportPeriod::quarter_of),
                ),
                kernel::TaxPeriodKind::HalfYear => out.push(ReportPeriod::half_year(year)),
                kernel::TaxPeriodKind::NineMonths => out.push(ReportPeriod::nine_months(year)),
                kernel::TaxPeriodKind::Year => out.push(ReportPeriod::year(year)),
            }
        }
    }
    out.sort_by_key(|p| (p.last_day(), p.first_day()));
    out
}

/// Everything the calendar of `org` reads once.
struct Books<'c> {
    ctx: &'c ReadCtx<'c>,
    org: Id,
    profile: Option<engine::sections::OrgProfile>,
    start: Option<NaiveDate>,
    cal: NormCalendar,
    count: PaymentCount,
    statuses: BTreeMap<i32, Vec<Vec<engine::tax_profile::DatedTaxStatus>>>,
}

impl<'c> Books<'c> {
    fn load(
        ctx: &'c ReadCtx<'c>,
        org: &Id,
        years: std::ops::RangeInclusive<i32>,
        on: NaiveDate,
    ) -> Result<Self> {
        let mut statuses = BTreeMap::new();
        for y in years {
            statuses.insert(
                y,
                engine::tax_profile::history::statuses_by_month(ctx, org, y)?,
            );
        }
        Ok(Books {
            ctx,
            org: *org,
            profile: ctx.org_profile(org)?,
            start: engine::closing::accounting_start(ctx, org)?,
            cal: NormCalendar::load(ctx)?,
            count: PaymentCount::of_policy(&ctx.policy(org, on)?)?,
            statuses,
        })
    }

    /// Whether the organization files the form `f` for `period`: its profile with the tax status
    /// of the period (the rule of `regforms.form.list`), then the rule of its module.
    fn files(&self, f: &RegisteredForm, period: &ReportPeriod) -> Result<bool> {
        if let Some(profile) = &self.profile {
            let year = period.year_of().get();
            // A year with no statuses read predates the books: its periods have no status.
            let by_month: &[_] = match self.statuses.get(&year) {
                Some(months) => months,
                None => &[],
            };
            let infos = crate::usecases::form_list::statuses_of(*period, by_month);
            let statuses: Vec<crate::audience::StatusInPeriod<'_>> = infos
                .iter()
                .map(|s| crate::audience::StatusInPeriod {
                    tax_system: &s.tax_system,
                    vat_payer: s.vat_payer,
                })
                .collect();
            if crate::audience::filed_by(&f.package, profile, &statuses).is_err() {
                return Ok(false);
            }
        }
        f.package.files_period(self.ctx, &self.org, period)
    }

    /// The calendar forms that the organization files, with their periods ending in `years`.
    ///
    /// Only what the calendar may show: reports whose last day falls in `from..=to` and taxes whose
    /// last payment day is `debts_from` or later; periods not ended by `to` are not due yet, except
    /// one whose taxes are paid by its months.
    fn filings(
        &self,
        years: std::ops::RangeInclusive<i32>,
        from: NaiveDate,
        debts_from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<Filing>> {
        let mut out = Vec::new();
        for f in registry::all(self.ctx) {
            let p = &f.package;
            if p.own_calendar || p.per_document.is_some() || p.no_deadline {
                continue;
            }
            for period in periods_of(p, years.clone()) {
                let by_months = p.payments.iter().any(|pay| pay.by_months);
                let begun = by_months && period.first_day() <= to;
                if (period.last_day() > to && !begun) || p.applies_to(&period).is_err() {
                    continue;
                }
                let Some(d) = p.deadlines_for(self.ctx, &self.cal, &period)? else {
                    continue;
                };
                let filing = Filing {
                    form: std::sync::Arc::clone(&f),
                    period,
                    nominal: d.nominal,
                    submit: d.submit,
                };
                let mut wanted = (from..=to).contains(&filing.submit);
                for pay in &p.payments {
                    for part in pay.periods_of(&period) {
                        wanted = wanted || self.pay_due(&filing, pay, &part)? >= debts_from;
                    }
                }
                if wanted && self.files(&f, &period)? {
                    out.push(filing);
                }
            }
        }
        Ok(out)
    }

    /// The last day of payment of `payment` declared by the form for `filing`'s period, for the
    /// part `part` of it ([`TaxPayment::periods_of`]).
    fn pay_due(
        &self,
        filing: &Filing,
        payment: &TaxPayment,
        part: &ReportPeriod,
    ) -> Result<NaiveDate> {
        let end = part.last_day();
        match payment.term {
            PayTerm::AfterFiling => {
                // A month of a quarterly form is paid in the terms of a monthly period (пп. 168.1.5
                // ПКУ): counted from the last day of filing for a month (пп. 49.18.1).
                let nominal = if payment.by_months {
                    let days = self.cal.filing_days(FilingPeriod::Month, end)?.get();
                    kernel::dates::add_days(end, days)
                } else {
                    filing.nominal
                };
                Ok(self.cal.filing_deadlines(nominal, self.count)?.pay)
            }
            PayTerm::DayOfNextMonth(norm) => {
                let month = Period::of(end).next();
                let day = norm.on(self.ctx, end)?;
                let last = month.last_day();
                let nominal = NaiveDate::from_ymd_opt(
                    chrono::Datelike::year(&last),
                    chrono::Datelike::month(&last),
                    day.min(chrono::Datelike::day(&last)),
                )
                .ok_or_else(|| {
                    Error::internal(format!("норма «{}»: числа {day} немає", norm.code()))
                })?;
                Ok(self.cal.next_working_day(nominal))
            }
        }
    }
}

/// Whether `corr`, the account on the other side, is cash or a bank account: a debit of the tax
/// account against it is a payment, a credit a refund.
fn is_money(corr: &str) -> bool {
    corr.starts_with(engine::accounts::acc::CASH.code())
        || corr.starts_with(engine::accounts::acc::BANK_ACCOUNTS.code())
}

/// Accruals (by the first day of the month) and payments of a tax of `org` from `from` to `to`,
/// from one aggregated query of the turnovers of its account by subconto `tax`.
fn tax_turnovers(
    ctx: &ReadCtx<'_>,
    org: &Id,
    account: &str,
    tax: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<(BTreeMap<NaiveDate, Amount>, Amount)> {
    let q = CorrQuery::new(account, from, to)
        .sub(0, tax)
        .periodicity(Periodicity::Month);
    let mut accrued: BTreeMap<NaiveDate, Amount> = BTreeMap::new();
    let mut paid = Amount::ZERO;
    for r in ctx.corr_turnovers_by_subconto(org, &q)? {
        if is_money(&r.corr) {
            paid += r.dr - r.cr;
            continue;
        }
        let month = r
            .period
            .ok_or_else(|| Error::internal("календар звітності: обороти за місяцями без місяця"))?;
        *accrued.entry(month).or_default() += r.cr - r.dr;
    }
    Ok((accrued, paid))
}

/// A tax of the catalog `tax` with its account.
struct TaxItem {
    id: Id,
    name: String,
    code: &'static str,
    account: String,
}

fn tax_item(
    ctx: &ReadCtx<'_>,
    tax: engine::accounting::catalogs::Predefined<Tax>,
) -> Result<Option<TaxItem>> {
    let Some(item) = ctx.catalog_by_code(<Tax as Kind>::CODE, tax.code())? else {
        return Ok(None);
    };
    // The account read is the card's; a broken card is an error, not «no tax».
    let account = engine::core_catalogs::tax_account(&item)?;
    Ok(Some(TaxItem {
        id: item.id,
        name: item.name.clone(),
        code: tax.code(),
        account,
    }))
}

/// The state of a line of a report on `today` from the state of its filing: filed, exported,
/// else overdue after the last day `submit`.
fn report_state(filing: &FilingState, submit: NaiveDate, today: NaiveDate) -> LineState {
    match filing.state() {
        FilingKind::Filed => LineState::Filed,
        FilingKind::Exported => LineState::Exported,
        FilingKind::NotFiled | FilingKind::Rejected | FilingKind::BeforeStart => {
            if submit < today {
                LineState::Overdue
            } else {
                LineState::NotExported
            }
        }
    }
}

/// The calendar lines of `org` due in `from..=to`, ordered by last day. Also included: unpaid
/// payments since 1 January of the year before `from`, and unfiled reports (overdue, or exported
/// without a receipt) from the [`OverdueReports`] months before the month of `from`.
pub fn lines(
    ctx: &engine::ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<CalendarLine>> {
    let today = ctx.today();
    let debts_from = debts_from(from)?;
    // Periods whose deadlines may fall in the window: a year's period ends before its last day (60
    // days, 28 February), so take the years of the window and the year before.
    let years = (Year::of(debts_from).get() - 1)..=Year::of(to).get();
    let reports_from = overdue_from(ctx, from, debts_from)?;
    let books = Books::load(ctx, org, years.clone(), to)?;
    let filings = books.filings(years, reports_from, debts_from, to)?;
    let book: FilingBook = crate::filing::book(ctx, org)?;
    let off = journal::forms_not_filed(ctx, org)?;
    let mut out = Vec::new();
    for f in &filings {
        let p = &f.form.package;
        // A period ended before the start of accounting is not the program's to file.
        if books.start.is_some_and(|s| f.period.last_day() < s) {
            continue;
        }
        if !(reports_from..=to).contains(&f.submit) {
            continue;
        }
        let filing = book.state(&p.code, &f.period, None);
        let mut state = report_state(&filing, f.submit, today);
        let switchable = p.format == crate::format::XmlFormat::Derzhstat;
        if switchable && off.contains(&p.code) && state != LineState::Filed {
            state = LineState::NotFiled;
        }
        // A report due before the window stays while it still needs action: neither filed nor
        // exported (overdue), or exported without the receipt marked; a report filed in the window
        // also stays, so the mark put on it here can be removed here.
        let filed_in_window = state == LineState::Filed
            && filing.filed_on().is_some_and(|d| (from..=to).contains(&d));
        if f.submit < from
            && !matches!(state, LineState::Overdue | LineState::Exported)
            && !filed_in_window
        {
            continue;
        }
        out.push(CalendarLine {
            kind: LineKind::File,
            own: false,
            form: p.code.clone(),
            title: p.title.clone(),
            period: f.period,
            period_label: f.period.label(),
            due: f.submit,
            state,
            state_label: state.label().to_string(),
            note: p.deadline_note_for(ctx, &books.cal, &f.period)?,
            filing: Some(filing),
            switchable,
            tax: None,
            accrued: None,
            paid: None,
            balance: None,
            negative_value: None,
        });
    }
    let window = Window {
        from,
        to,
        debts_from,
        today,
    };
    out.extend(payments(&books, &filings, window)?);
    sort(&mut out);
    Ok(out)
}

fn sort(lines: &mut [CalendarLine]) {
    lines.sort_by(|a, b| {
        a.due
            .cmp(&b.due)
            .then((a.kind == LineKind::Pay).cmp(&(b.kind == LineKind::Pay)))
            .then(a.period.last_day().cmp(&b.period.last_day()))
            .then(a.form.cmp(&b.form))
            .then(a.title.cmp(&b.title))
    });
}

/// [`lines`] with the lines of the modules' own calendars, by the same window and states: every
/// deadline of the organization on one screen, with one count of the overdue.
pub fn all_lines(
    ctx: &engine::ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<CalendarLine>> {
    let mut out = lines(ctx, org, from, to)?;
    let window = Window {
        from,
        to,
        debts_from: debts_from(from)?,
        today: ctx.today(),
    };
    let reports_from = overdue_from(ctx, from, window.debts_from)?;
    let book = crate::filing::book(ctx, org)?;
    for own in crate::own_calendar::lines(ctx, org, window.debts_from, to)? {
        out.extend(match own.what {
            OwnDue::Report => own_report(own, &book, window, reports_from),
            OwnDue::Tax { .. } => own_payment(own, window),
        });
    }
    sort(&mut out);
    Ok(out)
}

/// Unpaid taxes stay in the calendar from 1 January of the year before `from`.
fn debts_from(from: NaiveDate) -> Result<NaiveDate> {
    Year::of(from)
        .prev()
        .map(Year::first_day)
        .ok_or_else(|| Error::internal("календар звітності: рік поза календарем"))
}

/// The line of a report of a module's own calendar. Without a form in the program nothing tells that
/// it is filed: the line is a reminder until its last day.
fn own_report(
    own: OwnLine,
    book: &FilingBook,
    window: Window,
    reports_from: NaiveDate,
) -> Option<CalendarLine> {
    if !(reports_from..=window.to).contains(&own.due) {
        return None;
    }
    let (state, filing) = match own.form {
        Some(form) => {
            let filing = book.state(form, &own.period, None);
            (report_state(&filing, own.due, window.today), Some(filing))
        }
        None if own.due < window.today => return None,
        None => (LineState::Expected, None),
    };
    let filed_in_window = state == LineState::Filed
        && filing
            .as_ref()
            .and_then(FilingState::filed_on)
            .is_some_and(|d| (window.from..=window.to).contains(&d));
    let waits = matches!(state, LineState::Overdue | LineState::Exported);
    if own.due < window.from && !waits && !filed_in_window {
        return None;
    }
    Some(CalendarLine {
        filing,
        ..own.line(LineKind::File, state)
    })
}

/// The note of a tax whose amount may still change.
const ESTIMATED: &str = "попередньо: не всі місяці періоду закрито";

/// The line of a tax of a module's own calendar.
fn own_payment(own: OwnLine, window: Window) -> Option<CalendarLine> {
    let OwnDue::Tax {
        code,
        accrued,
        paid,
        estimated,
    } = own.what
    else {
        return None;
    };
    let balance = accrued - paid;
    let state = payment_state(accrued, balance, own.due, window, false)?;
    Some(CalendarLine {
        tax: Some(code.to_string()),
        accrued: Some(accrued),
        paid: Some(paid),
        balance: Some(balance),
        note: (estimated && balance.is_positive()).then(|| ESTIMATED.to_string()),
        ..own.line(LineKind::Pay, state)
    })
}

/// The days the calendar looks at.
#[derive(Clone, Copy)]
struct Window {
    from: NaiveDate,
    to: NaiveDate,
    /// Unpaid payments are shown from this day on.
    debts_from: NaiveDate,
    today: NaiveDate,
}

/// The note of a tax due with the payout of its income.
const DUE_WITH_PAYOUT: &str =
    "податок з виплаченого доходу — строк дня виплати (пп. 168.1.2, 168.1.4 ПКУ)";

/// A tax obligation: the filing of the form that declares it, the period it is owed for and its last
/// payment day.
#[derive(Clone, Copy)]
struct Obligation<'f> {
    filing: &'f Filing,
    period: ReportPeriod,
    due: NaiveDate,
    /// The part of the declared tax due by that day.
    to_pay: Amount,
    /// The tax of an income paid out, due with the payout.
    with_payout: bool,
    declared: DeclaredAmount,
    /// The period has ended, so its return can be made.
    ended: bool,
}

/// The taxes due with the payouts of the income ([`FormPackage::due_with_payouts`]).
fn taxes_of_payouts(books: &Books<'_>, filings: &[Filing]) -> Result<Vec<PayoutTax>> {
    // Two versions of one report have one rule, and it gives the whole history.
    match filings
        .iter()
        .find(|f| f.form.package.payout_taxes.is_some())
    {
        Some(f) => f.form.package.taxes_of_payouts(books.ctx, &books.org),
        None => Ok(Vec::new()),
    }
}

/// The tax of one series: what the payouts of each month have to transfer, by the last day.
type OfPayouts = BTreeMap<Period, BTreeMap<NaiveDate, Amount>>;

fn payouts_of_tax(of: &[PayoutTax], tax: &str) -> OfPayouts {
    let mut out = OfPayouts::new();
    for p in of.iter().filter(|p| p.tax.code() == tax) {
        *out.entry(p.month).or_default().entry(p.due).or_default() += p.amount;
    }
    out
}

/// The payment lines of the taxes the forms of `filings` declare.
fn payments(books: &Books<'_>, filings: &[Filing], window: Window) -> Result<Vec<CalendarLine>> {
    // The taxes, each with the forms that declare it (two versions of one report, J0500110 and
    // J0500111, declare the same taxes for their periods).
    let mut taxes: Vec<engine::accounting::catalogs::Predefined<Tax>> = Vec::new();
    for pay in filings.iter().flat_map(|f| &f.form.package.payments) {
        if !taxes.iter().any(|t| t.code() == pay.tax.code()) {
            taxes.push(pay.tax);
        }
    }

    let of_payouts = taxes_of_payouts(books, filings)?;
    let mut out = Vec::new();
    for tax in taxes {
        let Some(item) = tax_item(books.ctx, tax)? else {
            continue;
        };
        let mut series: Vec<(&Filing, &TaxPayment)> = filings
            .iter()
            .filter_map(|f| {
                let pay = f
                    .form
                    .package
                    .payments
                    .iter()
                    .find(|p| p.tax.code() == tax.code())?;
                Some((f, pay))
            })
            .collect();
        series.sort_by_key(|(f, _)| f.period.last_day());
        let with_payouts = payouts_of_tax(&of_payouts, tax.code());
        out.extend(payments_of_tax(
            books,
            &item,
            (&series, &with_payouts),
            window,
        )?);
    }
    Ok(out)
}

/// The payment lines of one tax, for the filings of `series` in the order of their periods. The
/// payments cover the oldest debt first.
fn payments_of_tax(
    books: &Books<'_>,
    tax: &TaxItem,
    (series, with_payouts): (&[(&Filing, &TaxPayment)], &OfPayouts),
    window: Window,
) -> Result<Vec<CalendarLine>> {
    let (Some((first, first_pay)), Some((last, _))) = (series.first(), series.last()) else {
        return Ok(Vec::new());
    };
    // The accruals are kept by the month, so the period of a payer registered within a month starts
    // with that month here: before the registration there is nothing to accrue.
    let first_day = first
        .form
        .package
        .first_day_of(books.ctx, &books.org, &first.period)?;
    let first_start = Period::of(first_day).first_day();
    // Turnovers are read from the start of the books (the opening balances are dated the day before
    // it); for a database without an accounting start, they are read from the first period of the
    // series.
    let since = match books.start {
        Some(start) => kernel::dates::add_days(start, -1).min(first_start),
        None => first_start,
    };
    let until = window.to.max(last.period.last_day());
    let (mut accrued_by_month, mut paid) =
        tax_turnovers(books.ctx, &books.org, &tax.account, &tax.id, since, until)?;
    declare_moved(books, series, &mut accrued_by_month, (since, until))?;

    // What was accrued before the first period of the series is owed first: the payments cover it
    // before any line.
    let accrued_before: Amount = accrued_by_month.range(..first_start).map(|(_, a)| *a).sum();
    let before = DeclaredAmount::before_the_first(first_pay, accrued_before);
    paid -= covered(paid, before.to_pay());

    let mut obligations = obligations(
        books,
        (series, with_payouts),
        &accrued_by_month,
        (first_start, before),
        window.today,
    )?;
    obligations.sort_by_key(|o| o.due);
    Ok(obligations
        .iter()
        .filter_map(|o| {
            let covered = covered(paid, o.to_pay);
            paid -= covered;
            payment_line(tax, o, covered, window)
        })
        .collect())
}

/// Moves the accruals that the return declares in another month than their entries
/// ([`crate::package::MovedAccruals`]) to the month of the return: the payer pays the sum of the
/// return (п. 57.1 ПКУ). The forms of a series give one rule, asked once for the whole time.
fn declare_moved(
    books: &Books<'_>,
    series: &[(&Filing, &TaxPayment)],
    accrued_by_month: &mut BTreeMap<NaiveDate, Amount>,
    span: (NaiveDate, NaiveDate),
) -> Result<()> {
    let Some((filing, pay)) = series.iter().find(|(_, pay)| pay.moved.is_some()) else {
        return Ok(());
    };
    let package = &filing.form.package;
    for moved in package.moved_accruals(books.ctx, &books.org, pay, span)? {
        for (day, net) in [(moved.booked, -moved.net), (moved.declared, moved.net)] {
            let month = Period::of(day).first_day();
            *accrued_by_month.entry(month).or_default() += net;
        }
    }
    Ok(())
}

/// What of `owed` the payments `paid` cover.
fn covered(paid: Amount, owed: Amount) -> Amount {
    paid.min_of(owed).max_of(Amount::ZERO)
}

/// Of the tax `to_pay` of `period`, the parts due with the payouts of its income, by the last day.
fn due_with_payouts(
    of: &OfPayouts,
    period: &ReportPeriod,
    to_pay: Amount,
) -> Vec<(NaiveDate, Amount)> {
    let months = Period::of(period.first_day())..=Period::of(period.last_day());
    let mut left = to_pay;
    let mut out = Vec::new();
    for (due, amount) in of.range(months).flat_map(|(_, by_day)| by_day) {
        let part = covered(left, *amount);
        if !part.is_zero() {
            left -= part;
            out.push((*due, part));
        }
    }
    out
}

impl<'f> Obligation<'f> {
    /// The obligations of the period of the return: the tax is due with the payouts of its income,
    /// the rest by the term of the return.
    fn by_payouts(self, with_payouts: &OfPayouts) -> Vec<Obligation<'f>> {
        let payouts = due_with_payouts(with_payouts, &self.period, self.to_pay);
        let left = self.to_pay - payouts.iter().map(|(_, part)| *part).sum::<Amount>();
        let mut out: Vec<Obligation<'f>> = payouts
            .into_iter()
            .map(|(due, to_pay)| Obligation {
                due,
                to_pay,
                with_payout: true,
                ..self
            })
            .collect();
        // Otherwise everything of the period is due with the payouts.
        if !left.is_zero() || self.to_pay.is_zero() {
            out.push(Obligation {
                to_pay: left,
                ..self
            });
        }
        out
    }
}

/// The obligations of the series: the first period runs from the day it starts, with what was owed
/// before it, and each other one from the end of the previous one (a cumulative
/// return pays for the quarter, a monthly one for the month); a negative net (a tax credit above
/// the liabilities) carries into the next period.
fn obligations<'f>(
    books: &Books<'_>,
    (series, with_payouts): (&[(&'f Filing, &TaxPayment)], &OfPayouts),
    accrued_by_month: &BTreeMap<NaiveDate, Amount>,
    (first_start, before): (NaiveDate, DeclaredAmount),
    today: NaiveDate,
) -> Result<Vec<Obligation<'f>>> {
    let mut out = Vec::with_capacity(series.len());
    let mut carried = before.carried();
    let mut from = first_start;
    for (filing, pay) in series {
        for period in pay.periods_of(&filing.period) {
            let end = period.last_day();
            let accrued: Amount = accrued_by_month.range(from..=end).map(|(_, a)| *a).sum();
            let of = TaxReturn {
                org: &books.org,
                package: &filing.form.package,
                period: &period,
                pay,
                ended: end < today,
            };
            let declared = DeclaredAmount::of_return(books.ctx, &of, accrued, carried)?;
            carried = declared.carried();
            from = kernel::dates::next_day(end);
            let whole = Obligation {
                filing,
                period,
                due: books.pay_due(filing, pay, &period)?,
                to_pay: declared.to_pay(),
                with_payout: false,
                declared,
                ended: end < today,
            };
            out.extend(whole.by_payouts(with_payouts));
        }
    }
    Ok(out)
}

/// The state of a tax due on `due`; `None` if the window does not show it: outside its days (an
/// overdue debt is shown for longer) and a past tax with nothing accrued. `nothing_to_pay`: the
/// return of the period has a negative value.
fn payment_state(
    accrued: Amount,
    balance: Amount,
    due: NaiveDate,
    window: Window,
    nothing_to_pay: bool,
) -> Option<LineState> {
    let past = due < window.today;
    let state = if accrued.is_zero() {
        if past {
            // Nothing accrued, nothing to be late with.
            return None;
        }
        if nothing_to_pay {
            LineState::NothingToPay
        } else {
            LineState::Expected
        }
    } else if !balance.is_positive() {
        LineState::Paid
    } else if past {
        LineState::Overdue
    } else {
        LineState::Expected
    };

    let in_window = (window.from..=window.to).contains(&due);
    let old_debt = state == LineState::Overdue && (window.debts_from..window.from).contains(&due);
    (in_window || old_debt).then_some(state)
}

/// The line of an obligation of which `covered` is paid; none outside the window (an overdue debt
/// is shown for longer) and for a past period with nothing accrued.
fn payment_line(
    tax: &TaxItem,
    o: &Obligation<'_>,
    covered: Amount,
    window: Window,
) -> Option<CalendarLine> {
    let accrued = o.to_pay;
    let balance = accrued - covered;
    // Only the VAT return has a negative value; the debit of another tax is an overpayment.
    let negative_value = Some(-o.declared.carried())
        .filter(|v| o.ended && v.is_positive() && tax.code == Tax::VAT.code());
    let state = payment_state(accrued, balance, o.due, window, negative_value.is_some())?;
    Some(CalendarLine {
        kind: LineKind::Pay,
        own: false,
        form: o.filing.form.package.code.clone(),
        title: tax.name.clone(),
        period: o.period,
        period_label: o.period.label(),
        due: o.due,
        state,
        state_label: state.label().to_string(),
        note: if o.with_payout {
            Some(DUE_WITH_PAYOUT.to_string())
        } else {
            negative_value.map(|v| {
                format!("Декларація за період дає від'ємне значення {}: платити нічого (п. 200.1, 200.4 ПКУ)", kernel::format_amount_ua(v))
            })
        },
        filing: None,
        switchable: false,
        tax: Some(tax.code.to_string()),
        accrued: Some(accrued),
        paid: Some(covered),
        balance: Some(balance),
        negative_value,
    })
}

/// What identifies a deadline among the calendar lines (`Deadline::key`): the report or the tax of
/// one period.
#[derive(Serialize)]
struct DeadlineKey<'a> {
    form: &'a str,
    period: String,
    tax: Option<&'a str>,
    /// The last day of a tax due with a payout: a period may have several.
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<NaiveDate>,
}

/// The facts about a line that the panel shows next to it (`Deadline::details`).
#[derive(Serialize)]
struct DeadlineDetails<'a> {
    form: &'a str,
    state: LineState,
    accrued: Option<Amount>,
    paid: Option<Amount>,
    balance: Option<Amount>,
}

/// A plain struct as JSON.
fn to_value<T: Serialize>(v: &T) -> Result<serde_json::Value> {
    serde_json::to_value(v).map_err(|e| Error::internal(format!("рядок календаря звітності: {e}")))
}

/// A line's deadline for the «Потребує уваги» panel: none for what is done (filed, paid, not filed
/// by the organization) and for a tax with nothing to pay.
pub fn deadline_of(l: &CalendarLine) -> Result<Option<Deadline>> {
    if l.state.done() {
        return Ok(None);
    }
    // A tax with nothing accrued for its period means nothing to pay (п. 57.1 ПКУ: the amount on
    // the return is paid): the calendar shows it, but the panel gives no reminder.
    if l.kind == LineKind::Pay && !l.balance.is_some_and(|b| b.is_positive()) {
        return Ok(None);
    }
    let (action, code, what) = match l.kind {
        LineKind::File => (
            DeadlineAction::File,
            "report",
            format!("{} за {} — {}", l.title, l.period_label, l.state_label),
        ),
        LineKind::Pay => (
            DeadlineAction::Pay,
            "payment",
            format!("Сплатити {} за {}", l.title, l.period_label),
        ),
    };
    let mut d = Deadline::new(code, action, what, l.due)
        .key(to_value(&DeadlineKey {
            form: &l.form,
            period: l.period.to_string(),
            tax: l.tax.as_deref(),
            due: (l.note.as_deref() == Some(DUE_WITH_PAYOUT)).then_some(l.due),
        })?)
        .details(to_value(&DeadlineDetails {
            form: &l.form,
            state: l.state,
            accrued: l.accrued,
            paid: l.paid,
            balance: l.balance,
        })?)
        .requires_code(crate::access::perm(&l.form, crate::access::VIEW));
    d = d.period(l.period.to_string());
    if let Some(note) = &l.note {
        d = d.why(note.clone());
    }
    if let Some(b) = l.balance
        && b.is_positive()
    {
        d = d.amount(b);
    }
    if l.state == LineState::Overdue {
        d = d.overdue();
    }
    Ok(Some(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn the_horizon_is_the_current_and_the_next_month() {
        assert_eq!(horizon(d("2026-12-04")), (d("2026-12-01"), d("2027-01-31")));
        assert_eq!(horizon(d("2026-01-31")), (d("2026-01-01"), d("2026-02-28")));
    }

    fn line(kind: LineKind, state: LineState) -> CalendarLine {
        CalendarLine {
            kind,
            own: false,
            form: "S0301016".into(),
            title: "№ 1-ПВ (місячна) «Звіт із праці»".into(),
            period: ReportPeriod::parse("2026-11").unwrap(),
            period_label: "листопад 2026".into(),
            due: d("2026-12-07"),
            state,
            state_label: state.label().into(),
            note: None,
            filing: None,
            switchable: false,
            tax: None,
            accrued: None,
            paid: None,
            balance: None,
            negative_value: None,
        }
    }

    /// `review_sources_complete`: the deadline holds everything the line says; a filed report and a
    /// paid tax give no deadline.
    #[test]
    fn every_field_of_a_line_is_in_the_deadline() {
        let d1 = deadline_of(&line(LineKind::File, LineState::NotExported))
            .unwrap()
            .unwrap();
        let v = serde_json::to_value(&d1).unwrap().to_string();
        for needle in [
            "S0301016",
            "2026-11",
            "2026-12-07",
            "1-ПВ",
            "не вивантажено",
            "FILE",
        ] {
            assert!(v.contains(needle), "«{needle}» is lost: {v}");
        }
        assert!(
            deadline_of(&line(LineKind::File, LineState::Filed))
                .unwrap()
                .is_none()
        );
        assert!(
            deadline_of(&line(LineKind::Pay, LineState::Paid))
                .unwrap()
                .is_none()
        );
        // Nothing accrued for the period: in the calendar, not on the panel (п. 57.1 ПКУ).
        let mut nothing = line(LineKind::Pay, LineState::Expected);
        nothing.balance = Some(Amount::ZERO);
        assert!(deadline_of(&nothing).unwrap().is_none());
        let mut pay = line(LineKind::Pay, LineState::Overdue);
        pay.tax = Some("vat".into());
        pay.title = "ПДВ".into();
        pay.accrued = Some(Amount::from_int(1_000));
        pay.paid = Some(Amount::from_int(400));
        pay.balance = Some(Amount::from_int(600));
        let d2 = deadline_of(&pay).unwrap().unwrap();
        let v = serde_json::to_value(&d2).unwrap().to_string();
        for needle in ["vat", "600", "400", "1000", "PAY", "OVERDUE"] {
            assert!(v.contains(needle), "«{needle}» is lost: {v}");
        }
        assert_ne!(
            serde_json::to_value(&d1).unwrap()["key"],
            serde_json::to_value(&d2).unwrap()["key"]
        );
    }

    #[test]
    fn a_debit_from_the_money_is_a_payment() {
        assert!(is_money("311"));
        assert!(is_money("301"));
        assert!(!is_money("644"));
        assert!(!is_money("661"));
        assert!(!is_money("00"));
    }
}
