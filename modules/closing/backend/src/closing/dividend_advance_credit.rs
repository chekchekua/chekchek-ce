//! The advance on the dividends paid (п. 57.1-1 ПКУ) at the end of the year, a part of the step
//! `closing.profit_tax`: the advance is lowered by the dividends received after the payments, and
//! what the tax of the year covers is credited.

use module_sdk_ledger::acc;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord as _;
use module_sdk_ledger::xml::forms::Dec0;

use super::profit_tax::ProfitTaxComputation;
use crate::domain::format::money;
use crate::regforms::j0111630::{AvValues, dividend_advance_values};
use crate::registers::dividend_advance::{AdvanceOp, DividendAdvanceRecord, accrued_by_payments};
use crate::rules::notices::ClosingNotice;

/// ПКУ абз. 4, 5 пп. 57.1-1.2: the advance payments on the dividends are credited against the tax of
/// the year (line 16.4.1 of the appendix ЗП), and the rest is carried to the next years. The credit
/// of the year is recorded at its end.
pub(super) fn credit_dividend_advance(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    c: &ProfitTaxComputation,
    out: &mut StepOutcome,
) -> Result<()> {
    let (av, zp) =
        dividend_advance_values(read, org, period, Dec0::round_uah(c.tax.decimal()), c.rate)?;
    if let Some(av) = av {
        lower_dividend_advance(read, org, period, &av, out)?;
    }
    let Some(z) = zp.filter(|z| !z.r01641.is_zero()) else {
        return Ok(());
    };
    out.movements.movement(
        DividendAdvanceRecord {
            operation: AdvanceOp::Credited,
            amount: Amount::new(z.r01641.decimal()),
            excess: Amount::ZERO,
            base: Amount::ZERO,
        }
        .receipt(),
    );
    out.diagnostics.push(Diagnostic::from(Notice::new(ClosingNotice::ProfitTaxDividendAdvance,
            format!(
                "Авансові внески при виплаті дивідендів зараховано у зменшення податку на прибуток за {} рік: {} (рядок 16.4.1 додатка ЗП); на наступні роки переноситься {} (рядок 16.4.2, абз. 5 пп. 57.1-1.2 ПКУ)",
                period.year(),
                money(Amount::new(z.r01641.decimal())),
                money(Amount::new(z.r01642.decimal()))
            ))));
    Ok(())
}

/// Lowers the advance accrued by the payments of the year to line 6 АВ when the parent company
/// received dividends after them (пп. 57.1-1.3 абз. 2 ПКУ): line 16.3 ЗП of the next year is what
/// the register has accrued less what is credited. Only when all the dividends are paid: while a
/// debt on 671 is left, line 1 holds a part of the dividends the payments accrued the advance from.
fn lower_dividend_advance(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    av: &AvValues,
    out: &mut StepOutcome,
) -> Result<()> {
    let to = period.last_day();
    if (av.r2 + av.r3).is_zero() {
        return Ok(());
    }
    let owed = read.account_net(
        org,
        &AccountQuery::new(acc::DIVIDENDS_PAYABLE.code()),
        MomentBound::end_of_day(to),
    )?;
    let (amount, _, base) =
        accrued_by_payments(read, org, period.year_start().first_day(), to, None)?;
    let extra = amount - Amount::new(av.r6.decimal());
    // Less than a hryvnia is the rounding of the form.
    if !owed.is_zero() || Dec0::round_uah(base.decimal()) <= av.r5 || !extra.is_positive() {
        return Ok(());
    }
    out.movements.movement(
        DividendAdvanceRecord {
            operation: AdvanceOp::Accrued,
            amount: -extra,
            excess: Amount::ZERO,
            base: Amount::new(av.r5.decimal()) - base,
        }
        .receipt(),
    );
    out.diagnostics.push(Diagnostic::from(Notice::new(
        ClosingNotice::ProfitTaxDividendAdvance,
        format!(
            "Авансовий внесок при виплаті дивідендів за {} рік зменшено на {}: підприємство отримало дивіденди вже після виплати своїх (рядок 2 додатка АВ), тож за рік внесок становить {} (рядок 6, пп. 57.1-1.3 ПКУ)",
            period.year(),
            money(extra),
            money(Amount::new(av.r6.decimal()))
        ),
    )));
    Ok(())
}
