//! The month of the credit by a supplier's tax invoice registered in time (п. 198.2, 198.6 ПКУ):
//! the month it is drawn up in, or any later one within the term of п. 198.6 абз. 4. The date of
//! the document names the month, and the accountant chooses it; the program only offers the month
//! of drawing up while its period can still take the credit.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format::month_genitive;
use module_sdk_ledger::typed::TypedRow;

use super::{H, awaits};
use crate::domain::rules::DeadlineRules;
use crate::model::rates::ua_date;
use crate::vat_return::queries::filed::Filed;

/// Whether the credit by a tax invoice drawn up on `drawn` and registered on `registered` can
/// still go into the month of `drawn`: the registration is in time (п. 198.6 абз. 5 ПКУ takes the
/// credit of a late one to its own period), the month is not locked, and its return is not filed
/// (a filed period changes only by a clarifying calculation, п. 50.1).
pub fn drawing_month_open(
    ctx: &dyn PostingReads,
    org: &Id,
    drawn: Date,
    registered: Date,
) -> Result<bool> {
    if registered > DeadlineRules::load(ctx, drawn)?.deadline(drawn) {
        return Ok(false);
    }
    if module_sdk_ledger::vat::locked_pending::lock_date(ctx, org)?
        .is_some_and(|lock| drawn <= lock)
    {
        return Ok(false);
    }
    Ok(!Filed::load(ctx, org, None)?.is_filed(Period::of(drawn)))
}

