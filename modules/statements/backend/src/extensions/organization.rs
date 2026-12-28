//! What the statements add to the core catalog `organization` (the extension `Of<Organization>`):
//! the warning of the card when the chosen set of statements is simpler than the
//! category of the enterprise (X12).

use chrono::Datelike;
use module_sdk_ledger::core_catalogs::{OrgKind, OrganizationData};
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{NoFields, NoTables};

use crate::model::edition::Framework;
use crate::queries::store;
use crate::rules::notices::StatementsNotice;

/// The warning on the card (no fields, no errors): the card is saved anyway.
pub struct StatementsOfOrganization;

impl Extension for StatementsOfOrganization {
    type On = Of<Organization>;
    type Fields = NoFields;
    type Tables = NoTables;

    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        for n in organization_warnings(r, &on.item)? {
            out.notice(n);
        }
        Ok(())
    }
}

/// The warning on the organization card (rule X12, checked when the card is saved): the chosen set
/// of statements `reportingFramework` is simpler than the category of the enterprise allows (ст. 11
/// Закону № 996-XIV: мікро — 1-мс/2-мс, мале — 1-м/2-м, середнє і велике — повна). The category is
/// the latest one in the register `org_category` (the current or the previous year). A manual
/// `enterpriseCategory` on the card is checked by the card's own rules (an error). The card is
/// saved anyway.
pub fn organization_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: &module_sdk_ledger::catalog::CatalogItem,
) -> Result<Vec<Notice>> {
    // saturate(input): `organization_warnings` reads the input of a form, a card or a draft before
    // it is saved; the generic check of the save names a malformed field
    let card = item.data_draft::<OrganizationData>().value;
    if OrgKind::of(item)? == OrgKind::Fop || card.enterprise_category.is_some() {
        return Ok(Vec::new());
    }
    let Some(framework) = card.reporting_framework.map(Framework::of) else {
        return Ok(Vec::new());
    };
    let year = ctx.app().today().year();
    let mut found = None;
    for y in [year, year - 1] {
        if let Some(r) = store::category_record(ctx, &item.id, y)? {
            found = Some((r.category, y));
            break;
        }
    }
    let Some((category, y)) = found else {
        return Ok(Vec::new());
    };
    let simplest = category.simplest_framework();
    if framework >= simplest {
        return Ok(Vec::new());
    }
    Ok(vec![Notice::new(
        StatementsNotice::FrameworkBelowCategory,
        format!(
            "Обраний склад звітності — {} — простіший, ніж дозволяє категорія «{}», визначена за {y} рік: потрібна {} (ст. 11 Закону № 996-XIV). Затвердити таку звітність не вийде (контроль X12)",
            framework.label(),
            category.label(),
            simplest.label()
        ),
    )
    .at("data.reportingFramework")])
}
