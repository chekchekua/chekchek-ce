//! From what day a changed accounting rule acts in a database made by an earlier release.
//!
//! A release may correct a rule by which the calculators, the closing steps and the returns read
//! the books. A new database follows the corrected rule from its first document. A database of an
//! earlier release already has closed months and filed returns made by the former rule, and the
//! program neither changes them nor refuses new documents because of them (Закон № 996-XIV ст. 9
//! ч. 5: an entry of an earlier period is corrected by the accountant, not by an update). So the
//! first opening of such a database by the new release records, for each organization, the last day
//! that is *fixed*: closed, locked or filed. The former rule keeps acting through that day, the
//! new one from the next.
//!
//! * [`ChangedRule`] names the rule, what it changes and the reports its periods are given in; the
//!   module that owns the rule registers it with [`changed`], which adds a seeder that records the
//!   start (a seeder runs once per database, and a new database has no organization yet, so it gets
//!   no record).
//! * The code of the rule asks [`fixed_through`] and keeps the former behaviour for what is dated
//!   on or before that day.
//! * The record is valid from the first day of the new rule, so the calculators that declare the
//!   register ([`crate::calc::Reads::info`]) replay their open days by the new rule at the end of
//!   the opening ([`crate::App::init`]).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::{Id, dates};

use crate::DimFormat;
use crate::accounting::closing::hooks::{FiledReports, GivenReport};
use crate::app::{BuildView, Contribution, Many, ModuleBuilder, Point, Seed};
use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::Result;
use crate::platform::declare::{Check, Findings};
use crate::posting::BoundedReads;
use crate::typed::{InfoRecordValue, RegisterRecord};

/// The information register «Початок дії змінених правил програми».
pub const RULE_START: &str = "rule_start";

/// A rule that a release changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedRule {
    /// The code in the namespace of the module (`vat.price_decrease_line_15`).
    pub code: &'static str,
    /// What the program does by the rule, in the words of the accountant: the rest of a sentence
    /// that starts with the month it would act in.
    pub change: &'static str,
    /// The reports made from what the rule changes: the periods given in them keep the former rule.
    pub given_in: &'static [GivenIn],
}

/// The reports made from what a changed rule changes. The module that keeps the reports knows the
/// forms of every kind ([`FiledReports::given`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GivenIn {
    /// The reports of the financial result: the profit tax return, the financial statements.
    Result,
    /// The VAT return.
    VatReturn,
    /// The calculation of the ПДФО, the military levy and the ЄСВ.
    TaxCalculation,
    /// The form of this code.
    Form(&'static str),
}

/// The rules changed by the releases, each contributed by the module that owns it ([`changed`]).
pub struct ChangedRules;

// surface: the point ChangedRules — the rules changed by the releases (`Many`)
impl Point for ChangedRules {
    type Item = ChangedRule;
    type Arity = Many;
    const NAME: &'static str = "changed_rules";

    fn verify(items: &[Contribution<ChangedRule>], _view: &BuildView<'_>, out: &mut Findings) {
        for (i, c) in items.iter().enumerate() {
            let code = c.item().code;
            if items[..i].iter().any(|x| x.item().code == code) {
                out.add(
                    Check::D02,
                    c.module(),
                    format!("point:{}", Self::NAME),
                    format!("змінене правило «{code}» оголошено двічі"),
                );
            }
        }
    }
}

/// Registers `rule` with the seeder of its start: the former rule stays through the last day that
/// is closed, locked or given in the reports of the rule.
pub fn changed(m: &mut ModuleBuilder<'_>, rule: &'static ChangedRule) {
    changed_after(m, rule, |ctx, org| given_through(ctx, org, rule.given_in));
}

/// [`changed`] of a rule with a last day of its own.
pub fn changed_after(
    m: &mut ModuleBuilder<'_>,
    rule: &'static ChangedRule,
    fixed: impl Fn(&ReadCtx<'_>, &Id) -> Result<Option<NaiveDate>> + Send + Sync + 'static,
) {
    changed_formerly(m, rule);
    let name = match rule.code.rsplit_once('.') {
        Some((_, tail)) => tail,
        None => rule.code,
    };
    let seeder = format!("{}.rule_start.{name}", m.app_ref().current_module);
    m.seed(Seed::run(&seeder, move |ctx| adopt(ctx, rule, &fixed)));
}

/// Registers a `rule` whose start is not recorded any more: a database keeps the record of the
/// release that changed it.
pub fn changed_formerly(m: &mut ModuleBuilder<'_>, rule: &'static ChangedRule) {
    m.contribute::<ChangedRules>(*rule);
}

/// The reports of `org` given to the tax office, in the kinds `given_in` ([`FiledReports::given`]);
/// none without the module that keeps them.
pub fn given_reports(
    ctx: &ReadCtx<'_>,
    org: &Id,
    given_in: &[GivenIn],
) -> Result<Vec<GivenReport>> {
    match ctx.port::<dyn FiledReports>() {
        Some(port) => port.given(ctx, org, given_in),
        None => Ok(Vec::new()),
    }
}

/// The last day of the latest period given in the reports `given_in`, the approved annual
/// statements among those of the result. `None` if nothing was given.
pub fn given_through(
    ctx: &ReadCtx<'_>,
    org: &Id,
    given_in: &[GivenIn],
) -> Result<Option<NaiveDate>> {
    let report = given_reports(ctx, org, given_in)?
        .iter()
        .map(|r| r.end)
        .max();
    let year = match given_in.contains(&GivenIn::Result) {
        true => crate::closing::last_filed_year_day(ctx, org)?,
        false => None,
    };
    Ok(report.max(year))
}

/// The record of one organization and rule, valid from the first day of the new rule.
#[derive(RegisterRecord, Debug, Clone, PartialEq, Eq)]
#[register(
    code = "rule_start",
    label = "Початок дії змінених правил програми",
    info, overlap = exclusive, class = closing_input,
    org_scoped
)]
pub struct RuleStartRecord {
    #[dim(label = "Правило", ctor = code(DimFormat::Text))]
    pub rule: String,
    /// The last day of the former rule; blank if nothing was fixed at the update, so the new rule
    /// acts for the whole books.
    #[value(label = "Останній день попереднього правила")]
    pub fixed_through: Option<NaiveDate>,
}

