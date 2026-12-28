//! Рядок 5 of розділ I: the penalty (пеня) the payer counts itself on the ESV it accrued more in a
//! «Уточнюючий» (рядок 4).
//!
//! * Ч. 10 ст. 25 Закону № 2464-VI: «На суму недоїмки нараховується пеня з розрахунку 0,1 відсотка
//!   суми недоплати за кожний день прострочення платежу»; ч. 13: the count «починається з першого
//!   календарного дня, що настає за днем закінчення строку внесення відповідного платежу, до дня
//!   його фактичної сплати (перерахування) включно».
//! * Інструкція № 449, розд. VII п. 5: Y = S × K × 0,1 %, rounded to the kopeck; a payer that found
//!   the underpayment itself shows the penalty in the report.
//! * П. 9-22 розд. VIII of the law: no penalty from the start of the martial law to 01.08.2023, so
//!   the norm `payroll.esv_penalty_daily_rate` starts on that day.
//! * Порядок № 4, розд. II, підрозд. 1: «рядок 5 — … сума пені з розрахунку 0,1 %, зазначених у
//!   графі 4 сум, за кожен день прострочення платежу».
//!
//! The day of payment is given by the accountant (the parameter [`PAID_ON`] of the form): the
//! payments of ESV are posted for the contribution as a whole, so which of them paid this
//! underpayment is not known from the books. Without it рядок 5 stays empty, with a remark.

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::kernel::{Amount, Days, Exact, Rounding, format_amount_ua, format_date_ua};
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::{DocState, FieldValue, FillRequest, Filled};

use crate::payroll::model::norms::ESV_PENALTY_DAILY_RATE;
use crate::payroll::rules::notices::PayrollFormNotice;

/// The parameter of the form: the day the ESV accrued more was paid.
const PAID_ON: &str = "esvPaidOn";

/// The description of the parameter, for the packages of the three editions.
pub(super) fn paid_on_param() -> FieldMeta {
    FieldMeta::date(PAID_ON, "Донарахований ЄСВ сплачено").hint(
        "Для уточнюючого розрахунку: дата сплати донарахованого внеску, за якою рахується пеня в рядку 5",
    )
}

/// The last day to pay the ESV of `month`: the 20th of the next month (ч. 8 ст. 9 Закону
/// № 2464-VI), moved off a day off (Інструкція № 449, розд. IV, п. 5).
fn due(ctx: &ReadCtx<'_>, month: Period) -> Result<NaiveDate> {
    let day = keys::ESV_PAYMENT_DAY.on(ctx, month.last_day())?;
    let last = month.next().last_day();
    let nominal = last
        .with_day(day.min(last.day()))
        .ok_or_else(|| Error::internal(format!("числа {day} немає в місяці")))?;
    Ok(NormCalendar::load(ctx)?.next_working_day(nominal))
}

/// Fills рядок 5 of a «Уточнюючий» for each of the `months` (with its column of the main part) that
/// has рядок 4.
pub(super) fn fill(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    months: &[(Period, &str)],
    mut filled: Filled,
) -> Result<Filled> {
    if req.state != DocState::Clarifying {
        return Ok(filled);
    }
    let accrued_more: Vec<(Period, &str, Amount)> = months
        .iter()
        .filter_map(|(month, column)| {
            let line = filled.main.values.get(&format!("R0104{column}"))?;
            Some((*month, *column, Amount::new(line.as_decimal()?)))
        })
        .filter(|(_, _, sum)| sum.is_positive())
        .collect();
    if accrued_more.is_empty() {
        return Ok(filled);
    }

    let given = req
        .params
        .get(PAID_ON)
        .and_then(Value::as_str)
        .map(str::trim);
    let Some(raw) = given.filter(|s| !s.is_empty()) else {
        let sums: Vec<String> = accrued_more
            .iter()
            .map(|(month, _, sum)| format!("{} — {} грн", month.label_ua(), format_amount_ua(*sum)))
            .collect();
        return Ok(filled.notice(Notice::new(
            PayrollFormNotice::EsvPenaltyDateMissing,
            format!(
                "Донараховано єдиний внесок ({}), а дату його сплати не вказано: пеню в рядку 5 не пораховано. Вкажіть дату в полі «Донарахований ЄСВ сплачено»",
                sums.join("; ")
            ),
        )));
    };
    let Ok(paid) = NaiveDate::parse_from_str(raw, "%Y-%m-%d") else {
        return Ok(filled.error(
            format!("params.{PAID_ON}").as_str(),
            format!("Дата «{raw}» має бути у форматі РРРР-ММ-ДД"),
        ));
    };

    for (month, column, sum) in accrued_more {
        let due = due(ctx, month)?;
        let late = Days::between(due, paid).get() - 1;
        let Some(rate) = ESV_PENALTY_DAILY_RATE.on(ctx, paid)? else {
            continue;
        };
        if late <= 0 {
            continue;
        }
        let penalty = (Exact::from(sum) * Exact::new(late.into()) * rate).round(Rounding::Kopeck);
        filled
            .main
            .values
            .insert(format!("R0105{column}"), FieldValue::from(penalty));
        filled = filled.notice(Notice::new(
            PayrollFormNotice::EsvPenaltyCounted,
            format!(
                "Пеня з єдиного внеску за {}: {} × {late} дн. × {} = {} грн (строк сплати — {}, сплачено {}). Її вказано в рядку 5; сплатіть її й проведіть як витрати на пеню",
                month.label_ua(),
                format_amount_ua(sum),
                rate.format_ua(),
                format_amount_ua(penalty),
                format_date_ua(due),
                format_date_ua(paid),
            ),
        ));
    }
    Ok(filled)
}
