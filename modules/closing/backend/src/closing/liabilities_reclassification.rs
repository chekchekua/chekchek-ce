//! `closing.liabilities_reclassification` (92): on every quarterly balance date, the part of a
//! long-term loan repayable within 12 months after the balance date becomes the current debt on
//! long-term liabilities: Дт 501/503/505 Кт 611 (Інструкція 291, субрахунок 611; НП(С)БО 1, баланс:
//! рядок 1610 «Поточна кредиторська заборгованість за довгостроковими зобов'язаннями»).
//!
//! * The amount comes from the latest posted «Графік погашення довгострокової заборгованості» of
//!   the contract: the repayments due after the balance date and not later than 12 months after it,
//!   less what is already on 611 for the contract, but not more than the long-term balance of the
//!   contract.
//! * The difference moves in both directions: if the schedule in force (a new one after a
//!   restructuring) has less due within 12 months than 611 holds, the rest becomes long-term again,
//!   Дт 611 Кт 50x (НП(С)БО 1 розд. II п. 4).
//! * For contracts with financial terms, the target comes from the finance module (the port
//!   `module_sdk_ledger::ports::DebtSettlement`): the principal of the schedule in force that is
//!   due within 12 months. This covers long-term loans in a currency (502/504/506 → 612, in the
//!   currency, after the revaluation of step 10), lease liabilities (531/532 → 611) and other
//!   long-term liabilities (55 → 611) too. Here the difference also moves in both directions (a new
//!   schedule after an early repayment or a restructuring returns the part that is no longer due
//!   within 12 months: Дт 611 Кт 50x).
//! * A long-term loan without a schedule is listed at the year end, so that the accountant checks
//!   its current part.
//!
//! The rule [`CURRENT_PORTION_RECLASSIFIED`] `closing.current_portion_reclassified` (Т10 for the
//! closing steps): in a closed quarter whose closing is current, a dry run reproduces the rows of
//! this step, so the current part on 611 / 612 is what the schedules in force give for the 12
//! months after the balance date.

use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::catalog::Names;
use module_sdk_ledger::closing::RunningTotal;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{CurrentPortion, DebtSettlement};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Account;

