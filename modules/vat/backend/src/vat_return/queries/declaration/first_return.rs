//! The first return of a VAT payer: what is carried into it from an earlier registration, and the
//! month of a registration not on its first day.
//!
//! The balance of line 21 belongs to the registration it arose in: the last return of a payer is that
//! of the annulment (п. 184.6 ПКУ), and a refund of its balance does not depend on a later
//! registration (п. 184.9), so line 16.1 of the first return is blank (unverified: no norm forbids
//! the carry in so many words). The accountant is told of the balance.
//!
//! An earlier release drew up a return for every month, so a return of the partial month of the
//! registration may be there apart. The law asks for one return, from the day of the registration
//! to the end of the first full month (пп. «а» п. 202.1 ПКУ), and does not say what to do about a
//! return of the partial month that is filed. Temporary ([`crate::ports::FiledFirstMonth`]): a filed
//! month with tax to pay is taken in by the return of the first period, and its own is corrected to
//! zero; one with a negative value is not declared again. The remark names the other way.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::{
    FiledMonth, FirstMonths, VatReturnPeriod, vat_first_months, vat_first_return,
    vat_return_periods,
};
use module_sdk_ledger::xml::{ReportPeriod, filing};

use super::figures::first_period;
use super::month::{MonthInput, month};
use crate::model::rates::{money, ua_date};
use crate::rules::VatReturnNotice;
use crate::vat_return::domain::lines::{L9, L17, L18, L21};
use crate::vat_return::queries::filed::{
    DECLARATION_FORMS, Filed, Revision, corrected_to_zero, return_alone,
};

/// The remark of the first return of a new registration about the balance of line 21 of the last
/// return of the registration before it.
pub fn previous_balance_note(
    ctx: &dyn PostingReads,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<Option<Notice>> {
    let Some(registered) = vat_first_return(ctx, org, span)? else {
        return Ok(None);
    };
    let (Some(first), Some(before)) = (first_period(ctx, org)?, registered.pred_opt()) else {
        return Ok(None);
    };
    let periods = vat_return_periods(ctx, org, first.first_day(), before)?;
    let Some(last) = periods.last() else {
        return Ok(None);
    };

    let filed = Filed::load(ctx, org, None)?;
    let balance = match filed.for_carry(last.key_month()) {
        Some(revision) => revision.vat(&L21),
        None => {
            let of_last = month(ctx, org, last.key_month(), &filed, &MonthInput::default())?;
            of_last.totals.r21
        }
    };
    if !balance.is_positive() {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        VatReturnNotice::PreviousRegistrationBalance,
        format!(
            "Рядок 16.1 порожній: від'ємне значення {} залишилося в останній декларації попередньої реєстрації ({}), а ця декларація — перша після реєстрації {}. До нової реєстрації його не переносять: на відшкодування за останньою декларацією нова реєстрація не впливає (п. 184.6, 184.9 ПКУ; норму ще звіряємо)",
            money(balance).replace('\u{a0}', " "),
            last.label(),
            ua_date(registered)
        ),
    )))
}

