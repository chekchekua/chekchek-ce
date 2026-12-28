//! An open month that an update of the program leaves on the former calculation, because the report
//! for its period has been exported ([`crate::rule_start`]).
//!
//! A report exported before the update may be filed already: the program sees only its file. So a
//! changed rule starts after the period of the exported report, and an open month of that period
//! goes on by the former rule. If the file was made only to look at, this is not what the
//! accountant wants, and it must not happen in silence:
//!
//! * [`Held::of`] says, for an open month, which rules do not act yet, because of which exported
//!   reports, and in what words ([`HeldMonth::text`]): the month, its preview and its closing show
//!   it;
//! * [`compare`] closes the month twice in probes, by the rules in force and by the new ones, and
//!   says what entries differ;
//! * [`apply`] starts the new rules from the month the accountant names («Файл вивантажено лише для
//!   перевірки»). It touches neither the journal of the reports nor the closed months, and it is
//!   refused for a report marked as filed (п. 50.1 ПКУ: an error of a filed report is corrected by
//!   an amending one).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::{Id, Period, dates, format_date_ua};
use serde::Serialize;

use super::hooks::GivenReport;
use super::impact::{StepEntries, StepImpact, TbChange, TbFigures};
use super::orchestrator::{
    ClosingState, PeriodRow, check_previewable, ensure_org, failure_cause, load_rows, run_month,
};
use crate::accounting::format::period_title;
use crate::audit::AuditEntity;
use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::rule_start::{self, ChangedRule, ChangedRules, GivenIn};

/// A changed rule that does not act in the month yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ClosingHeldRule")]
pub struct HeldRule {
    pub code: String,
    /// What the program would do by it.
    pub change: String,
}

/// An exported report that keeps open months on the former calculation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ClosingHoldingReport")]
pub struct HoldingReport {
    pub form: String,
    pub title: String,
    pub period: String,
    /// The day of its last file.
    pub exported_on: Option<NaiveDate>,
}

/// Why an open month goes on by the former calculation after an update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ClosingHeldMonth")]
pub struct HeldMonth {
    pub rules: Vec<HeldRule>,
    /// The reports the decision to start the new rules from `from` is about: of every rule it
    /// starts, so also one that keeps only a later month.
    pub reports: Vec<HoldingReport>,
    /// The earliest open month the reports keep: the new calculation may start from it
    /// (`closing.newRules.apply`), so that a quarter is not counted in two ways.
    pub from: Period,
    /// The last month they keep.
    pub through: Period,
    /// The whole notice.
    pub text: String,
}

/// A rule that starts after an exported report.
struct Later {
    rule: ChangedRule,
    /// The last day of the former rule.
    through: NaiveDate,
    /// The last day of the reports of the rule that are filed.
    filed: Option<NaiveDate>,
    /// The reports of the rule that are only exported.
    exported: Vec<GivenReport>,
}

impl Later {
    /// Whether an exported report alone keeps `month` on the former rule.
    fn holds(&self, month: Period) -> bool {
        let day = month.last_day();
        self.through >= day
            && self.filed.is_none_or(|filed| filed < day)
            && self.exported.iter().any(|r| r.end >= day)
    }

    /// Whether a filed report keeps `month` on the former rule.
    fn filed_over(&self, month: Period) -> bool {
        let day = month.last_day();
        self.through >= day && self.filed.is_some_and(|filed| filed >= day)
    }

    /// The first month from `from` on that an exported report alone keeps: after the period of a
    /// filed report of the rule, which stays on the former one.
    fn first_held(&self, from: Period) -> Option<Period> {
        let mut month = from;
        while self.through >= month.last_day() {
            if self.holds(month) {
                return Some(month);
            }
            month = month.next();
        }
        None
    }
}

/// The rules of an organization that start after its reports.
pub(crate) struct Held {
    later: Vec<Later>,
    /// The first day the books can change.
    open_from: Option<NaiveDate>,
}