use crate::documents::{ScheduleItem, current_schedules};
use crate::domain::format::money;
use module_sdk_ledger::closing::StepRecompute;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::{Basis, Cost, Gate, Level, Outcome, RuleMeta};

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.liabilities_reclassification` (92).
    pub LiabilitiesReclassificationStep = "closing.liabilities_reclassification"
);

/// Current debt of long-term liabilities in the national currency.
pub const CURRENT_PART: &str = acc::CURRENT_PORTION_OF_LONG_TERM_DEBT_UAH.code();
/// Long-term loans (synthetic).
pub const LONG_TERM: &str = acc::LONG_TERM_LOANS.code();
/// The accounts the step posts to: the long-term loans, the lease and the other long-term
/// liabilities, the current part of them.
const POSTS_TO: &[&str] = &[
    LONG_TERM,
    acc::LONG_TERM_LEASE_LIABILITIES.code(),
    acc::OTHER_LONG_TERM_LIABILITIES.code(),
    acc::CURRENT_PORTION_OF_LONG_TERM_DEBT.code(),
];

pub struct LiabilitiesReclassification;

/// `closing.current_portion_reclassified` (Т10): the step of a closed quarter reproduces its
/// result. The step belongs to this module, and so does the rule (a rule of another module cannot
/// name the step without knowing its code).
pub const CURRENT_PORTION_RECLASSIFIED: StepRecompute = StepRecompute {
    code: "closing.current_portion_reclassified",
    label: "Поточну частину довгострокових зобов'язань (погашення протягом 12 місяців після дати балансу) закритого кварталу перенесено на 611 / 612: крок перекласифікації відтворюється повторним розрахунком",
    norm: "Інструкція № 291 рах. 61 (поточна заборгованість за довгостроковими зобов'язаннями) (абзац ще звіряємо); НП(С)БО 1 дод. 1, форма № 1, рядок 1610",
    steps: &[LiabilitiesReclassificationStep::CODE],
    meta: |m: RuleMeta| {
        m.norm(Basis::new("Інструкція № 291", "рах. 61, субрах. 611, 612"))
            .also(Basis::verified(
                "НП(С)БО 1",
                "дод. 1, ф. № 1, р. 1610",
                2025,
                12,
                23,
            ))
            .area("closing")
            .level(Level::L3)
            .gate(Gate::Integrity)
            // No accounting scenario and none of the 5 demo templates breaks this rule (checked as
            // Warn: 0 findings).
            .outcome(Outcome::Bug)
            .since("0.8.0")
            .cost(Cost::PerOrgPeriod)
            .legal_paths(&[module_sdk_ledger::closing::MONTH_CLOSING])
            .violation_test(module_sdk_ledger::closing::recompute::VIOLATION_TEST)
    },
};

impl ClosingStep for LiabilitiesReclassification {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        LiabilitiesReclassificationStep::CODE
    }

    fn label(&self) -> &str {
        "Перекласифікація довгострокових зобов'язань у поточні"
    }

    fn order(&self) -> u32 {
        92
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn running_total(&self, _period: Period) -> RunningTotal {
        // The current part on the date less what is on the accounts of class 6.
        RunningTotal::OfBooks
    }

    fn scope(&self) -> StepScope {
        StepScope::QuarterEnd
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if read.account(LONG_TERM)?.is_none() || read.account(CURRENT_PART)?.is_none() {
            return Ok(StepOutcome::skipped());
        }
        let date = period.last_day();
        // НП(С)БО 11 п. 4 абз. 2: «протягом дванадцяти місяців, починаючи з дати балансу». This is
        // the norm of the engine, and the port of the finance module reads the same one.
        let months = keys::CURRENT_LIABILITY_MONTHS.on(&read, date)?;
        let mut review = Review {
            read: &read,
            org,
            date,
            at: end_of(period),
            months,
            names: read.names(),
            portions: match read.port::<dyn DebtSettlement>() {
                Some(service) => service.current_portions(&read, org, date)?,
                None => Vec::new(),
            },
            schedules: Vec::new(),
            moved: Amount::ZERO,
            returned: Amount::ZERO,
        };

        let mut out = StepOutcome::default();
        review.financial_contracts(&mut out)?;
        review.scheduled_contracts(&mut out)?;
        review.totals(&mut out);
        if period.is_year_end() {
            review.without_schedule(period, &mut out)?;
        }

        out.skipped = out.movements.is_empty();
        Ok(out)
    }
}

/// The review of the long-term liabilities on a balance date.
struct Review<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    date: Date,
    /// The end of the balance date.
    at: MomentBound,
    /// The horizon of the current liabilities.
    months: u32,
    names: Names<'a>,
    /// The current parts of the contracts of the finance module.
    portions: Vec<CurrentPortion>,
    /// The schedules of the other contracts.
    schedules: Vec<ScheduleItem>,
    /// The amounts moved to the current part and back.
    moved: Amount,
    returned: Amount,
}

impl Review<'_, '_> {
    /// The entries of the contracts whose current part the finance module knows.
    fn financial_contracts(&mut self, out: &mut StepOutcome) -> Result<()> {
        for p in &self.portions {
            let Some(e) = finance_entry(self.read, self.org, self.date, self.at, p)? else {
                continue;
            };
            if e.dr == p.current_account {
                self.returned += e.amount;
            } else {
                self.moved += e.amount;
            }
            out.movements
                .entry(e.content(self.content(Loan::of_portion(p))));
        }
        Ok(())
    }

    /// The entries of the contracts with a posted schedule that the finance module does not have.
    fn scheduled_contracts(&mut self, out: &mut StepOutcome) -> Result<()> {
        self.schedules = current_schedules(self.read, self.org, self.date)?
            .into_iter()
            .filter(|s| !self.is_financial(s))
            .collect();

        for s in &self.schedules {
            let Some((from, to, amount)) = self.change_by_schedule(s)? else {
                continue;
            };
            if from.code() == CURRENT_PART {
                self.returned += amount;
            } else {
                self.moved += amount;
            }
            let loan = Loan::of_schedule(s);
            let subs = [loan.counterparty.to_string(), loan.contract.to_string()];
            out.movements.entry(
                GlEntry::between(from, to, amount)
                    .dr_subs(subs.clone())
                    .cr_subs(subs)
                    .content(self.content(loan)),
            );
        }
        Ok(())
    }

    fn is_financial(&self, s: &ScheduleItem) -> bool {
        self.portions
            .iter()
            .any(|p| Loan::of_portion(p) == Loan::of_schedule(s))
    }

    /// The debit account, the credit account and the amount that bring 611 to the part of the
    /// schedule due within the horizon. If more is due, Дт 50x Кт 611; if less (a new schedule after
    /// a restructuring), the rest of 611 becomes long-term again, Дт 611 Кт 50x.
    fn change_by_schedule(&self, s: &ScheduleItem) -> Result<Option<(Account, Account, Amount)>> {
        let query = |account: &str| {
            AccountQuery::new(account)
                .sub(0, s.counterparty.id())
                .sub(1, s.contract.id())
        };
        let long = -self
            .read
            .account_net(self.org, &query(s.account.code()), self.at)?;
        let current = -self
            .read
            .account_net(self.org, &query(CURRENT_PART), self.at)?;
        let current = current.max_of(Amount::ZERO);
        let diff = s.due_within(self.date, self.months) - current;

        let current_part = acc::CURRENT_PORTION_OF_LONG_TERM_DEBT_UAH.account();
        let (from, to, amount) = if diff.is_positive() {
            let available = long.max_of(Amount::ZERO);
            (s.account.clone(), current_part, diff.min_of(available))
        } else {
            (current_part, s.account.clone(), (-diff).min_of(current))
        };
        Ok((!amount.is_zero()).then_some((from, to, amount)))
    }

    fn content(&self, loan: Loan) -> String {
        let due_by = self
            .date
            .checked_add_months(chrono::Months::new(self.months))
            // saturate: adding the months of the horizon to a date of the books stays in the calendar
            .unwrap_or(self.date);
        format!(
            "Перекласифікація поточної частини довгострокової заборгованості: {}, {} (погашення до {})",
            self.names.get(&loan.counterparty.to_string()),
            self.names.get(&loan.contract.to_string()),
            module_sdk_ledger::kernel::format_date_ua(due_by)
        )
    }

    fn totals(&self, out: &mut StepOutcome) {
        if !self.returned.is_zero() {
            out.diagnostics.push(Diagnostic::from(Notice::new(ClosingNotice::LiabilitiesReturned,
                format!(
                    "Поточна частина зменшилась за новим графіком: {} знову довгострокова заборгованість — погашення пізніше 12 місяців після {}",
                    money(self.returned),
                    module_sdk_ledger::kernel::format_date_ua(self.date)
                ))));
        }
        if !self.moved.is_zero() {
            out.diagnostics.push(Diagnostic::from(Notice::new(ClosingNotice::LiabilitiesReclassified,
                format!(
                    "До поточної заборгованості за довгостроковими зобов'язаннями (611) перенесено {} — погашення протягом 12 місяців після {}",
                    money(self.moved),
                    module_sdk_ledger::kernel::format_date_ua(self.date)
                ))));
        }
    }

    /// The warnings about the long-term loans that have neither a schedule nor a contract of the
    /// finance module.
    fn without_schedule(&self, period: Period, out: &mut StepOutcome) -> Result<()> {
        let query = AccountQuery::new(LONG_TERM).by_subconto(2);
        for row in self.read.account_balance(self.org, &query, self.at)? {
            if !row.net().is_negative() || self.has_schedule(&row) {
                continue;
            }
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::LoanScheduleMissing,
                    format!(
                        "Довгострокова заборгованість {} на рахунку {} ({}, {}) не має графіка погашення: поточну частину не перекласифіковано",
                        money(-row.net()),
                        row.account,
                        self.names.opt(row.sub[0].as_deref()),
                        self.names.opt(row.sub[1].as_deref())
                    )))
                .cause("У балансі частина довгострокового зобов'язання, що погашається протягом 12 місяців після дати балансу, є поточним зобов'язанням (рядок 1610)")
                .link(super::links::account_card(
                    self.org,
                    period.year_start().first_day(),
                    self.date,
                    &row.account,
                )),
            );
        }
        Ok(())
    }

    fn has_schedule(&self, row: &AccBalanceRow) -> bool {
        let of = |loan: Loan| {
            row.sub[0].as_deref() == Some(loan.counterparty.to_string().as_str())
                && row.sub[1].as_deref() == Some(loan.contract.to_string().as_str())
        };
        self.schedules.iter().any(|s| of(Loan::of_schedule(s)))
            || self.portions.iter().any(|p| of(Loan::of_portion(p)))
    }
}

/// A loan: the contract and the counterparty that gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Loan {
    counterparty: Id,
    contract: Id,
}

impl Loan {
    fn of_portion(p: &CurrentPortion) -> Self {
        Loan {
            counterparty: p.counterparty,
            contract: p.contract,
        }
    }

    fn of_schedule(s: &ScheduleItem) -> Self {
        Loan {
            counterparty: s.counterparty.id(),
            contract: s.contract.id(),
        }
    }
}

/// The credit balance of a liability of a financial contract: hryvnias and the amount in the
/// currency of the contract (the hryvnias again for a contract in hryvnias).
struct Liability {
    uah: Amount,
    cur: CurAmount,
}

/// The entry that brings the current part of a financial contract to its target: Дт long-term Кт
/// 611/612 when more is due within 12 months, and back Дт 611/612 Кт long-term when less is (not
/// more than the balance that it moves from). A currency part moves in the currency at its book
/// value (the whole balance, or a currency amount at the rate of the date after the revaluation of
/// step 10).
fn finance_entry(
    read: &ReadCtx<'_>,
    org: &Id,
    date: Date,
    at: MomentBound,
    p: &CurrentPortion,
) -> Result<Option<GlEntry>> {
    let target = p.target;
    let currency = target.currency();
    let balance = |account: &str, subs: &[String]| -> Result<Liability> {
        // By currency: the liability is in the single currency of its contract, so amounts in
        // different currencies are an error, not a sum.
        let mut q = AccountQuery::new(account).by_currency();
        for (i, s) in subs.iter().enumerate() {
            if !s.is_empty() {
                q = q.sub(i, s);
            }
        }
        let rows = read.account_balance(org, &q, at)?;
        // Credit balances of liabilities as positive amounts.
        let uah: Amount = rows.iter().map(|r| -r.net()).sum();
        let cur = if currency.is_uah() {
            CurAmount::uah(uah)
        } else {
            // saturate: no rows of the liability — a zero balance in its currency
            -AccBalanceRow::cur_total(&rows)?.unwrap_or(CurAmount::zero(currency))
        };
        Ok(Liability { uah, cur })
    };
    let long = balance(&p.long_account, &p.long_subs)?;
    let current = balance(&p.current_account, &p.current_subs)?;
    let zero = CurAmount::zero(currency);
    let diff = target.checked_sub(current.cur.max_of(zero)?)?;
    let (from, to, from_subs, to_subs, bal, take) = if diff.is_positive() {
        (
            &p.long_account,
            &p.current_account,
            &p.long_subs,
            &p.current_subs,
            &long,
            diff.min_of(long.cur.max_of(zero)?)?,
        )
    } else if diff.is_negative() {
        (
            &p.current_account,
            &p.long_account,
            &p.current_subs,
            &p.long_subs,
            &current,
            (-diff).min_of(current.cur.max_of(zero)?)?,
        )
    } else {
        return Ok(None);
    };
    if !take.is_positive() {
        return Ok(None);
    }
    // Hryvnias move as they are; a whole balance in a currency moves at its book value, and a part
    // of it at the rate of the date (after the revaluation of step 10, НП(С)БО 21 п. 7 «а»).
    let uah = match take.as_uah() {
        Some(uah) => uah,
        None if take == bal.cur => bal.uah,
        None => read.rates().to_uah(take, date)?,
    };
    let chart = read.chart()?;
    let mut e = GlEntry::between(
        Account::parse(from, &chart)?,
        Account::parse(to, &chart)?,
        uah,
    )
    .dr_subs(from_subs.clone())
    .cr_subs(to_subs.clone());
    if !currency.is_uah() {
        e = e.dr_cur(take).cr_cur(take);
    }
    Ok(Some(e))
}
