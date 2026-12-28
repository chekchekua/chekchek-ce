//! The sample of the print form: a fictional wholesaler with a licence and the report of February
//! without operations, which it files all the same.

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::{OrgKind, OrgTaxSystem, OrganizationData};
use module_sdk_ledger::kernel::Period;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::samples;
use module_sdk_ledger::typed::{Body, Kind};
use serde::Serialize;

use crate::documents::TurnoverReport;
use crate::extensions::organization::{LicenceRow, LicenceTables};
use crate::model::licences::WholesaleGoods;

/// Registers the sample.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<samples::Samples>(samples::sample(
        &[TurnoverReport::CODE],
        |ctx, _org, year| build(ctx, year),
    ));
}

fn id_of(v: &Value) -> Result<Id> {
    serde_json::from_value(v["id"].clone())
        .map_err(|e| Error::internal(format!("зразок звіту № 1-ОП, поле id: {e}")))
}

/// The params of `catalog.save`: a new card.
#[derive(Serialize)]
struct CatalogSave {
    #[serde(rename = "type")]
    catalog_type: &'static str,
    item: NewItem,
}

/// The card of [`CatalogSave`]: its name and data.
#[derive(Serialize)]
struct NewItem {
    name: &'static str,
    data: Value,
}

/// The params of `doc.new`.
#[derive(Serialize)]
struct DocNew {
    #[serde(rename = "type")]
    doc_type: &'static str,
    org: Id,
    date: Date,
}

/// The params of `doc.save`: the document, posted.
#[derive(Serialize)]
struct DocSave {
    doc: Value,
    post: bool,
}

/// The organization with its licence and the posted report: of February after the demo year, the
/// last month over on the day of the samples (1 March). The form is in force from February 2026.
fn build(ctx: &mut WriteCtx<'_>, year: i32) -> Result<BTreeMap<String, Id>> {
    let december = Period::new(year, 12).map_err(|e| Error::internal(e.to_string()))?;
    let february = december.next().next();
    let licence = LicenceRow {
        goods: WholesaleGoods::Alcohol,
        registration_number: Some("99000000000000001".into()),
        valid_from: february.year_start().first_day(),
        valid_to: None,
    };

    let f = OrganizationData::F;
    let data = Body::new()
        .set(f.kind, OrgKind::Legal)
        .set(f.edrpou, "11111116".to_string())
        .set(f.tax_system, OrgTaxSystem::General)
        .set(f.vat_payer, false)
        .rows(LicenceTables::F.licences, &[licence]);
    let card = CatalogSave {
        catalog_type: Organization::CODE,
        item: NewItem {
            name: "ТОВ «Приклад Опт» (зразок)",
            data: data.into(),
        },
    };
    let org = ctx.call_method("catalog.save", serde_json::to_value(card)?)?;

    let new = DocNew {
        doc_type: TurnoverReport::CODE,
        org: id_of(&org)?,
        date: february.next().first_day(),
    };
    let doc = ctx.call_method("doc.new", serde_json::to_value(new)?)?;
    let posted = DocSave { doc, post: true };
    let saved = ctx.call_method("doc.save", serde_json::to_value(posted)?)?;
    Ok(BTreeMap::from([(
        TurnoverReport::CODE.to_string(),
        id_of(&saved)?,
    )]))
}
