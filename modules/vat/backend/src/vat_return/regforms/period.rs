//! The reporting period of the VAT return in its file: a month, or a quarter for a ФОП that chose
//! it (п. 202.3 ПКУ, Закон № 5064-IX). Covers which periods the organization files, the month in
//! the body of a quarterly return, and reading the monthly sources over a period.

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::status_doc::vat_registered_on;
use module_sdk_ledger::tax_profile::{
    ReturnOfMonth, VatPeriodKind, VatReturnPeriod, vat_return_of_month,
};
use module_sdk_ledger::xml::{FormData, ReportPeriod};

use crate::model::rates::ua_date;
use crate::vat_return::queries::filed::return_alone;
use crate::vat_return::registers::settings::{self, FirstPeriodWay};

/// Whether the organization files the return for `period` (for the reporting calendar). It does if
/// the return period of its VAT status that ends in the last month of `period` is of the same kind:
/// a month for a monthly payer, a quarter for a ФОП with a quarterly period (п. 202.1, 202.3 ПКУ;
/// read by the shared core reader `module_sdk_ledger::tax_profile::vat_return_period_ending_in`). A
/// month inside the quarter is not filed. Without a VAT status for the period, the month is filed,
/// as the flag of the card decides (`filed_by_vat_payers`).
pub(super) fn files_period(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &module_sdk_ledger::xml::ReportPeriod,
) -> Result<bool> {
    let end = period.last_day();
    let wanted = match period.kind() {
        module_sdk_ledger::xml::TaxPeriodKind::Month => {
            module_sdk_ledger::tax_profile::VatPeriodKind::Month
        }
        module_sdk_ledger::xml::TaxPeriodKind::Quarter => {
            module_sdk_ledger::tax_profile::VatPeriodKind::Quarter
        }
        module_sdk_ledger::xml::TaxPeriodKind::HalfYear
        | module_sdk_ledger::xml::TaxPeriodKind::NineMonths
        | module_sdk_ledger::xml::TaxPeriodKind::Year => return Ok(false),
    };
    if let Some(p) = module_sdk_ledger::tax_profile::vat_return_period_ending_in(
        ctx,
        org,
        end.year(),
        end.month(),
    )? {
        return Ok(p.kind() == wanted);
    }
    if module_sdk_ledger::tax_profile::vat_return_period_on(ctx, org, end)?.is_some() {
        return Ok(false);
    }
    Ok(
        wanted == module_sdk_ledger::tax_profile::VatPeriodKind::Month
            && registered_after(ctx, org, end)?.is_none()
            && ctx.is_vat_payer(org, end)?,
    )
}

/// The first day the return of `period` takes in: the day of the registration for the first period
/// of a payer (пп. «а» п. 202.1, абз. 2 п. 202.3 ПКУ), else the first day of the period.
pub(super) fn first_day(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &module_sdk_ledger::xml::ReportPeriod,
) -> Result<NaiveDate> {
    let end = period.last_day();
    let of_payer = module_sdk_ledger::tax_profile::vat_return_period_ending_in(
        ctx,
        org,
        end.year(),
        end.month(),
    )?;
    Ok(match of_payer {
        Some(p) => p.from().min(period.first_day()),
        None => period.first_day(),
    })
}

/// Keeps in the settings that the first period of a payer is declared whole, once the file that
/// takes in the month of the registration is exported (пп. «а» п. 202.1 ПКУ). Without it the way is
/// taken from what is filed ([`crate::ports::FiledFirstMonth`]), and when this return is marked as
/// filed too, two filed returns look like two returns filed apart. Written only when the month of
/// the registration has a file of its own and the accountant has not chosen the way.
pub(super) fn keep_first_period_whole(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    period: &ReportPeriod,
) -> Result<()> {
    let month = period.end();
    let reads = ctx.read();
    let ReturnOfMonth::Return(span) = vat_return_of_month(&reads, org, month)? else {
        return Ok(());
    };
    let partial = Period::of(span.from());
    if span.kind() != VatPeriodKind::Month
        || partial == month
        || return_alone(&reads, org, partial)?.is_none()
    {
        return Ok(());
    }

    let mut kept = settings::load(&reads, org, month)?;
    if kept.first_period.is_some() {
        return Ok(());
    }
    kept.first_period = Some(FirstPeriodWay::Whole);
    settings::save(ctx, org, month, &kept)
}