impl Held {
    /// Reads the rules of `org` and its reports; `rows` are the closing records of its months.
    pub(crate) fn load(ctx: &ReadCtx<'_>, org: &Id, rows: &[PeriodRow]) -> Result<Held> {
        let starts = rule_start::all_fixed_through(ctx, org)?;
        let mut later = Vec::new();
        let mut read: BTreeMap<&'static [GivenIn], Vec<GivenReport>> = BTreeMap::new();
        for c in ctx.contributions::<ChangedRules>() {
            let rule = *c.item();
            let Some(through) = starts.get(rule.code).copied() else {
                continue;
            };
            let given = match read.get(rule.given_in) {
                Some(given) => given.clone(),
                None => {
                    let given = rule_start::given_reports(ctx, org, rule.given_in)?;
                    read.entry(rule.given_in).or_insert(given).clone()
                }
            };
            let year = match rule.given_in.contains(&GivenIn::Result) {
                true => super::last_filed_year_day(ctx, org)?,
                false => None,
            };
            let filed = given.iter().filter(|r| r.filed).map(|r| r.end).max();
            later.push(Later {
                rule,
                through,
                filed: filed.max(year),
                exported: given.into_iter().filter(|r| !r.filed).collect(),
            });
        }

        let closed = rows
            .iter()
            .filter(|r| r.state == ClosingState::Closed)
            .map(|r| r.period.last_day())
            .max();
        let locked = closed.max(ctx.stored_lock_date(org)?);
        let open_from = match locked {
            Some(day) => Some(dates::next_day(day)),
            None => super::accounting_start(ctx, org)?,
        };
        Ok(Held { later, open_from })
    }

    /// Why the open `month` goes on by the former calculation; `None` if it does not.
    pub(crate) fn of(&self, month: Period) -> Option<HeldMonth> {
        if !self.is_open(month) {
            return None;
        }
        let holding: Vec<&Later> = self.later.iter().filter(|l| l.holds(month)).collect();
        if holding.is_empty() {
            return None;
        }

        let day = month.last_day();
        let mut reports: Vec<&GivenReport> = Vec::new();
        for r in holding.iter().flat_map(|l| &l.exported) {
            if r.end >= day && !reports.contains(&r) {
                reports.push(r);
            }
        }
        let mut from = month;
        // Without a first day of the books, the month itself is the earliest one known.
        while self.open_from.is_some()
            && self.is_open(from.prev())
            && self.locked_inside(from.prev()).is_none()
            && self.later.iter().any(|l| l.holds(from.prev()))
        {
            from = from.prev();
        }
        let mut through = month;
        while self.later.iter().any(|l| l.holds(through.next())) {
            through = through.next();
        }
        Some(HeldMonth {
            text: text(month, &reports, &holding, self.locked_inside(month)),
            rules: holding
                .iter()
                .map(|l| HeldRule {
                    code: l.rule.code.into(),
                    change: l.rule.change.into(),
                })
                .collect(),
            reports: self
                .reports_from(from)
                .into_iter()
                .map(|r| HoldingReport {
                    form: r.form.clone(),
                    title: r.title.clone(),
                    period: r.period.clone(),
                    exported_on: r.exported_on,
                })
                .collect(),
            from,
            through,
        })
    }

    /// The exported reports of the rules that [`start_from`] starts from `from`: the accountant
    /// decides about all of them at once.
    fn reports_from(&self, from: Period) -> Vec<&GivenReport> {
        let mut reports: Vec<&GivenReport> = Vec::new();
        for l in &self.later {
            let Some(first) = l.first_held(from) else {
                continue;
            };
            for r in &l.exported {
                if r.end >= first.last_day() && !reports.contains(&r) {
                    reports.push(r);
                }
            }
        }
        reports
    }

    fn is_open(&self, month: Period) -> bool {
        self.open_from.is_none_or(|day| month.last_day() >= day)
    }

    /// The lock date that falls inside `month`: its later days are open, but the new rules cannot
    /// start from its first day.
    fn locked_inside(&self, month: Period) -> Option<NaiveDate> {
        self.open_from
            .filter(|day| *day > month.first_day() && *day <= month.last_day())
            .map(dates::prev_day)
    }

    /// The last day of the former rules that act in `month` though no report keeps them there: the
    /// month was closed or locked at the update and is open again.
    fn former_through(&self, month: Period) -> Option<NaiveDate> {
        let later = self.later.iter().map(|l| l.through);
        later.filter(|day| *day >= month.first_day()).max()
    }
}

/// How many changes the notice names; the response has them all.
const NAMED: usize = 3;