/// Registers the register (the core).
pub(crate) fn register(app: &mut crate::app::CoreBuilder<'_>) {
    app.register(RuleStartRecord::info_def());
}

/// The last day on which `org` keeps the former `rule`. `None`: the new rule acts for the whole
/// books (a database made with it, or an update that found nothing closed or filed).
pub fn fixed_through(
    ctx: &dyn BoundedReads,
    org: &Id,
    rule: &ChangedRule,
) -> Result<Option<NaiveDate>> {
    let mut last = None;
    for rec in ctx.info_history(RULE_START, Some(org), &[rule.code])? {
        last = last.max(RuleStartRecord::from_record(&rec)?.fixed_through);
    }
    Ok(last)
}

/// [`fixed_through`] of every rule that has it, by the code of the rule.
pub(crate) fn all_fixed_through(
    ctx: &dyn BoundedReads,
    org: &Id,
) -> Result<BTreeMap<String, NaiveDate>> {
    let mut out: BTreeMap<String, NaiveDate> = BTreeMap::new();
    for rec in ctx.info_history(RULE_START, Some(org), &[])? {
        let rec = RuleStartRecord::from_record(&rec)?;
        if let Some(through) = rec.fixed_through {
            let last = out.entry(rec.rule).or_insert(through);
            *last = through.max(*last);
        }
    }
    Ok(out)
}

/// Whether the new `rule` acts for `org` on `date` ([`fixed_through`]).
pub fn acts_on(
    ctx: &dyn BoundedReads,
    org: &Id,
    rule: &ChangedRule,
    date: NaiveDate,
) -> Result<bool> {
    Ok(fixed_through(ctx, org, rule)?.is_none_or(|last| date > last))
}

/// The body of the seeder of `rule`: records its start for every organization that already has
/// books. `filed` names the last day of the returns that the rule changes and that were already
/// given to the tax office (a month may be filed and not closed).
fn adopt(
    ctx: &mut WriteCtx<'_>,
    rule: &ChangedRule,
    filed: impl Fn(&ReadCtx<'_>, &Id) -> Result<Option<NaiveDate>>,
) -> Result<()> {
    let orgs: Vec<Id> = ctx.read().organizations()?.iter().map(|o| o.id).collect();
    for org in orgs {
        let read = ctx.read();
        let closed = crate::closing::recorded_closed_months(&read, &org)?
            .into_iter()
            .max()
            .map(kernel::Period::last_day);
        let fixed = closed
            .max(read.stored_lock_date(&org)?)
            .max(filed(&read, &org)?);
        let start = match fixed {
            Some(day) => dates::next_day(day),
            None => match ctx.first_movement_date(&org)? {
                Some(first) => first,
                // No books yet: the new rule from the first document.
                None => continue,
            },
        };
        record(ctx, &org, rule.code, start, fixed)?;
    }
    Ok(())
}

/// Starts `rule` for `org` from `first`, before the day recorded at the update. The calculators
/// replay their days from the record of `first`; the later record keeps its day and says the same.
pub(crate) fn start_earlier(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    rule: &ChangedRule,
    first: NaiveDate,
) -> Result<()> {
    let last = dates::prev_day(first);
    for rec in ctx.info_history(RULE_START, Some(org), &[rule.code])? {
        if RuleStartRecord::from_record(&rec)?.fixed_through > Some(last) {
            record(ctx, org, rule.code, rec.period, Some(last))?;
        }
    }
    record(ctx, org, rule.code, first, Some(last))
}

/// Writes the record of `org` and `rule`, valid from `start`.
pub(crate) fn record(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    rule: &str,
    start: NaiveDate,
    fixed_through: Option<NaiveDate>,
) -> Result<()> {
    let value = RuleStartRecord {
        rule: rule.to_string(),
        fixed_through,
    }
    .value();
    ctx.set_core_info(RULE_START, Some(org), start, &[rule], value)
}
