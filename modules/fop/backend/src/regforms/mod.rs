//! The module's tax forms through the crate `regforms` (XML for ДПС by the official XSD), one file
//! per form: `f0103309` is the quarterly declaration of a FOP with annex 1 F0133109, `f0103407` the
//! annual declaration of a FOP of groups 1–2 with annex 1 F0134107, `j0103509` the declaration of a
//! legal entity of the 3rd group; `legal_editions` holds its editions before 2025 (J0103507,
//! J0103508) and the monthly declaration of the 2 % regime (J0103203); `minimum_tax` is the annex of the
//! minimum tax liability of agricultural land of the three; `common` holds what they share.

pub mod common;
pub mod f0103309;
pub mod f0103407;
pub mod j0103509;
mod legal_cells;
pub mod legal_editions;
pub mod minimum_tax;
mod own_calendar;

use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::FormArea;
use module_sdk_ledger::xml::FormPackage;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::ReportPeriod;
use module_sdk_ledger::xml::audience;
use module_sdk_ledger::{ModuleBuilder, Visibility};

use crate::model::status::{System, Timeline};
use crate::queries::obligations::filed_by_quarterly_form;

/// Declares for `regforms` who files a single tax declaration
/// ([`module_sdk_ledger::xml::audience`]): a ФОП or a single tax payer (ПКУ п. 296.2, 296.3) of the
/// kind the code names: a ФОП for F0103309 / F0103407, a legal entity for J0103509.
pub(crate) fn filed_by_single_tax_payers(package: FormPackage) -> FormPackage {
    let kind = PayerKind::of_code(&package.code);
    package.for_payer(kind).filed_when(
        Visibility::any([Visibility::fop(), audience::single_tax()]),
        "Організація не є платником єдиного податку (гл. 1 розд. XIV ПКУ)",
    )
}

/// The declaration of a ФОП for a year is one form: F0103309 of the quarterly term or the annual
/// F0103407 of groups 1–2 (п. 296.2, 296.3, пп. 296.5.1 ПКУ), or F0103309 already filed for the
/// year. A ФОП on the general system all the year files neither.
pub(crate) fn files_quarterly(ctx: &ReadCtx<'_>, org: &Id, period: &ReportPeriod) -> Result<bool> {
    let (timeline, year) = (Timeline::load(ctx, org)?, period.year_of());
    Ok(no_status(&timeline, year)
        || single_in(&timeline, year) && by_quarterly_form(ctx, org, &timeline, year)?)
}

/// The other half of [`files_quarterly`].
pub(crate) fn files_annual(ctx: &ReadCtx<'_>, org: &Id, period: &ReportPeriod) -> Result<bool> {
    let (timeline, year) = (Timeline::load(ctx, org)?, period.year_of());
    Ok(no_status(&timeline, year)
        || single_in(&timeline, year) && !by_quarterly_form(ctx, org, &timeline, year)?)
}

/// Whether the form of `year` is F0103309, by the statuses of the year or as filed.
fn by_quarterly_form(ctx: &ReadCtx<'_>, org: &Id, timeline: &Timeline, year: Year) -> Result<bool> {
    Ok(timeline.quarterly_year(year) || filed_by_quarterly_form(ctx, org, year)?)
}

/// Without a tax status of the year the form is not known: both stay in the list.
fn no_status(timeline: &Timeline, year: Year) -> bool {
    timeline
        .periods(year.first_day(), year.last_day())
        .is_empty()
}

fn single_in(timeline: &Timeline, year: Year) -> bool {
    timeline
        .periods(year.first_day(), year.last_day())
        .iter()
        .any(|(_, _, s)| s.system == System::Single)
}

/// Registers the tax forms.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // The tab «Єдиний податок» of «Регламентована звітність».
    m.contribute::<module_sdk_ledger::xml::FormAreas>(FormArea::new("fop", "Єдиний податок"));
    f0103309::register(m);
    f0103407::register(m);
    j0103509::register(m);
    legal_editions::register(m);
    own_calendar::register(m);
}

#[cfg(test)]
mod tests {
    /// For the single tax declarations, every tag of the XSD body of F0103309, F0103407, J0103509
    /// and their annexes is a detail of the header or stands on the form by its line
    /// and name, with no exceptions. The legal entity editions before 2025 (`legal_editions`) are
    /// described with the rest of the forms.
    #[test]
    fn every_tag_of_the_declarations_of_the_single_tax_is_described() {
        for p in [
            super::f0103309::package(),
            super::f0103407::package(),
            super::j0103509::package(),
        ] {
            assert!(p.problems().is_empty(), "{}: {:#?}", p.code, p.problems());
            for code in std::iter::once(&p.code).chain(&p.annexes) {
                let left = module_sdk_ledger::xml::blank::undescribed_xsd(&p, code).expect("XSD");
                assert!(left.is_empty(), "{code}: без опису бланка — {left:?}");
            }
        }
    }
}