/// «Податкова декларація з ПДВ» (серпень 2026, файл від 18.09.2026).
fn report_text(r: &GivenReport) -> String {
    let file = match r.exported_on {
        Some(day) => format!(", файл від {}", format_date_ua(day)),
        None => String::new(),
    };
    format!("«{}» ({}{file})", r.title, r.period)
}

/// The notice of `month`: the exported reports, what does not act in the month because of them and
/// what to do. `locked` is the lock date inside the month.
fn text(
    month: Period,
    reports: &[&GivenReport],
    holding: &[&Later],
    locked: Option<NaiveDate>,
) -> String {
    let named: Vec<&str> = holding.iter().take(NAMED).map(|l| l.rule.change).collect();
    let more = match holding.len().saturating_sub(NAMED) {
        0 => String::new(),
        n => format!("; і ще {n}"),
    };
    let files: Vec<String> = reports.iter().map(|r| report_text(r)).collect();
    let unlock = match locked {
        Some(day) => format!(
            "спершу перенесіть дату заборони змін ({}) на кінець попереднього місяця, тоді ",
            format_date_ua(day)
        ),
        None => String::new(),
    };
    format!(
        "Звіт вивантажено, а поданим не позначено: {}. Щоб облік не розійшовся з цим файлом, {} рахується так, як до оновлення програми. Не діють зміни: {}{more}. Якщо звіт подано, позначте його поданим. Якщо файл вивантажено лише для перевірки, {unlock}увімкніть нові правила для цього місяця",
        files.join(", "),
        month.label_ua(),
        named.join("; "),
    )
}

/// What closing a month by the new rules would change (`closing.newRules.compare`).
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ClosingNewRulesDifference")]
pub struct Difference {
    pub org: Id,
    pub period: Period,
    pub label: String,
    pub held: HeldMonth,
    /// The entries of the closing that would differ, by step.
    pub steps: Vec<StepImpact>,
    /// The accounts whose turnovers or balance of the month would differ.
    pub trial_balance: Vec<TbChange>,
    /// Why the figures are not known: the closing does not pass.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_compared: Option<String>,
    /// The figures in a sentence.
    pub text: String,
}

/// The entries and the balances a probe of the closing gave.
struct Probed {
    entries: StepEntries,
    labels: BTreeMap<String, String>,
    balance: BTreeMap<String, TbFigures>,
}