/// The remark of a document dated after the month its tax invoice is drawn up in, while that month
/// can still take the credit ([`drawing_month_open`]). A later month is lawful (п. 198.6 абз. 4
/// ПКУ), so the document is posted.
pub(super) fn later_month_note(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<String>> {
    let Some(drawn) = doc.header.read(H.supplier_date)? else {
        return Ok(None);
    };
    // A suspended registration ends by a decision, and its term is not the ordinary one.
    if Period::of(doc.date) <= Period::of(drawn) || doc.header.read(H.suspended_from)?.is_some() {
        return Ok(None);
    }
    let Some(registered) = doc.header.read(H.registration_date)? else {
        return Ok(None);
    };
    if !drawing_month_open(ctx, &doc.org, drawn, registered)? {
        return Ok(None);
    }
    Ok(Some(format!(
        "ПН від {} зареєстровано в строк, тож кредит за нею можна взяти вже за {}: для цього поставте дату документа не пізніше {}. Якщо залишити {}, кредит буде за {} — це теж дозволено протягом 365 днів (п. 198.6 ПКУ)",
        ua_date(drawn),
        Period::of(drawn).label_ua(),
        ua_date(Period::of(drawn).last_day()),
        ua_date(doc.date),
        Period::of(doc.date).label_ua(),
    )))
}

/// The day the right to the credit by a registration arises, which the compensating liabilities of
/// п. 198.5 ПКУ follow: the registration in ЄРПН (of an invoice whose registration was suspended,
/// the decision on it), or the date of the document when it is earlier (an invoice registered in
/// time next month gives its credit in the month it is drawn up in, п. 198.6 ПКУ). A credit moved
/// to a later month does not move the right.
pub fn credit_right_date(doc: &Document) -> Result<Date> {
    // A blank registration date means the date of the document (`fill`).
    Ok(match in_register_on(doc)? {
        Some(r) => r.min(doc.date),
        None => doc.date,
    })
}

/// The day the invoice `doc` is in ЄРПН from, before which no credit can be claimed: the decision
/// of a suspended registration (п. 19 of the Порядок ведення ЄРПН, ПКМУ № 1246), else the day of
/// the registration.
pub(super) fn in_register_on(doc: &Document) -> Result<Option<Date>> {
    Ok(match decision_on(doc)? {
        Some(decision) => Some(decision),
        None => doc.header.read(H.registration_date)?,
    })
}

/// The day of the decision that ended the suspension of the registration of `doc`; `None` without a
/// suspension or while it runs. A document written before the decision had its own field keeps the
/// decision in the date of the registration: only there it is later than the suspension, since an
/// invoice is submitted before its registration is suspended. A supplier's adjustment has one date.
fn decision_on(doc: &Document) -> Result<Option<Date>> {
    if let Some(decision) = doc.header.read(H.decision_date)? {
        return Ok(Some(decision));
    }
    let (Some(from), Some(registered)) = (
        doc.header.read(H.suspended_from)?,
        doc.header.read(H.registration_date)?,
    ) else {
        return Ok(None);
    };
    Ok((registered > from).then_some(registered))
}

/// Whether the header keeps the decision in the date of the registration, as the documents written
/// before the field of the decision do ([`decision_on`]).
pub(super) fn decision_in_registration(
    registered: Option<Date>,
    suspended_from: Option<Date>,
    decision: Option<Date>,
) -> bool {
    decision.is_none()
        && registered
            .zip(suspended_from)
            .is_some_and(|(registered, from)| registered > from)
}

/// The longer term of п. 198.6 ПКУ for a document whose own term had run out before it came into
/// force ([`DeadlineRules::lengthened_credit_day`]).
pub(super) struct Lengthened {
    pub last_day: Date,
    /// The day the document was drawn up.
    drawn: Date,
    own_days: Days,
    days: Days,
}

/// The longer term of `doc`, dated after the last day of its own one, `own`.
pub(super) fn lengthened_term(
    ctx: &dyn BoundedReads,
    doc: &Document,
    own: Date,
) -> Result<Option<Lengthened>> {
    // The supplier's invoice and adjustment name the dates alike.
    let Some(drawn) = doc.header.read(H.supplier_date)? else {
        return Ok(None);
    };
    if doc.date <= own {
        return Ok(None);
    }

    let rules = DeadlineRules::load(ctx, drawn)?;
    let later = DeadlineRules::load(ctx, doc.date)?;
    Ok(rules
        .lengthened_credit_day(&later, drawn)
        .map(|last_day| Lengthened {
            last_day,
            drawn,
            own_days: rules.credit_days,
            days: later.credit_days,
        }))
}

/// The remark of a credit that only the longer term allows ([`lengthened_term`]). `what` — «ПН» or
/// «РК».
pub fn lengthened_term_note(
    ctx: &dyn PostingReads,
    doc: &Document,
    what: &str,
) -> Result<Option<String>> {
    let own = super::own_credit_day(ctx, doc)?;
    Ok(lengthened_term(ctx, doc, own)?.map(|t| format!(
        "{what} від {}: {} днів права на податковий кредит минули {} — раніше, ніж набрав чинності довший строк, {} днів (п. 198.6 ПКУ). Чи діє він для такого документа, закон прямо не каже (норму ще звіряємо). Програма приймає кредит до {}; якщо не хочете ризикувати, візьміть індивідуальну податкову консультацію або не включайте цей ПДВ до кредиту",
        ua_date(t.drawn),
        t.own_days.get(),
        ua_date(own),
        t.days.get(),
        ua_date(t.last_day),
    )))
}

/// The remark of a document dated after the month its late tax invoice is registered in. П. 198.6
/// абз. 5 ПКУ names the period of the registration, абз. 4 keeps the right for 365 days, and
/// whether a late invoice may take a later month is read both ways. The choice is the accountant's,
/// so the document is posted.
pub(super) fn late_registration_note(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Option<String>> {
    let (Some(drawn), Some(registered), Some(from)) = (
        doc.header.read(H.supplier_date)?,
        doc.header.read(H.registration_date)?,
        in_register_on(doc)?,
    ) else {
        return Ok(None);
    };
    let month = Period::of(from);
    if registered <= DeadlineRules::load(ctx, drawn)?.deadline(drawn)
        || Period::of(doc.date) <= month
    {
        return Ok(None);
    }
    let filed = Filed::load(ctx, &doc.org, None)?.is_filed(month);
    let label = month.label_ua();
    let advice = if filed {
        format!(
            "Рекомендуємо включити суму ПДВ до {} {} року через уточнюючий розрахунок: для цього поставте дату документа від {} до {}",
            month_genitive(month.month()),
            month.year(),
            ua_date(from),
            ua_date(month.last_day())
        )
    } else {
        format!(
            "Декларацію за цей місяць ще не подано: щоб узяти кредит у ньому, поставте дату документа від {} до {}",
            ua_date(from),
            ua_date(month.last_day())
        )
    };
    Ok(Some(format!(
        "Увага! Податкова накладна зареєстрована з порушенням строку. Рекомендований період податкового кредиту: {label} року. Відображення кредиту в пізнішому періоді має неоднозначне нормативне тлумачення та може спричинити податковий спір. Якщо перевірка такого кредиту не визнає, вона нарахує штраф за п. 123.1 ПКУ. {advice}"
    )))
}

/// The number of days for which the registration of a supplier's tax invoice or adjustment `d` in
/// ЄРПН was suspended: from the date of the suspension to the day before the decision («перебіг
/// строків, зазначених у цьому пункті, переривається на період зупинення реєстрації», п. 198.6
/// ПКУ). Zero without a suspension, or while the switch
/// [`crate::model::norms::CREDIT_SUSPENSION_INTERRUPTS`] is not in force on `supplied`, the date of
/// drawing up.
pub fn suspended_days(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    d: &Document,
    supplied: chrono::NaiveDate,
) -> Result<i64> {
    // The supplier's invoice and adjustment name the dates alike.
    let Some(from) = d.header.read(H.suspended_from)? else {
        return Ok(0);
    };
    // A suspension that still runs has no end to count the days to (`suspended_days_until`).
    if awaits(d)? {
        return Ok(0);
    }
    // A blank registration date means the date of the document (`fill`).
    let until = match in_register_on(d)? {
        Some(day) => day,
        None => d.date,
    };
    if until <= from
        || !crate::model::norms::CREDIT_SUSPENSION_INTERRUPTS.in_force(ctx, supplied)?
    {
        return Ok(0);
    }
    Ok((until - from).num_days())
}

/// The days of a suspension from `from` that still runs on `today`, for a document drawn up on
/// `supplied` ([`suspended_days`] of one that has ended).
pub(super) fn suspended_days_until(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    from: Date,
    today: Date,
    supplied: Date,
) -> Result<i64> {
    Ok(
        if crate::model::norms::CREDIT_SUSPENSION_INTERRUPTS.in_force(ctx, supplied)? {
            (today - from).num_days()
        } else {
            0
        },
    )
}
