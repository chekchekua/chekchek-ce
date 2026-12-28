//! The tax calendar of a payer of the single tax and of a ФОП on the screen «Календар звітності»
//! ([`OwnCalendars`]): the same obligations as «Податковий календар».

use std::sync::Arc;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::access::Perm;
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::calendar::{OwnCalendar, OwnCalendars, OwnDue, OwnLine};

use crate::documents::fop_declaration::DeclForm;
use crate::model::status::{Timeline, org_kind};
use crate::queries::obligations::{Obligation, ObligationKind, calendar};

/// The report whose readers see the calendar.
const REPORT: &str = "fop.tax_calendar";

pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<OwnCalendars>(OwnCalendar {
        lines: Arc::new(lines),
    });
}

fn lines(ctx: &ReadCtx<'_>, org: &Id, from: Date, to: Date) -> Result<Vec<OwnLine>> {
    if !ctx.access().can(Perm::report(REPORT)) {
        return Ok(Vec::new());
    }
    let timeline = Timeline::load(ctx, org)?;
    if timeline.records.is_empty() {
        return Ok(Vec::new());
    }
    let legal = org_kind(ctx, org)? == OrgKind::Legal;

    let mut out = Vec::new();
    let years = std::iter::successors(Some(Year::of(from)), |y| y.next());
    for year in years.take_while(|y| *y <= Year::of(to)) {
        let form = tax_form(&timeline, year, legal);
        for o in calendar(ctx, org, year)? {
            // The calendar of a year also has what its own periods owe in the next one.
            if (from..=to).contains(&o.due) && year.contains(o.due) {
                out.push(line(o, form));
            }
        }
    }
    Ok(out)
}

/// The declaration of the taxes due in `year`.
fn tax_form(timeline: &Timeline, year: Year, legal: bool) -> DeclForm {
    if legal {
        DeclForm::J0103509
    } else if timeline.quarterly_year(year) {
        DeclForm::F0103309
    } else {
        DeclForm::F0103407
    }
}

fn line(o: Obligation, declares: DeclForm) -> OwnLine {
    let (form, period) = match (o.kind, o.report) {
        (ObligationKind::Declaration, Some((form, period))) => (Some(form), period),
        (ObligationKind::Declaration, None) => (None, o.owed_for),
        // The program has no declaration of the general system.
        (ObligationKind::Pdfo, _) => (None, o.owed_for),
        _ => (Some(declares.code()), o.owed_for),
    };
    let what = match o.tax {
        Some(tax) => OwnDue::Tax {
            code: tax.code(),
            accrued: o.accrued,
            paid: o.paid,
            estimated: o.estimated,
        },
        None => OwnDue::Report,
    };
    OwnLine {
        form,
        title: o.label,
        period,
        period_label: o.period,
        due: o.due,
        what,
    }
}
