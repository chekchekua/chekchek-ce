//! The tax calendars of the modules on the screen «Календар звітності». A module whose forms have a
//! calendar of their own ([`crate::FormPackage::own_calendar`]) gives its deadlines here, and the
//! screen shows them by its own window and states ([`crate::calendar::all_lines`]).

use std::sync::Arc;

use chrono::NaiveDate;
use engine::app::{Many, Point};
use engine::platform::acting::ModuleScope;
use engine::{ReadCtx, Result};
use kernel::{Amount, Id};

use crate::calendar::{CalendarLine, LineKind, LineState};
use crate::period::ReportPeriod;

/// A deadline of a module's own calendar.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnLine {
    /// The form to file or the one that declares the tax; `None` if the program has no such form.
    pub form: Option<&'static str>,
    pub title: String,
    pub period: ReportPeriod,
    /// The period in the words of the module's calendar.
    pub period_label: String,
    pub due: NaiveDate,
    pub what: OwnDue,
}

/// What is due.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OwnDue {
    Report,
    Tax {
        /// The code in the catalog `tax`.
        code: &'static str,
        accrued: Amount,
        paid: Amount,
        /// The amount follows from the income of months not closed yet, so it may change.
        estimated: bool,
    },
}

impl OwnLine {
    pub(crate) fn line(self, kind: LineKind, state: LineState) -> CalendarLine {
        CalendarLine {
            kind,
            own: true,
            form: match self.form {
                Some(form) => form.to_string(),
                None => String::new(),
            },
            title: self.title,
            period: self.period,
            period_label: self.period_label,
            due: self.due,
            state,
            state_label: state.label().to_string(),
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
}

/// The deadlines of an organization due from the first day to the second, both included; empty when
/// the module does not apply to it or the caller may not see its calendar.
pub type OwnLinesFn =
    Arc<dyn Fn(&ReadCtx<'_>, &Id, NaiveDate, NaiveDate) -> Result<Vec<OwnLine>> + Send + Sync>;

/// The contribution of a module.
pub struct OwnCalendar {
    pub lines: OwnLinesFn,
}

/// The point of the modules' own calendars, declared by [`crate::RegformsModule`].
pub struct OwnCalendars;

// surface: the regforms point through which a module with a tax calendar of its own puts its
// deadlines on the screen «Календар звітності»
impl Point for OwnCalendars {
    type Item = OwnCalendar;
    type Arity = Many;
    const NAME: &'static str = "regforms_own_calendars";

    /// The function runs as the module that contributed it.
    fn scoped(item: Arc<OwnCalendar>, scope: ModuleScope) -> Arc<OwnCalendar> {
        let lines = Arc::clone(&item.lines);
        Arc::new(OwnCalendar {
            lines: Arc::new(move |ctx, org, from, to| scope.run(|| lines(ctx, org, from, to))),
        })
    }
}

/// The deadlines of every module's own calendar.
pub(crate) fn lines(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<OwnLine>> {
    let mut out = Vec::new();
    for c in ctx.contributions::<OwnCalendars>() {
        out.extend((c.item().lines)(ctx, org, from, to)?);
    }
    Ok(out)
}
