//! `finance.loan_interest_taxed_on_accrual`: the company, as tax agent, withholds the ПДФО and the
//! military levy from the interest accrued to a lender who is an individual (Дт 684 Кт 641 «ПДФО»,
//! Дт 684 Кт 642 «Військовий збір»), so in every month the taxes equal the interest × the rate.
//!
//! **Basis.** ПКУ пп. 170.4.1 (the tax agent is the person that accrues the interest), пп. 170.4.3
//! (the interest is taxed finally when it is accrued), пп. 167.5.1 (18 %); п. 16-1 підрозд. 10 розд.
//! XX (5 %).
//!
//! **The owner of the rule**: the finance module, whose closing step and repayments withhold the
//! taxes themselves ([`crate::queries::interest_tax`]). The rule reads the ledger, so it names the
//! months closed by an earlier release, which did not withhold them, and the interest entered as a
//! manual operation. A difference of more than one kopeck per accrual is a warning (`In·Warn`):
//! the closed months are for the accountant to correct.

use module_sdk_ledger::format;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Area, Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RuleMeta,
};
use serde::Serialize;

use crate::queries::interest_tax::{self, Taxed};

/// Code of the rule.
pub const CODE: &str = "finance.loan_interest_taxed_on_accrual";

/// The account of the interest accrued (Інструкція № 291, субрах. 684).
const INTEREST: &str = module_sdk_ledger::acc::ACCRUED_INTEREST.code();

/// See the module documentation.
pub struct LoanInterestTaxedOnAccrual;

/// The key of a finding: the month, the contract, the tax.
#[derive(Serialize)]
struct FindingKey<'a> {
    period: Period,
    contract: Id,
    tax: &'a str,
}

/// The details of a finding: the key, the interest, the rate (percent), what is due and what was
/// withheld.
#[derive(Serialize)]
struct FindingDetails<'a> {
    #[serde(flatten)]
    key: FindingKey<'a>,
    accrued: Amount,
    rate: kernel::Percent,
    due: Amount,
    withheld: Amount,
    difference: Amount,
}

impl Invariant for LoanInterestTaxedOnAccrual {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> &str {
        "З відсотків за позикою фізичній особі утримано ПДФО і військовий збір за ставками"
    }

    fn norm(&self) -> &str {
        "ПКУ пп. 170.4.1 (податковий агент — особа, яка нараховує проценти), пп. 170.4.3 (проценти оподатковуються під час нарахування), пп. 167.5.1 (18 %); п. 16¹ підрозд. 10 розд. XX (військовий збір)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(
                "Податковий кодекс України",
                "пп. 167.5.1, 170.4.1, 170.4.3",
                2026,
                12,
                25,
            ))
            .also(Basis::verified(
                "Податковий кодекс України",
                "п. 16¹ підрозд. 10 розд. XX",
                2026,
                12,
                25,
            ))
            .area("finance")
            .level(Level::L3)
            .gate(Gate::Integrity)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(Cost::PerOrgPeriod)
            .accounts(&[INTEREST])
            .legal_paths(&[
                "manual_operation",
                module_sdk_ledger::closing::MONTH_CLOSING,
            ])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let read = &ctx.read;
        let entries = read.gl_entries(&EntryQuery {
            org: Some(*org),
            from: area.from,
            to: area.to,
            account: Some(INTEREST.to_string()),
            ..Default::default()
        })?;
        for (period, c, m) in interest_tax::taxed_by_month(read, &entries)? {
            if !m.accrued.is_positive() {
                continue;
            }
            let lender = read.catalog_item(&c.counterparty)?.name;
            let r = interest_tax::rates(read, period.last_day())?;
            for (what, rate, withheld) in [
                ("ПДФО", r.pdfo, m.pdfo),
                ("військовий збір", r.military_levy, m.military_levy),
            ] {
                out.extend(finding(
                    period,
                    (c.id, &c.title(), &lender),
                    &m,
                    (what, rate, withheld),
                )?);
            }
        }
        Ok(())
    }
}

/// The finding of one tax of a month; `None` if it is withheld (a kopeck of rounding per accrual is
/// tolerated).
fn finding(
    period: Period,
    (contract, title, lender): (Id, &str, &str),
    m: &Taxed,
    (what, rate, withheld): (&str, kernel::Percent, Amount),
) -> Result<Option<Finding>> {
    let due = m.accrued.percent(rate, Rounding::Kopeck);
    let difference = withheld - due;
    if difference.abs() <= Amount::from_scaled(m.accruals.max(1)) {
        return Ok(None);
    }
    let percent = rate.value().normalize();
    let key = || FindingKey {
        period,
        contract,
        tax: what,
    };
    let f = Finding::new(format!(
        "{}: за договором {title} нараховано проценти {} ({lender}), утримано {what} {}, а за ставкою {percent} % — {}",
        format::period_title(period),
        format::money(m.accrued),
        format::money(withheld),
        format::money(due)
    ))
    .key(serde_json::to_value(key())?)
    .at(period.last_day())
    .magnitude(difference.abs().decimal())
    .cause("Підприємство, яке нараховує фізичній особі (зокрема підприємцю) проценти за позикою, — податковий агент: воно утримує ПДФО і військовий збір під час нарахування (пп. 170.4.1, 170.4.3 ПКУ). До оновлення програма цих податків з процентів не утримувала")
    .fix("Якщо податки не утримано, відкрийте місяць, введіть ручну операцію датою нарахування процентів: Дт 684 Кт 641 (ПДФО) і Дт 684 Кт 642 (військовий збір) з позикодавцем і договором, закрийте місяць знову, сплатіть податки й подайте уточнюючий розрахунок з рядком позикодавця в додатку 4ДФ")
    .details(serde_json::to_value(FindingDetails {
        key: key(),
        accrued: m.accrued,
        rate,
        due,
        withheld,
        difference,
    })?);
    Ok(Some(f))
}