/// The day the organization became a VAT payer, when it is after `end`: the return is filed for the
/// tax «платником якого він є» (п. 49.2 ПКУ), and the first reporting period begins on the day of
/// the registration (пп. «а» п. 202.1), so an earlier period has no return. `None` for a payer of
/// the period and when the day of the registration is not known.
fn registered_after(ctx: &ReadCtx<'_>, org: &Id, end: NaiveDate) -> Result<Option<NaiveDate>> {
    if module_sdk_ledger::tax_profile::vat_return_period_ending_in(
        ctx,
        org,
        end.year(),
        end.month(),
    )?
    .is_some()
        || module_sdk_ledger::tax_profile::vat_return_period_on(ctx, org, end)?.is_some()
    {
        return Ok(None);
    }
    // now: a registration after the period is known only by the day the return is prepared
    let known = vat_registered_on(ctx, org, ctx.today().max(end))?;
    Ok(known.filter(|registered| *registered > end))
}

/// Refuses the return for a period before the registration as a VAT payer ([`registered_after`]).
pub(super) fn check_registered(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: &module_sdk_ledger::xml::ReportPeriod,
) -> Result<()> {
    let Some(registered) = registered_after(ctx, org, period.last_day())? else {
        return Ok(());
    };
    Err(Error::business(format!(
        "Декларацію з ПДВ за {} не подають: організація тоді не була платником ПДВ, її зареєстровано з {} (п. 49.2, пп. «а» п. 202.1 ПКУ)",
        period.label(),
        ua_date(registered)
    )))
}

/// The month written in the body of a quarterly return (`HZM`, which the form requires; it has no
/// quarter field): the last month of the period. The header says PERIOD_TYPE 2 (тимчасово, до нової
/// форми декларації за наказом Мінфіну).
pub(super) fn quarter_month(period: Period) -> module_sdk_ledger::xml::forms::Int {
    module_sdk_ledger::xml::forms::Int::from(period.month())
}

/// Every annex of a quarterly return needs the month in its body too (`HZM`, required): the last
/// month of the quarter ([`quarter_month`]).
pub(super) fn put_quarter_month(span: &VatReturnPeriod, period: Period, annexes: &mut [FormData]) {
    if span.kind() != VatPeriodKind::Quarter {
        return;
    }
    for a in annexes {
        if !a.is_set(module_sdk_ledger::xml::forms::standard::HZM.name()) {
            a.put(
                module_sdk_ledger::xml::forms::standard::HZM,
                quarter_month(period),
            );
        }
    }
}

/// The items of a source read by the month, over the months of a return period (a quarter of a
/// ФОП), in order.
pub(super) fn over<T>(
    months: &[Period],
    mut f: impl FnMut(Period) -> Result<Vec<T>>,
) -> Result<Vec<T>> {
    let mut out = Vec::new();
    for p in months {
        out.extend(f(*p)?);
    }
    Ok(out)
}

/// Checks that the period requested for the file is the organization's reporting period: a quarter
/// for a monthly payer, or a month for a ФОП with a quarterly period, is rejected with an error
/// that names the period to pick (п. 202.1, 202.3 ПКУ).
pub(super) fn check_kind(
    asked: module_sdk_ledger::xml::ReportPeriod,
    decl: &crate::vat_return::queries::declaration::Declaration,
) -> Result<()> {
    let asked_quarter = asked.kind() == module_sdk_ledger::xml::TaxPeriodKind::Quarter;
    let is_quarter = decl.span.kind() == module_sdk_ledger::tax_profile::VatPeriodKind::Quarter;
    if asked_quarter != is_quarter {
        return Err(Error::business(format!(
            "Звітний період з ПДВ організації за {} — {} (п. 202.1, 202.3 ПКУ): оберіть {}",
            decl.period_label,
            if is_quarter {
                "квартал"
            } else {
                "календарний місяць"
            },
            if is_quarter {
                format!("квартал {}", decl.span.key_month().year())
            } else {
                decl.span.key_month().label_ua()
            }
        )));
    }
    Ok(())
}

/// Warns about the file of a quarterly return (a provisional decision, until the new form): the
/// form F0200126 / J0200126 is monthly and no form for the quarter is approved yet, so the DPS may
/// not accept the file.
pub(super) fn warn_quarter_form(
    span: &VatReturnPeriod,
    notices: &mut Vec<module_sdk_ledger::notice::Notice>,
) {
    if span.kind() == VatPeriodKind::Quarter {
        notices.push(module_sdk_ledger::notice::Notice::new(
            crate::rules::VatNotice::QuarterReturnOnMonthlyForm,
            "Декларацію за квартал сформовано на чинній формі, розрахованій на місяць (Порядок № 21; нової форми для квартального звітного періоду ФОП ще немає): у заголовку — ознака кварталу, у полі звітного місяця — останній місяць кварталу. ДПС може такий файл не прийняти — перевірте квитанцію (тимчасове рішення, правило уточнюється)",
        ));
    }
}
