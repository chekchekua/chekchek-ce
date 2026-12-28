//! The clarifying return (`C_DOC_STAN` 3, п. 50.1 «а» ПКУ): the period it corrects and the lines
//! 29, 30, 33 of «Виправлення помилок» — the difference from the return filed before and the fine
//! of three percent. The lines 31 and 32 are those of a correction inside the next reporting return
//! (the appendix ВП), which the program does not make.

use module_sdk_ledger::kernel::{Exact, TaxPeriodKind};
use module_sdk_ledger::norms::keys::{
    TAX_SELF_CORRECTION_PENALTY_RATE, TAX_SELF_CORRECTION_RELIEF,
};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::Dec0;
use module_sdk_ledger::xml::{DocState, FillRequest, filed, forms as form, journal};

use super::j0100130::J0100130;
use crate::rules::notices::ClosingFormNotice;

/// The lines of the return filed last for the period.
struct FiledReturn {
    /// Line 19: the tax of the period.
    tax: Exact,
    /// Line 22: the advance on the dividends.
    advance: Exact,
}

/// Fills the period and the lines of the correction in a clarifying return whose lines 19 and 22
/// are filled; gives the warning when no return of the period was filed from the program.
pub(super) fn set_correction(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    d: &mut form::J0100130,
) -> Result<Option<Notice>> {
    if req.state != DocState::Clarifying {
        return Ok(None);
    }
    d.HZYP = Some(req.period.year_of().get().into());
    match req.period.kind() {
        TaxPeriodKind::Quarter => d.H1KVP = true,
        TaxPeriodKind::HalfYear => d.HHYP = true,
        TaxPeriodKind::NineMonths => d.H3KVP = true,
        TaxPeriodKind::Month | TaxPeriodKind::Year => d.HYP = true,
    }
    let Some(before) = filed_return(ctx, req)? else {
        return Ok(Some(Notice::new(
            ClosingFormNotice::ClarifiedReturnMissing,
            "Рядки 29, 30 і 33 не заповнено: у журналі поданих звітів немає декларації за цей період. Порівняйте рядки 19 і 22 з поданою декларацією та впишіть різницю під час подання (п. 50.1 ПКУ)",
        )));
    };
    let now = |line: Option<Dec0>| match line {
        Some(line) => Exact::new(line.decimal()),
        None => Exact::ZERO,
    };
    let tax = now(d.R019G3) - before.tax;
    let advance = now(d.R022G3) - before.advance;
    d.R029G3 = Some(Dec0::round_uah(tax.decimal()));
    if !advance.is_zero() {
        d.R030G3 = Some(Dec0::round_uah(advance.decimal()));
    }
    let underpaid = tax.max_of(Exact::ZERO) + advance.max_of(Exact::ZERO);
    let fine = Dec0::round_uah((underpaid * fine_share(ctx, req.today)?).decimal());
    if !fine.is_zero() {
        d.R033G3 = Some(fine);
    }
    Ok(None)
}

/// The share of the underpayment that is the fine on the day of the correction. Під час воєнного
/// стану — без штрафу (пп. 69.38 підрозд. 10 розд. XX ПКУ).
fn fine_share(ctx: &ReadCtx<'_>, on: Date) -> Result<Exact> {
    if TAX_SELF_CORRECTION_RELIEF.in_force(ctx, on)? {
        return Ok(Exact::ZERO);
    }
    Ok(Exact::new(
        TAX_SELF_CORRECTION_PENALTY_RATE.on(ctx, on)?.value(),
    ))
}

/// The return of the period given last, of whatever state.
fn filed_return(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Option<FiledReturn>> {
    let packages = journal::filed_packages(ctx, &req.org, &[J0100130])?;
    let Some((submission, bytes)) = packages
        .iter()
        .filter_map(|files| files.first())
        .rfind(|(s, _)| s.period == req.period)
    else {
        return Ok(None);
    };
    let damaged =
        |e: String| Error::internal(format!("файл журналу подань {}: {e}", submission.file_name));
    let data = filed::read_form(&submission.form, bytes).map_err(damaged)?;
    let line = |tag: &str| -> Result<Exact> {
        // The forms do not write zeros: a line that is not in the file is one.
        Ok(match filed::number(&data, tag).map_err(damaged)? {
            Some(line) => line,
            None => Exact::ZERO,
        })
    };
    Ok(Some(FiledReturn {
        tax: line("R019G3")?,
        advance: line("R022G3")?,
    }))
}
