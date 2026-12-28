//! The lines of an employee within the limits of a payment of wages ([`Payment::limit`]) and the
//! trace of the amount withheld of each ([`Limited::withheld_trace`]).

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Share;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Val};
use module_sdk_ledger::norms::Norm;
use module_sdk_ledger::prelude::*;

use super::DeductionOrder;
use super::base::Base;
use super::due::{LineDue, claim_t, less_interim_t};
use super::from_date::percent_due_t;
use super::traces::debt_due_trace;
use crate::payroll::calc::T_DEDUCTIONS;
use crate::payroll::domain::rules::deductions::deduction_reasons as r;
use crate::payroll::domain::rules::deductions::{DeductionResult, Shared};
use crate::payroll::domain::rules::{self, DeductionClaim, DeductionGroup, DeductionLimits};
use crate::payroll::explain::deductions as rule;
use crate::payroll::model::norms;

/// The parameters of the deduction limits.
pub const GENERAL_LIMIT: &str = norms::DEDUCTION_LIMIT_GENERAL.code();
pub const WRITS_LIMIT: &str = norms::DEDUCTION_LIMIT_WRITS_TOTAL.code();
pub const ALIMONY_LIMIT: &str = norms::DEDUCTION_LIMIT_ALIMONY.code();
/// The limit of each writ on the compensation of a damage to health (абз. 2 ч. 2 ст. 70
/// Закону № 1404-VIII), a dated norm of the module
/// ([`crate::payroll::model::rates::deduction_limits`]).
pub const DAMAGE_LIMIT: &str = norms::DEDUCTION_LIMIT_DAMAGE.code();

/// A payment of wages to an employee, whose limits the deductions fit in.
pub(super) struct Payment<'a> {
    pub ctx: &'a dyn module_sdk_ledger::BoundedReads,
    pub emp: Id,
    pub limits: &'a DeductionLimits,
    /// The day the limits are in force on.
    pub limits_on: NaiveDate,
    /// The net after the taxes (the month's for the payroll).
    pub net: Base,
    /// [`Self::net`] without the income no deduction is taken from
    /// ([`super::base::Earnings::levied`]).
    pub levied: Base,
    /// [`Self::net`] without the income the arrears of alimony are not taken from
    /// ([`super::protected::Protected::spared_by`]).
    pub levied_arrears: Base,
    /// The base of the limits.
    pub limit_base: Base,
    /// The base of the limits of the writs and of the orders, when [`Self::limit_base`] has an
    /// income only the alimony is taken from ([`super::protected::Protected::of_ceiling`]).
    pub levied_limit_base: Option<Base>,
    /// Whether the claims within the limits are the rest of the month after its separate payments
    /// ([`rules::PAYROLL_LIMIT_BASE`]).
    pub rest_of_month: bool,
}

/// The lines of an employee with the amounts the limits let each take.
pub(super) struct Limited<'a, 'o> {
    payment: &'a Payment<'a>,
    pub lines: Vec<LineDue<'o>>,
    /// The claims within the limits, in the order of the lines.
    pub claims: Vec<DeductionClaim>,
    pub result: DeductionResult,
    alimony: bool,
}

impl<'a> Payment<'a> {
    /// The net the amount due of an order in percent is taken from.
    pub fn net_of(&self, o: &DeductionOrder) -> &Base {
        match o.kind.group() {
            DeductionGroup::Damage | DeductionGroup::Writ | DeductionGroup::Article127 => {
                &self.levied
            }
            DeductionGroup::AlimonyDebt => &self.levied_arrears,
            DeductionGroup::Alimony | DeductionGroup::Voluntary => &self.net,
        }
    }

    pub fn limit<'o>(&'a self, lines: Vec<LineDue<'o>>) -> Limited<'a, 'o> {
        let claims: Vec<DeductionClaim> = lines
            .iter()
            .map(|line| DeductionClaim {
                group: line.order.kind.group(),
                due: if self.rest_of_month {
                    line.rest_of_month()
                } else {
                    line.claim
                },
            })
            .collect();
        Limited {
            result: match &self.levied_limit_base {
                Some(levied) => rules::limit_deductions_levied(
                    self.limit_base.amount,
                    levied.amount,
                    &claims,
                    self.limits,
                ),
                None => rules::limit_deductions(self.limit_base.amount, &claims, self.limits),
            },
            alimony: rules::has_alimony(&claims),
            payment: self,
            lines,
            claims,
        }
    }
}

impl Limited<'_, '_> {
    /// The net the amount due of line `i` in percent is taken from.
    pub fn net_of(&self, i: usize) -> &Base {
        self.payment.net_of(self.lines[i].order)
    }

    /// The amount of the base of the limits.
    pub fn limit_base(&self) -> Amount {
        self.payment.limit_base.amount
    }

    pub fn rest_of_month(&self) -> bool {
        self.payment.rest_of_month
    }

    /// The traces of the base and of the amount due of line `i`.
    pub fn due_traces(&self, i: usize) -> Vec<(&'static str, Trace)> {
        let line = &self.lines[i];
        let base = line.base.trace.clone().map(|t| ("base", t));
        let due = line.due_trace.clone().map(|t| ("due", t));
        let ex = self.payment.ctx.explain();
        let debt_due = debt_due_trace(ex, line, self.net_of(i)).map(|t| ("due", t));
        let percent_due = line
            .due_percent
            .filter(|_| !line.is_debt())
            .and_then(|pct| percent_due_t(ex, line.order, pct, self.net_of(i)).1)
            .map(|t| ("due", t));
        [base, due, debt_due, percent_due]
            .into_iter()
            .flatten()
            .collect()
    }

