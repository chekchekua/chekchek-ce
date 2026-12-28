//! The licences of wholesale trade on the card of an organization. They make it file the report
//! № 1-ОП every month, with or without operations (Закон № 3817-IX, ст. 72 ч. 3), and their numbers
//! go to рядок 10 of it.

use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DataTables, DocFields, DocTables, FieldSet, Kind, NoFields};

use crate::model::licences::WholesaleGoods;

/// A licence of wholesale trade.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LicenceRow {
    #[field(label = "Що продають оптом")]
    pub goods: WholesaleGoods,
    #[field(
        label = "Реєстраційний номер",
        hint = "Рядок 10 звіту № 1-ОП. Без номера звіт не провести"
    )]
    pub registration_number: Option<String>,
    #[field(label = "Діє з")]
    pub valid_from: Date,
    #[field(label = "Діє до", hint = "Порожнє — ліцензія безстрокова")]
    pub valid_to: Option<Date>,
}

/// The table the module adds to the card of an organization.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct LicenceTables {
    #[table(
        label = "Ліцензії на оптову торгівлю підакцизними товарами",
        rename = "exciseLicences"
    )]
    pub licences: Vec<LicenceRow>,
}

/// The licences of wholesale trade of an organization.
pub struct LicencesOfOrganization;

impl Extension for LicencesOfOrganization {
    type On = Of<Organization>;
    type Fields = NoFields;
    type Tables = LicenceTables;

    fn check(
        _r: &dyn BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let (table, f) = (LicenceTables::F.licences, LicenceRow::F);
        for (i, row) in on.item.data.table_rows(table).into_iter().enumerate() {
            let row = LicenceRow::read_draft(row).strict()?;
            if row.goods.is_none() {
                out.error_in(table, i, f.goods, "Виберіть, що продають за цією ліцензією");
            }
            let Some(from) = row.valid_from else {
                out.error_in(table, i, f.valid_from, "Вкажіть, з якого дня діє ліцензія");
                continue;
            };
            if row.valid_to.is_some_and(|to| to < from) {
                out.error_in(
                    table,
                    i,
                    f.valid_to,
                    "Ліцензія закінчується раніше, ніж починається",
                );
            }
        }
        Ok(())
    }
}

/// The licences of an organization.
pub fn licences(ctx: &dyn BoundedReads, org: &Id) -> Result<Vec<LicenceRow>> {
    ctx.catalog_item_of(Organization::CODE, org)?
        .data
        .table(LicenceTables::F.licences)
}

/// Those of them that were in force in a month, for a day or longer.
pub fn licences_in(
    ctx: &dyn BoundedReads,
    org: &Id,
    month: module_sdk_ledger::kernel::Period,
) -> Result<Vec<LicenceRow>> {
    let mut rows = licences(ctx, org)?;
    rows.retain(|l| {
        l.valid_from <= month.last_day() && l.valid_to.is_none_or(|to| to >= month.first_day())
    });
    Ok(rows)
}
