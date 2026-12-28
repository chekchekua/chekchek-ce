//! What the act withholds of the fee on its date ([`withholdings`]) and the explanation of what it
//! takes of the advances paid before it.

use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Unit, Val};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_treaty::TreatyRate;

use super::{GphActHeader, advance, insurance};
use crate::domain::text::fmt_amount;
use crate::payroll::calc::T_TAXES;
use crate::payroll::domain::rules;
use crate::payroll::explain::payments::reasons::GPH_TREATY_RATE;
use crate::payroll::model::rates::Rates;
use crate::payroll::rules::notices::PayrollDocNotice;

/// PDFO and the military levy of a fee and the net to pay (rule `payroll.gph_withholding`,
/// [`withholdings`]), withheld by the act on its date (ПКУ пп. 168.1.1, 168.1.5).
pub(super) struct Withholdings {
    /// The PDFO rate: 18 % (п. 167.1), 5 % for the gig fee of a Дія Сіті specialist, the rate of a
    /// treaty if it is smaller.
    pub rate: Percent,
    pub pdfo: Amount,
    pub military_levy: Amount,
    /// The PDFO base of the taxed premiums and the part of `pdfo` on it ([`insurance`]).
    pub premium: (Amount, Amount),
    /// The traces of `pdfo`, `militaryLevy` and `toPay` (while the recording is on).
    traces: [Option<Trace>; 3],
    /// The trace of the PDFO on the premiums (`insurancePdfo`).
    premium_trace: Option<Trace>,
}

/// The income of the performer the act taxes.
#[derive(Clone, Copy)]
pub(super) struct Income {
    pub fee: Amount,
    /// The pay for the annual break ([`super::breaks`]).
    pub breaks: Amount,
    /// The insurance premiums: taxed above the limit, not paid to the performer.
    pub premium: insurance::PremiumSums,
}

impl Income {
    fn fee_t(self, c: &mut Calc) -> Val {
        c.amount("fee", self.fee, || Source::field("amount"))
    }

    fn breaks_t(self, c: &mut Calc) -> Val {
        c.amount("breakPay", self.breaks, || Source::field("breakPay"))
    }

    /// The fee and the pay for the breaks.
    fn paid_t(self, c: &mut Calc) -> Val {
        let fee = self.fee_t(c);
        if self.breaks.is_zero() {
            return fee;
        }
        let breaks = self.breaks_t(c);
        c.add(&fee, &breaks)
    }
}

/// The withholdings of `income`: `round2(fee × rate)` without the social tax benefit (абз. 2 пп.
/// 169.2.3 ПКУ: not «заробітна плата»), the military levy `round2(fee × rate)` (пп. 1.3 п. 16¹
/// підрозд. 10 розд. XX), the net `fee − pdfo − levy`. The pay for the annual break is added at the
/// general rate of п. 167.1 also when the fee has the rate of a Дія Сіті resident, and to the base
/// of the levy; so are the taxed premiums, with the coefficient of п. 164.5. With the `treaty` of a
/// nonresident each PDFO rate is not above its rate; the levy does not change ([`module_sdk_ledger::tax_treaty`]).
/// The premiums are taxed at the general rate.
pub(super) fn withholdings(
    income: Income,
    rates: &Rates,
    preferential: bool,
    treaty: Option<TreatyRate>,
    ex: Explain<'_>,
) -> Withholdings {
    use crate::payroll::explain::payments::GPH_WITHHOLDING;
    let mut c = ex.calc();
    let (paid, rate) = pdfo_paid_t(&mut c, income, rates, preferential, treaty);
    let (pdfo, premium) = if income.premium.taxed().is_zero() {
        (paid, (Amount::ZERO, Amount::ZERO))
    } else {
        let (base, tax) = premium_tax_t(&mut c, income.premium, rates);
        (c.add(&paid, &tax), (base.amount(), tax.amount()))
    };
    let pdfo_trace = c.finish(GPH_WITHHOLDING, &pdfo);
    let premium_trace = if income.premium.taxed().is_zero() {
        None
    } else {
        let mut c = ex.calc();
        let (_, tax) = premium_tax_t(&mut c, income.premium, rates);
        c.finish(GPH_WITHHOLDING, &tax)
    };

    let mut c = ex.calc();
    let base = levy_base_t(&mut c, income, rates);
    let levy_rate = rates.military_levy_rate_t(&mut c, "rate");
    let ml = rules::military_levy_t(&mut c, &base, &levy_rate);
    let ml_trace = c.finish(GPH_WITHHOLDING, &ml);

    let mut c = ex.calc();
    let net = income.paid_t(&mut c);
    let p = c.amount("pdfo", pdfo.amount(), || Source::field("pdfo"));
    let net = c.sub_nonzero(&net, &p);
    let m = c.amount("militaryLevy", ml.amount(), || {
        Source::field("militaryLevy")
    });
    let net = c.sub_nonzero(&net, &m);
    Withholdings {
        rate,
        pdfo: pdfo.amount(),
        military_levy: ml.amount(),
        premium,
        traces: [pdfo_trace, ml_trace, c.finish(GPH_WITHHOLDING, &net)],
        premium_trace,
    }
}