    /// The trace of the amount withheld of line `i` (`payroll.deduction_limits`): the claim of the
    /// month (the amount due plus the shortfall carried from earlier months, or the monthly part of
    /// a debt not more than what is left of it), limited by [`rules::withheld_t`] with the base of
    /// the limits as the nested trace `net`. `withheld` is the amount of the line, checked against
    /// the trace.
    pub fn withheld_trace(&self, i: usize, withheld: Amount) -> Option<(&'static str, Trace)> {
        let Payment {
            ctx,
            emp,
            limits,
            limits_on,
            limit_base,
            levied_limit_base,
            rest_of_month,
            ..
        } = self.payment;
        let line = &self.lines[i];
        let group = line.order.kind.group();
        let mut c = Calc::on();

        let claim = claim_t(&mut c, line, self.net_of(i));
        debug_assert_eq!(claim.amount(), line.claim, "the claim of the trace");
        let claim = if *rest_of_month && !line.interim_withheld.is_zero() {
            less_interim_t(&mut c, line, &claim)
        } else {
            claim
        };

        let base = limit_base.child(&mut c, "net");
        let mut limits = limit_vals(&mut c, *ctx, limits, *limits_on, self.alimony);
        limits.levied = levied_limit_base
            .as_ref()
            .filter(|_| group.spares_protected_income())
            .map(|b| b.child(&mut c, "levied"));
        let used = self.result.used[i];
        let mut rows = |code: &'static str, amount: Amount| {
            c.amount(code, amount, || {
                Source::rows(T_DEDUCTIONS, self.lines.len()).filter("employee", *emp)
            })
        };
        let used = rules::UsedVals {
            all: rows("usedBefore", used.all),
            writs: rows("usedByWrits", used.writs),
        };
        let queue = self.result.shared[i]
            .as_ref()
            .map(|shared| self.queue_t(&mut c, i, shared, &claim));
        let group_claims = queue.as_ref().map(|(claims, index)| rules::GroupClaims {
            claims,
            index: *index,
            variant: rules::WRITS_LIMIT,
        });
        let took = rules::withheld_t(
            &mut c,
            &base,
            &claim,
            group,
            &limits,
            &used,
            group_claims.as_ref(),
        );

        let left = claim.amount() - took.amount();
        if left.is_positive() && group != DeductionGroup::Voluntary {
            c.note(|| {
                Reason::new(r::DEDUCTION_CARRIED)
                    .param("claim", claim.amount())
                    .param("carried", left)
            });
        }
        // (б): the month's amount within the limits less what the separate payments withheld
        let v = if *rest_of_month || line.interim_withheld.is_zero() {
            took
        } else {
            less_interim_t(&mut c, line, &took)
        };
        let trace = c.finish(rule::DEDUCTION_LIMITS, &v)?;
        debug_assert_eq!(v.amount(), withheld, "the withheld amount of the trace");
        Some(("withheld", trace))
    }

    /// The claims of the writs that share a limit with line `i` ([`rules::WRITS_LIMIT`]), and the
    /// place of the line among them.
    fn queue_t(&self, c: &mut Calc, i: usize, shared: &Shared, claim: &Val) -> (Vec<Val>, usize) {
        let place = shared.members.iter().take_while(|j| **j != i).count();
        let claims = shared
            .members
            .iter()
            .map(|j| {
                if *j == i {
                    return claim.clone();
                }
                let order = self.lines[*j].order.id;
                c.amount("otherClaim", self.claims[*j].due, || {
                    Source::rows(T_DEDUCTIONS, 1)
                        .filter("employee", self.payment.emp)
                        .filter("order", order)
                })
            })
            .collect();
        (claims, place)
    }
}

/// The limits in force as values with their sources (the parameters `deduction_limit_*`).
fn limit_vals(
    c: &mut Calc,
    ctx: &dyn module_sdk_ledger::BoundedReads,
    limits: &DeductionLimits,
    date: NaiveDate,
    alimony: bool,
) -> rules::LimitVals {
    let mut rate = |code: &'static str, param: Norm<Share>, v: Share| {
        c.rate(code, v.value(), || norms::source(ctx, param, date))
    };
    rules::LimitVals {
        general: rate(
            "generalLimit",
            norms::DEDUCTION_LIMIT_GENERAL,
            limits.general,
        ),
        writs_total: rate(
            "writsLimit",
            norms::DEDUCTION_LIMIT_WRITS_TOTAL,
            limits.writs_total,
        ),
        damage: rate("damageLimit", norms::DEDUCTION_LIMIT_DAMAGE, limits.damage),
        ceiling: if alimony {
            rate(
                "alimonyLimit",
                norms::DEDUCTION_LIMIT_ALIMONY,
                limits.alimony,
            )
        } else {
            rate(
                "writsLimit",
                norms::DEDUCTION_LIMIT_WRITS_TOTAL,
                limits.writs_total,
            )
        },
        alimony,
        levied: None,
    }
}