/// Closes `period` in the probe `c`; the inner error says why the closing does not pass.
fn probed(
    c: &mut WriteCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<std::result::Result<Probed, String>> {
    let run = run_month(c, org, period, true)?;
    if run.failed {
        return Ok(Err(failure_cause(&run.steps)));
    }
    Ok(Ok(Probed {
        entries: super::impact::entries_of(&c.read(), &run.doc_id)?,
        labels: super::impact::labels_of(&run.steps),
        balance: super::impact::trial_balance(c, org, period)?,
    }))
}

/// Compares the closing of `period` by the rules in force with the one by the new rules. Both run
/// in probes. A business error if the month is not on the former calculation, and those of the
/// preview.
pub(crate) fn compare(ctx: &mut WriteCtx<'_>, org: &Id, period: Period) -> Result<Difference> {
    check_previewable(ctx, org, period)?;
    let rows = load_rows(ctx, org)?;
    let book = Held::load(ctx, org, &rows)?;
    let Some(held) = book.of(period) else {
        return Err(Error::business(format!(
            "{} уже рахується за чинними правилами: порівнювати нічого",
            period_title(period)
        )));
    };

    let now = ctx.probe(|c| probed(c, org, period))?;
    let both = match now {
        Ok(now) => {
            let new = ctx.probe(|c| {
                start_from(c, org, &book, held.from)?;
                c.run_calculators()?;
                probed(c, org, period)
            })?;
            new.map(|new| (now, new))
        }
        Err(why) => Err(why),
    };
    let read = ctx.read();
    let (steps, trial_balance, not_compared) = match both {
        Ok((now, new)) => (
            super::impact::steps_changed(&read, &now.entries, &new.entries, &new.labels)?,
            super::impact::balance_changed(&read, &now.balance, &new.balance)?,
            None,
        ),
        Err(why) => (Vec::new(), Vec::new(), Some(why)),
    };
    Ok(Difference {
        org: *org,
        period,
        label: period_title(period),
        text: figures_text(&steps, &trial_balance, not_compared.as_deref()),
        held,
        steps,
        trial_balance,
        not_compared,
    })
}

/// The figures of a [`Difference`] in a sentence.
fn figures_text(steps: &[StepImpact], balance: &[TbChange], why: Option<&str>) -> String {
    if let Some(why) = why {
        return format!(
            "Суми порівняти не вдалося: пробне закриття не пройшло. {}",
            why.trim_end_matches('.')
        );
    }
    if !steps.is_empty() {
        return format!(
            "За новими правилами проводки закриття були б інші. {}",
            super::left::entries_text(steps)
        );
    }
    if !balance.is_empty() {
        let accounts: Vec<&str> = balance.iter().map(|b| b.account.as_str()).collect();
        return format!(
            "За новими правилами проводки закриття ті самі, а собівартість чи суми документів змінили б рахунки {}",
            accounts.join(", ")
        );
    }
    "За новими правилами проводки закриття ті самі. Інакше рахуватимуться звіт і документи, які ви проведете чи перепроведете"
        .into()
}

/// Starts the rules that only exported reports keep back, if any of them is kept back in `from`:
/// from the first day of `from`, or of the first month after a filed report of the rule. The
/// reports of the rules may be for different periods, and one decision is about all of them.
/// Returns the rules started.
fn start_from(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    book: &Held,
    from: Period,
) -> Result<Vec<ChangedRule>> {
    if !book.later.iter().any(|l| l.holds(from)) {
        return Ok(Vec::new());
    }
    let mut started = Vec::new();
    for l in &book.later {
        if let Some(first) = l.first_held(from) {
            rule_start::start_earlier(ctx, org, &l.rule, first.first_day())?;
            started.push(l.rule);
        }
    }
    Ok(started)
}

/// Why the new rules cannot start from `from`, a month closed or locked.
fn not_open(book: &Held, from: Period) -> Error {
    let month = period_title(from);
    let why = match book.locked_inside(from) {
        Some(day) => format!(
            "{month}: зміни заборонено до {} включно, а нові правила починаються з першого дня місяця. Перенесіть дату заборони змін на кінець попереднього місяця або почніть з наступного",
            format_date_ua(day)
        ),
        None => format!(
            "{month} закрито або захищено датою заборони змін: нові правила починаються з відкритого місяця"
        ),
    };
    Error::field("from", why)
}

/// Why no rule was started from the open month `from`; `None` if all of them act there already.
fn nothing_started(book: &Held, from: Period) -> Option<Error> {
    let month = period_title(from);
    if book.later.iter().any(|l| l.filed_over(from)) {
        return Some(Error::business(format!(
            "{month}: звіт за цей період подано, тож місяць рахується так, як у поданому звіті. Помилку поданого звіту виправляє уточнюючий (п. 50.1 ПКУ)"
        )));
    }
    let through = book.former_through(from)?;
    Some(Error::business(format!(
        "{month}: під час оновлення програми цей період уже було закрито або захищено датою заборони змін, тож і після відкриття він рахується за попередніми правилами. Нові правила діють з {}",
        format_date_ua(dates::next_day(through))
    )))
}

/// The accountant's decision that the exported reports were made only to look at: the new rules act
/// from the month `from` on. Empty if they act there already (a second call changes nothing). An
/// error of the field `from` for a month closed or locked; a business error if the reports are
/// filed, or if the month was closed at the update and is open again.
pub(crate) fn apply(ctx: &mut WriteCtx<'_>, org: &Id, from: Period) -> Result<Vec<ChangedRule>> {
    ensure_org(&ctx.read(), org)?;
    let rows = load_rows(ctx, org)?;
    let book = Held::load(ctx, org, &rows)?;
    if book.open_from.is_some_and(|day| from.first_day() < day) {
        return Err(not_open(&book, from));
    }
    let rules = start_from(ctx, org, &book, from)?;
    if rules.is_empty() {
        return match nothing_started(&book, from) {
            Some(why) => Err(why),
            None => Ok(rules),
        };
    }

    // The open months are counted anew by the calculators that read the start of the rules.
    ctx.run_calculators()?;
    super::usecases::period_entry(ctx, "NEW_RULES", org, from, None, &[])?;
    ctx.notify(AuditEntity::Closing, org, ClosingState::Reopened.code());
    Ok(rules)
}