/// The PDFO base of the taxed premiums and the PDFO on it, at the general rate.
fn premium_tax_t(c: &mut Calc, premium: insurance::PremiumSums, rates: &Rates) -> (Val, Val) {
    let (base, general) = insurance::base_t(c, premium, rates);
    let psp = rules::zero_t(c);
    let tax = rules::pdfo_t(c, &base, &psp, &general);
    (base, tax)
}

/// The PDFO of the fee and of the pay for the breaks, and the rate of the fee.
fn pdfo_paid_t(
    c: &mut Calc,
    income: Income,
    rates: &Rates,
    preferential: bool,
    treaty: Option<TreatyRate>,
) -> (Val, Percent) {
    use crate::payroll::explain::payments::reasons;
    let fee = income.fee_t(c);
    let rate = match preferential
        .then(|| rates.diia_pdfo_rate_t(c, "diiaRate"))
        .flatten()
    {
        Some(r) => c.because(r, reasons::GPH_DIIA_RATE),
        None => rates.pdfo_rate_t(c, "rate"),
    };
    let rate = with_treaty(c, rate, treaty);
    let of_fee = Percent::from_fraction(rate.decimal());
    c.note(reasons::GPH_NO_PSP);
    let psp = rules::zero_t(c);
    let pdfo = rules::pdfo_t(c, &fee, &psp, &rate);
    if income.breaks.is_zero() {
        return (pdfo, of_fee);
    }

    let breaks = income.breaks_t(c);
    let general = rates.pdfo_rate_t(c, "breakRate");
    let general = c.because(general, reasons::GIG_BREAK_RATE);
    let general = with_treaty(c, general, treaty);
    let of_break = rules::pdfo_t(c, &breaks, &psp, &general);
    (c.add(&pdfo, &of_break), of_fee)
}

/// The base of the military levy: the premiums have the coefficient of п. 164.5 only when the norm
/// `payroll.military_levy_natural` says so.
fn levy_base_t(c: &mut Calc, income: Income, rates: &Rates) -> Val {
    let paid = income.paid_t(c);
    if income.premium.taxed().is_zero() {
        return paid;
    }
    let premium = if rates.military_levy_natural {
        insurance::base_t(c, income.premium, rates).0
    } else {
        income.premium.taxed_t(c)
    };
    c.add(&paid, &premium)
}

/// `rate` of the Code, or the rate of the treaty if it is smaller.
fn with_treaty(c: &mut Calc, rate: Val, treaty: Option<TreatyRate>) -> Val {
    let Some(treaty) = treaty else {
        return rate;
    };
    let percent = c.percent("treatyRate", treaty.percent().value(), || {
        Source::field(GphActHeader::F.treaty_rate.name())
    });
    let of_treaty = rules::Hundred::new(c, "hundred", Unit::Coef).divide(c, &percent);
    let of_treaty = c.as_unit(of_treaty, Unit::Rate);
    let applied = c.min(&rate, &of_treaty);
    c.because(applied, GPH_TREATY_RATE)
}

impl Withholdings {
    /// What is left to pay of the income.
    pub fn net(&self, income: Amount) -> Amount {
        income - self.pdfo - self.military_levy
    }

    /// Puts the traces at the header fields and at the row of `taxes`.
    pub fn put(self, ex: Explain<'_>) {
        for (field, trace) in ["pdfo", "militaryLevy", "toPay"]
            .into_iter()
            .zip(self.traces)
        {
            ex.put(|| Subject::cell(T_TAXES, 0, field), trace.clone());
            ex.put(|| Subject::field(field), trace);
        }
        if self.premium_trace.is_some() {
            ex.put(
                || Subject::field(GphActHeader::F.insurance_pdfo.name()),
                self.premium_trace,
            );
        }
    }
}

/// The trace of the part `k` of what the act takes from the advances (rule
/// `payroll.gph_withholding`): the sum of the parts of the advance rows, one operand per row.
pub(super) fn advance_trace(
    ex: Explain<'_>,
    taken: &advance::Taken,
    k: usize,
) -> Result<Option<Trace>> {
    if !ex.is_on() {
        return Ok(None);
    }
    let mut c = ex.calc();
    let items = advance::operands(&mut c, taken, "advanceWithheld", k)?;
    let v = match items.len() {
        0 => rules::zero_t(&mut c),
        1 => items[0].clone(),
        _ => c.sum(&items),
    };
    let v = c.because(v, crate::payroll::explain::payments::reasons::GPH_ADVANCE);
    Ok(c.finish(crate::payroll::explain::payments::GPH_WITHHOLDING, &v))
}

/// The taxes are above the fee: the taxed premiums give no money to withhold from.
pub(super) fn debt_notice(act: &Document) -> Result<Option<Notice>> {
    let f = GphActHeader::F;
    let debt = -advance::act_amount(act, f.to_pay)?;
    if !debt.is_positive() {
        return Ok(None);
    }
    let text = format!(
        "Податки акта більші за винагороду на {} грн: утримати їх повністю немає з чого. Це борг виконавця: він повертає суму підприємству або її зараховують у рахунок наступного акта",
        fmt_amount(debt)
    );
    Ok(Some(Notice::on(
        PayrollDocNotice::GphActDebt,
        f.to_pay.error(text),
    )))
}
