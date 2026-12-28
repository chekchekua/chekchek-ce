//! A move from the general system to the single tax after the single tax earlier in the same year.
//!
//! «Такий суб'єкт господарювання може здійснити перехід на спрощену систему оподаткування один раз
//! протягом календарного року» (пп. 298.1.4 ПКУ), and the registration is refused for a second one
//! (пп. 3 п. 299.6). It is a warning: the register of the single tax payers decides, and the status
//! only records its decision.

use chrono::{Datelike, NaiveDate};
use kernel::dates::{last_day_of_month, next_day, prev_day};
use kernel::{Timeline, format_date_ua};

use super::{StatusVersion, TaxStatusHeader};
use crate::accounting::tax_profile::TaxSystem;
use crate::accounting::tax_profile::rules::OrgTax;
use crate::accounting::tax_profile::status_doc::StatusReason;
use crate::error::FieldError;
use crate::notice::{EngineRecordNotice, Notice};

/// The single tax of the calendar year before a move to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Earlier {
    /// A move from the general system within the year.
    Moved(NaiveDate),
    /// The payer of the single tax from the beginning of the year or from the state registration,
    /// through the day.
    Payer(NaiveDate),
}

fn is_single(tax: OrgTax) -> bool {
    match tax.tax_system() {
        TaxSystem::SingleTax { .. } => true,
        TaxSystem::General => false,
    }
}

/// The last of the single tax in the year of `date` before the general system in force on the eve
/// of `date`; `None` if the eve is not on the general system or the year had no single tax.
fn earlier(timeline: &Timeline<StatusVersion>, date: NaiveDate) -> Option<Earlier> {
    let eve = prev_day(date);
    let on_eve = *timeline.on(eve)?.value();
    if is_single(on_eve.tax) || !on_eve.covers(eve) {
        return None;
    }
    let mut out = None;
    let mut before: Option<bool> = None;
    for (from, v) in timeline.versions().take_while(|(from, _)| *from < date) {
        let single = is_single(v.tax);
        let within = from.year() == date.year() && from.ordinal() > 1;
        if let Some(was_single) = before {
            if single && !was_single && within && !at_registration(timeline, from) {
                out = Some(Earlier::Moved(from));
            } else if !single && was_single && within && out.is_none() {
                out = Some(Earlier::Payer(prev_day(from)));
            }
        }
        before = Some(single);
    }
    out
}

/// Whether the single tax from `date` is the choice made at the state registration and not a move:
/// the first day of the month after the month of the registration (пп. 298.1.2 абз. 1 ПКУ).
fn at_registration(timeline: &Timeline<StatusVersion>, date: NaiveDate) -> bool {
    timeline
        .on(prev_day(date))
        .and_then(|v| v.value().registration_date)
        .is_some_and(|r| date == next_day(last_day_of_month(r)))
}

/// The warning under the date of a status that moves an organization to the single tax from `date`.
/// `timeline` is without the document itself.
pub(super) fn warning(
    timeline: &Timeline<StatusVersion>,
    date: NaiveDate,
    h: &<TaxStatusHeader as crate::typed::FieldSet>::Draft,
) -> Option<Notice> {
    if h.system != Some(super::System::Single)
        || h.reason == Some(StatusReason::Registration)
        || at_registration(timeline, date)
    {
        return None;
    }
    let year = date.year();
    let on = format_date_ua(date);
    let check = format!(
        "Перевірте, чи організацію зареєстровано платником єдиного податку з {on}: без реєстрації за цей період нараховують податок загальної системи, а не єдиний"
    );
    let message = match earlier(timeline, date)? {
        Earlier::Moved(first) => format!(
            "Перехід із загальної системи на спрощену у {year} році вже був з {}. Його дозволено один раз протягом календарного року (пп. 298.1.4 ПКУ), і податкова відмовляє в реєстрації (пп. 3 п. 299.6 ПКУ). {check}",
            format_date_ua(first)
        ),
        Earlier::Payer(last) => format!(
            "У {year} році організація вже була платником єдиного податку, по {}. Податкова вважає, що в тому самому році повернутися на спрощену систему не можна (ЗІР, категорія 107.01.01, № 27877), хоча пп. 298.1.4 ПКУ обмежує лише кількість переходів. {check}",
            format_date_ua(last)
        ),
    };
    Some(Notice::on(
        EngineRecordNotice::SecondMoveToSingleTax,
        FieldError::new("date", message),
    ))
}
