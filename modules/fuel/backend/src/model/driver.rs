//! Who drives: an employee record of the organization, or the entrepreneur himself. A ФОП without
//! hired drivers is behind the wheel personally, and he is not an employee of his own (КЗпП
//! ст. 21: an employment contract is concluded with an employer), so there is no record to name:
//! a blank «Водій» of a ФОП is the entrepreneur, and the papers and the reports show his name. A
//! legal entity names the driver always.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::core_catalogs::{OrgKind, OrganizationData, entrepreneur_person};
use module_sdk_ledger::kinds::{Employee, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

/// The hint of «Водій» for a ФОП.
const HINT: &str = "Порожньо — за кермом сам підприємець";

/// The field «Водій» with its hint for a ФОП.
pub(crate) fn driver_field(f: FieldMeta) -> FieldMeta {
    f.worded(Visibility::fop(), None, Some(HINT))
}

/// Whether the entrepreneur of `org` may drive himself: the organization is a ФОП.
pub(crate) fn may_drive_himself(ctx: &dyn BoundedReads, org: &Id) -> Result<bool> {
    let item = ctx.catalog_item_of(Organization::CODE, org)?;
    Ok(OrgKind::of(&item)? == OrgKind::Fop)
}

/// The name of the driver «Прізвище Ім'я По батькові»: of the employee record, of the entrepreneur
/// when there is none; blank for a draft of a legal entity without a driver.
pub(crate) fn driver_name(
    ctx: &dyn BoundedReads,
    org: &Id,
    driver: Option<Ref<Employee>>,
) -> Result<String> {
    if let Some(driver) = driver {
        return ctx.repr(&driver.id().to_string());
    }
    let item = ctx.catalog_item_of(Organization::CODE, org)?;
    if OrgKind::of(&item)? != OrgKind::Fop {
        return Ok(String::new());
    }

    let full = item
        .data
        .read_or_default(OrganizationData::F.full_name)?
        .trim()
        .to_string();
    let name = if full.is_empty() { &item.name } else { &full };
    Ok(entrepreneur_person(name))
}
