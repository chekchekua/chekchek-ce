//! The reminders of the returnable financial aid that may be an object of the tax on withdrawn
//! capital (пп. 135.2.1.7 ПКУ). The program does not know whether the recipient is a related
//! person, so it charges nothing itself: it names the condition and the document.
//!
//! * The aid to a related person is an object of the year it is given in, «незалежно від наявності
//!   умови про повернення» (abs. 3; the event — пп. 137.10.4.1).
//! * The aid to any other person is an object only in the part not returned within 12 calendar
//!   months that start from the month after the month it was given in (abs. 2; the event — the year
//!   in which that term ends, пп. 137.10.4.3).
//! * The aid to a resident of Дія Сіті on the special conditions is no object.
//!
//! A loan with interest is not «поворотна фінансова допомога» (пп. 14.1.257), and the port
//! `AidPayments` does not give it.

use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::ports::{AidGiven, AidPayments};
use module_sdk_ledger::prelude::*;

use crate::documents::capital_withdrawal::CapitalWithdrawal;
use crate::domain::format::money;
use crate::domain::withdrawal::WithdrawalKind;
use crate::extensions::dividend_payment::natural_person;
use crate::model::norms::DIIA_AID_RETURN_MONTHS;

/// The month in which the term to return the aid given on `date` ends, `months` after the month it
/// was given in: 22.12.2026 → December 2027.
fn last_month(date: Date, months: i32) -> Period {
    Period::of(date).add_months(months)
}

/// The reminders for the months `from..=period`: the aid given in them, and the aid whose term to
/// return ends in them. An aid whose operation is already entered is not named.
pub fn reminders(ctx: &ReadCtx<'_>, org: &Id, from: Period, period: Period) -> Result<Vec<String>> {
    let Some(port) = ctx.port::<dyn AidPayments>() else {
        return Ok(Vec::new());
    };
    let Some(months) = DIIA_AID_RETURN_MONTHS.on(ctx, period.last_day())? else {
        return Ok(Vec::new());
    };
    let months = i32::try_from(months)
        .map_err(|_| Error::internal(format!("строк повернення допомоги — {months} місяців")))?;

    let given = |first: Period, last: Period| {
        port.given(
            ctx,
            org,
            first.first_day(),
            last.last_day(),
            period.last_day(),
        )
    };
    let term_ago = |p: Period| p.add_months(-months);

    let mut out = Vec::new();
    for aid in given(from, period)? {
        if !entered(ctx, org, &aid)? {
            out.push(given_text(ctx, &aid, months)?);
        }
    }
    for aid in given(term_ago(from), term_ago(period))? {
        if aid.left.is_positive() && !entered(ctx, org, &aid)? {
            out.push(overdue_text(ctx, &aid, months)?);
        }
    }
    Ok(out)
}

/// Whether a posted operation of the kind «Фінансова допомога…» already takes the aid: entered on
/// its payment or, without a basis, for the same recipient since the day of the payment.
fn entered(ctx: &ReadCtx<'_>, org: &Id, aid: &AidGiven) -> Result<bool> {
    let posted = ctx.find::<CapitalWithdrawal>(&DocFilter {
        org: Some(*org),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        from: Some(aid.date),
        ..Default::default()
    })?;
    Ok(posted
        .iter()
        .map(|d| &d.header)
        .filter(|h| h.kind == WithdrawalKind::FinAidNonresident)
        .any(|h| match h.basis {
            Some(basis) => basis.id() == aid.payment,
            None => h.counterparty.is_some_and(|c| c.id() == aid.counterparty),
        }))
}

/// «200 000,00 грн від 22.12.2026 — Остапчук А. В., договір «Договір позики № ПЗ-1»».
fn aid_text(ctx: &ReadCtx<'_>, aid: &AidGiven) -> Result<String> {
    let name = |id: &Id| -> Result<String> {
        Ok(ctx
            .catalog_item_opt(id)?
            .map_or_else(|| "картки немає".to_string(), |c| c.name))
    };
    Ok(format!(
        "{} грн від {} — {}, договір «{}»",
        money(aid.amount),
        format_date_ua(aid.date),
        name(&aid.counterparty)?,
        name(&aid.contract)?
    ))
}

fn given_text(ctx: &ReadCtx<'_>, aid: &AidGiven, months: i32) -> Result<String> {
    let person = if natural_person(ctx, &aid.counterparty)? {
        " Для фізичної особи ПКУ має й виняток: допомога, що не входить до її оподатковуваного доходу за ст. 165. Чи стосується він поворотної допомоги пов'язаній особі, ще уточнюється."
    } else {
        ""
    };
    Ok(format!(
        "Видано поворотну фінансову допомогу {}, а «Операції з виведення капіталу (Дія Сіті)» на неї немає. Якщо отримувач — пов'язана особа, податок виникає за {} рік незалежно від строку повернення: введіть операцію на підставі платежу. Якщо не пов'язана — лише з того, що не повернуть до {}. Якщо отримувач сам резидент Дія Сіті на особливих умовах, податку немає.{person}",
        aid_text(ctx, aid)?,
        Period::of(aid.date).year(),
        format_date_ua(last_month(aid.date, months).last_day()),
    ))
}

fn overdue_text(ctx: &ReadCtx<'_>, aid: &AidGiven, months: i32) -> Result<String> {
    let end = last_month(aid.date, months);
    Ok(format!(
        "Поворотну фінансову допомогу {} не повернуто за {months} місяців: лишилося {} грн. Якщо отримувач — непов'язана особа й не резидент Дія Сіті на особливих умовах, залишок на {} оподатковується за {} рік: введіть «Операцію з виведення капіталу (Дія Сіті)» виду «{}» з базою {}. Якщо перебіг строку зупиняли суд чи форс-мажор, він довший",
        aid_text(ctx, aid)?,
        money(aid.left),
        format_date_ua(end.last_day()),
        end.year(),
        WithdrawalKind::FinAidNonresident.label(),
        money(aid.left),
    ))
}
