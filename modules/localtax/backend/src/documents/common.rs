//! Rules shared by the quarterly calculations of the module: the date of a calculation and the
//! calculations of the year before it.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

fn quarter_end(d: NaiveDate) -> bool {
    let p = Period::of(d);
    p.is_quarter_end() && d == p.last_day()
}

pub(crate) fn check_quarter_date(doc: &Document, errors: &mut Vec<FieldError>) {
    if !quarter_end(doc.date) {
        errors.push(FieldError::new(
            "date",
            format!(
                "Розрахунок складають за квартал (п. 249.1, 257.1 ПКУ): дата — останній день кварталу, а не {}",
                module_sdk_ledger::kernel::format_date_ua(doc.date)
            ),
        ));
    }
}

/// Posted documents of the type `K` of the organization that come before `doc` in its year, found
/// by the index of the documents of a period (organization × type × the year up to the date of
/// `doc`): the form recalculates from them.
pub(crate) fn earlier_in_year<K: Kind>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Document>> {
    let from = dates::first_day_of_year(doc.date);
    Ok(ctx
        .documents_of_period(&doc.org, K::CODE, from, doc.date)?
        .into_iter()
        .filter(|d| d.id != doc.id)
        .filter(|d| d.date < doc.date || (d.date == doc.date && doc.seq > 0 && d.seq < doc.seq))
        .collect())
}
