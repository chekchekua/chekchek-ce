//! Which options of the accounting policy concern an organization: one rule for the order, which
//! prints «не застосовується», and for the form, which leaves the option out.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::Id;

use crate::accounting::closing::applicability::{RunProfile, module_has_data};
use crate::accounting::profile_flags::profile_on_opt;
use crate::accounting::tax_profile::on::ProfileOn;
use crate::error::Result;
use crate::platform::policy::{PolicyClause, PolicyOption, PolicyOrderSection};
use crate::posting::BoundedReads;

/// Whether the section concerns the organization with `profile`: the applicability of the module
/// that owns it as the run reads it. A flag of the card means «the flag, or the module has data»,
/// so a module whose steps run by its documents prints the clauses they read.
pub(crate) fn section_applies(
    ctx: &dyn BoundedReads,
    org: &Id,
    until: NaiveDate,
    profile: &ProfileOn,
    section: &PolicyOrderSection,
) -> Result<bool> {
    let app = ctx.app();
    let has_data = match app.policy_section_module(&section.key) {
        Some(module) => module_has_data(ctx, module, org, until)?,
        None => false,
    };

    let run = RunProfile::new(profile, has_data);
    Ok(app.policy_section_applies(&section.key, section.applies.as_ref(), &run))
}

/// Whether the clause concerns the organization: by its own condition, or else by its section.
pub(crate) fn clause_applies(
    clause: &PolicyClause,
    profile: Option<&ProfileOn>,
    section_applies: bool,
) -> bool {
    match (clause.applies.as_ref(), profile) {
        (Some(when), Some(profile)) => when.holds(profile),
        (None, _) | (Some(_), None) => section_applies,
    }
}

/// The options that do not concern the organization on any of the dates `on` (the first day of the
/// edition in force and the day of the form: a company that has become a payer of VAT chooses the
/// methods of VAT at once), as the paths inside the policy (`closing.profitTaxPeriod`).
pub(crate) fn options_out_of_scope(
    ctx: &dyn BoundedReads,
    org: &Id,
    on: &[NaiveDate],
) -> Result<Vec<String>> {
    let app = ctx.app();
    let mut concerned: BTreeMap<String, bool> = BTreeMap::new();

    for date in on {
        let Some(profile) = profile_on_opt(ctx, org, *date)? else {
            continue;
        };
        let mut sections: BTreeMap<&str, bool> = BTreeMap::new();
        for section in app.policy_sections() {
            let applies = section_applies(ctx, org, *date, &profile, section)?;
            sections.insert(&section.key, applies);
        }

        for option in app.policy_options() {
            let Some(clause) = clause_of(app, option) else {
                continue;
            };
            // A section the order does not list has no condition of its own.
            let section = sections
                .get(clause.section.as_str())
                .is_none_or(|applies| *applies);
            let applies = clause_applies(clause, Some(&profile), section);
            *concerned.entry(option.key()).or_default() |= applies;
        }
    }

    Ok(concerned
        .into_iter()
        .filter(|(_, applies)| !applies)
        .map(|(key, _)| key)
        .collect())
}

/// The clause that decides about the option: its own, or that of the numbered option of its group.
/// `None` for an option without either (the details of the order).
fn clause_of<'a>(app: &'a crate::app::App, option: &'a PolicyOption) -> Option<&'a PolicyClause> {
    option.clause.as_ref().or_else(|| {
        option.group.as_ref()?;
        app.policy_options()
            .filter(|o| o.module == option.module && o.group == option.group)
            .find_map(|o| o.clause.as_ref())
    })
}
