//! The limit of the employees of a single tax payer of groups 1–2 (пп. 1, 2 п. 291.4 ПКУ) on the
//! hire that goes over it (`Cap::Hire`): the closing of the month says it too late
//! ([`crate::registers::fop_tax_status::GroupStaffLimits`]).

use module_sdk_ledger::caps::refs::HireDoc;
use module_sdk_ledger::extension::{Checks, Draft, Extension, Phase, Read};
use module_sdk_ledger::kernel::{OnDate, Year, format_date_ua, words};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::people::HireView;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{ByCap, NoFields, NoTables};

use crate::model::rates::YearRates;
use crate::model::status::{Group, Timeline};
use crate::queries::staff;
use crate::rules::notices::FopNotice;

/// Warns that the hire brings the persons in labour relations over the limit of the group.
pub struct StaffLimitWarning;

impl Extension for StaffLimitWarning {
    type On = ByCap<HireDoc>;
    type Fields = NoFields;
    type Tables = NoTables;

    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if !matches!(phase, Phase::Edit) {
            return Ok(());
        }
        let (Some(employee), Some(start)) = (on.view.employee, on.view.start_date) else {
            return Ok(());
        };
        let group = Timeline::load(r, &on.doc.org)?
            .single_on(start)
            .map(OnDate::into_value)
            .and_then(|s| s.group);
        let max = match group {
            Some(Group::G1) => YearRates::load(r, Year::of(start))?.max_employees[0],
            Some(Group::G2) => YearRates::load(r, Year::of(start))?.max_employees[1],
            _ => return Ok(()),
        };

        // The person of the order counts whether or not it is posted yet.
        let others = staff::employments(r, &on.doc.org, start, start)?
            .iter()
            .filter(|e| e.employee != employee.id() && e.counted_on(start))
            .map(|_| 1_i64)
            .sum::<i64>();
        let count = others + 1;
        if count > max {
            out.notice(
                Notice::new(FopNotice::StaffLimitOnHire, text(group, count, max, start))
                    .at(HireView::F.employee.name()),
            );
        }
        Ok(())
    }
}

/// «З 01.12.2026 працюватиме 11 найманих осіб, а у групі 2 — не більше 10 …».
fn text(group: Option<Group>, count: i64, max: i64, start: Date) -> String {
    let day = format_date_ua(start);
    if group == Some(Group::G1) {
        return format!(
            "З {day} у ФОП групи 1 буде найманий працівник, а ця група працює без найманих осіб (пп. 1 п. 291.4 ПКУ)"
        );
    }
    format!(
        "З {day} у ФОП групи 2 {} {}, а дозволено одночасно не більше {max} (пп. 2 п. 291.4 ПКУ)",
        words::plural(count, ["працюватиме", "працюватимуть", "працюватимуть"]),
        words::counted(count, ["наймана особа", "наймані особи", "найманих осіб"]),
    )
}