/// The remark of the return `span` about a return of the partial month before it; `None` for a
/// period that takes in no partial month, or when nothing was drawn up apart.
pub fn partial_month_note(
    ctx: &dyn PostingReads,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<Option<Notice>> {
    if !module_sdk_ledger::xml::in_app(ctx.app()) {
        return Ok(None);
    }
    let Some(FirstMonths {
        period: first,
        filed_month,
    }) = vat_first_months(ctx, org, span)?
    else {
        return Ok(None);
    };
    let partial = Period::of(first.from());
    let filed = filing::filed_day(ctx, org, DECLARATION_FORMS, span.key_month())?.is_some();
    let words = FirstPeriodWords {
        month: partial.label_ua(),
        next: span.key_month().label_ua(),
        from: ua_date(first.from()),
        to: ua_date(first.to()),
    };

    Ok(match (filed_month, filed) {
        (None, true) => None,
        (None, false) => drawn_up(ctx, org, partial)?.then(|| words.not_marked()),
        (Some(FiledMonth::TakenIn), true) => None,
        (Some(FiledMonth::TakenIn), false) => {
            if corrected_to_zero(ctx, org, partial)? {
                return Ok(None);
            }
            return_alone(ctx, org, partial)?.map(|apart| words.taken_in(&apart))
        }
        (Some(FiledMonth::Apart), _) => {
            let payable =
                return_alone(ctx, org, partial)?.is_some_and(|r| r.vat(&L18).is_positive());
            Some(match filed {
                true => words.both_filed(payable),
                false => words.filed_apart(payable),
            })
        }
    })
}

/// The first period of a payer registered not on the first day of a month, in the words of the
/// remarks.
struct FirstPeriodWords {
    /// The month of the registration: «березень 2026».
    month: String,
    /// The first full month.
    next: String,
    from: String,
    to: String,
}

/// What the remarks advise where the law is silent.
const NO_NORM: &str = "Норми для такого випадку немає (тимчасове рішення, правило уточнюється): щоб бути певним, зверніться до ДПС за індивідуальною податковою консультацією (ст. 52 ПКУ)";

impl FirstPeriodWords {
    /// A file of the partial month is there, without the mark of the filing.
    fn not_marked(&self) -> Notice {
        let FirstPeriodWords {
            month, from, to, ..
        } = self;
        Notice::new(
            VatReturnNotice::FirstPeriodFileNotMarked,
            format!(
                "За {month} є окремий файл декларації, а перший звітний період — {from} – {to}, і декларація за нього одна (пп. «а» п. 202.1 ПКУ). Якщо файл за {month} не подано, подавайте лише цю декларацію. Якщо подано, позначте його прийнятим у «Регламентованій звітності»: програма підкаже, що робити з поданою"
            ),
        )
    }

    /// This return takes the partial month in, and its own return waits for the correction to zero.
    fn taken_in(&self, apart: &Revision) -> Notice {
        let FirstPeriodWords {
            month,
            next,
            from,
            to,
        } = self;
        let sum = |line| money(apart.vat(line)).replace('\u{a0}', " ");
        let (liabilities, credit, payable) = (sum(&L9), sum(&L17), sum(&L18));
        Notice::new(
            VatReturnNotice::FirstPeriodTakesMonthIn,
            format!(
                "Декларацію за {month} подано окремо, а перший звітний період — {from} – {to}, і декларація за нього одна (пп. «а» п. 202.1 ПКУ). Операції за {month} включено в цю декларацію. До її подання складіть до поданої за {month} «Уточнюючий розрахунок з ПДВ», що зводить її показники до нуля: рядок 9 — {liabilities}, рядок 17 — {credit}, рядок 18 — {payable}. Інакше {payable} буде нараховано двічі. Інший шлях — подати декларацію лише за {next}, а подану не змінювати: оберіть його в блоці «Налаштування декларації». Тоді податок за перший період формально занижено на {payable}. {NO_NORM}"
            ),
        )
    }

    /// The partial month keeps its own return; `payable` — it gave tax to pay, so the accountant
    /// chose this way.
    fn filed_apart(&self, payable: bool) -> Notice {
        let FirstPeriodWords {
            month,
            next,
            from,
            to,
        } = self;
        let other = if payable {
            format!(
                "Так обрано в блоці «Налаштування декларації». Інший шлях — одна декларація за весь період і уточнюючий розрахунок до поданої за {month}, що зводить її до нуля: оберіть «За весь перший період»"
            )
        } else {
            format!(
                "Від'ємне значення з поданої — у рядку 16.1. Інший шлях — одна декларація за весь період і уточнюючий розрахунок до поданої за {month}. Разом з таким розрахунком цю декларацію не подавайте: операцій за {month} у ній немає"
            )
        };
        Notice::new(
            VatReturnNotice::FirstPeriodFiledApart,
            format!(
                "Декларацію за {month} подано окремо, хоча перший звітний період — {from} – {to} (пп. «а» п. 202.1 ПКУ). Ця декларація — лише за {next}: операцій за {month} у ній немає, щоб не нарахувати податок двічі. {other}. {NO_NORM}"
            ),
        )
    }

    /// Both returns were filed apart.
    fn both_filed(&self, payable: bool) -> Notice {
        let FirstPeriodWords {
            month,
            next,
            from,
            to,
        } = self;
        let whole = if payable {
            format!(
                ". Якщо декларацію за {next} подано вже з операціями за {month}, оберіть «За весь перший період» у блоці «Налаштування декларації»"
            )
        } else {
            String::new()
        };
        Notice::new(
            VatReturnNotice::FirstPeriodBothFiled,
            format!(
                "Перший звітний період — {from} – {to} (пп. «а» п. 202.1 ПКУ), а декларації подано окремо за кожен місяць. Якщо суми в них правильні, податок разом той самий. За буквою норми потрібні два уточнюючі розрахунки: до поданої за {month} — у нуль, до поданої за {next} — з операціями за {month}. Другий збільшує податок, тож можливий штраф 3 % (п. 50.1 ПКУ); правило уточнюється{whole}"
            ),
        )
    }
}

/// Whether a file of the return of `month` waits for its receipt.
fn drawn_up(ctx: &dyn PostingReads, org: &Id, month: Period) -> Result<bool> {
    let book = filing::book(ctx, org)?;
    let period = ReportPeriod::month(month);
    Ok(DECLARATION_FORMS
        .iter()
        .any(|form| book.state(form, &period, None).exported_on().is_some()))
}
