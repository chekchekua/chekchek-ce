//! Which forms of the financial statements the organization files for a period: one rule for the
//! forms of the DPS (J09…) and of Derzhstat (S01…), so the reporting calendar shows one set of
//! statements and not every form the program can fill.
//!
//! * The set follows the category of the year ([`forms_of`]): the full, the small (1-м, 2-м) or the
//!   micro one (1-мс, 2-мс), and the forms of the year only for the year.
//! * The simplified statements of a payer of the single tax are filed as S0110014 / S0111007, those
//!   of a profit tax payer as J0901107 / J0901205 with the return (п. 46.2 ПКУ; the reasons are in
//!   [`super::s01`]). The full set has no form of Derzhstat.
//! * A micro enterprise files the statements of the year only (Порядок № 419 п. 2 абз. 16): the
//!   interim ones have no deadline ([`micro_interim_not_filed`]), whichever forms it draws them up
//!   by, so the calendar leaves them out, but the enterprise may still make them.

use module_sdk_ledger::posting::memo::remember;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::{ReportPeriod, TaxPeriodKind};

use crate::model::edition::Framework;
use crate::model::norms::MICRO_INTERIM_NOT_FILED;
use crate::model::policy::StatementsPolicy;
use crate::queries::package::forms_of;
use crate::queries::run::framework_of;

/// The rule of a form (`module_sdk_ledger::xml::FormPackage::filed_for`).
pub(super) type FiledFor = fn(&ReadCtx<'_>, &Id, &ReportPeriod) -> Result<bool>;

/// Who takes a form of the statements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    /// J09…: the statements of a profit tax payer, and the full set of anyone.
    Dps,
    /// S01…: the simplified statements of a payer of the single tax.
    Derzhstat,
}

/// The key of [`framework_of_period`] in the memo of a call.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FrameworkOfYear {
    org: Id,
    year: i32,
}

/// The set of the year of `period`: once a call, because the calendar asks for every form and
/// period, and the category may be computed over the books of the previous year.
fn framework_of_period(ctx: &ReadCtx<'_>, org: &Id, period: &ReportPeriod) -> Result<Framework> {
    let year = period.year_of().get();
    remember(ctx, FrameworkOfYear { org: *org, year }, || {
        framework_of(ctx, org, year)
    })
}

/// Whether the organization files the statements `forms` in the format `format` for `period`.
pub(super) fn files_period(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
    format: Format,
    forms: &[&str],
) -> Result<bool> {
    let to = period.last_day();
    let framework = framework_of_period(ctx, org, period)?;
    let method = StatementsPolicy::of(&ctx.policy(org, to)?)?.cash_flow_method;
    let set = forms_of(framework, to, method);
    if !forms.iter().all(|f| set.contains(f)) {
        return Ok(false);
    }

    let general = ctx.tax_profile(org, to)?.tax_system.is_general();
    Ok(match format {
        Format::Dps => general || framework == Framework::Full,
        Format::Derzhstat => !general,
    })
}

/// Whether `period` is an interim period of a micro enterprise, for which it files no statements
/// while the switch [`MICRO_INTERIM_NOT_FILED`] is on.
pub(super) fn micro_interim_not_filed(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
) -> Result<bool> {
    if period.kind() == TaxPeriodKind::Year {
        return Ok(false);
    }
    let micro = framework_of_period(ctx, org, period)? == Framework::Micro;
    Ok(micro && MICRO_INTERIM_NOT_FILED.in_force(ctx, period.last_day())?)
}
