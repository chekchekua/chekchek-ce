//! A refund to the buyer of an advance received in an earlier tax period reduces the income of the
//! period in which the advance was included in the income, through a clarifying declaration of that
//! period; the income of the period of the refund is not reduced. ДПС says the same (ЗІР 107.01.07
//! № 42109, допоміжне джерело): «уточнити показники усіх попередньо поданих Декларацій, в яких до
//! доходів була включена така сума». The norm (пп. 5 п. 292.11 ПКУ) names no period. The tax period
//! of the 3rd group (and of a legal entity) is a quarter, of the 1st–2nd groups a year (п. 294.1
//! ПКУ), so the rule works for the quarters of a year too (the ЗІР uses the same wording).
//!
//! A correction of the income of a commission agent (`crate::domain::agent_income`) changes the
//! income of the period of the payment too, both ways.
//!
//! The calculator `fop.income` puts the date of the receipt on such a record
//! (`queries::income::income_date`). This module adds what the closing of the month of the record
//! needs: the change of the tax and of the levy already accrued for the earlier periods (the
//! difference of the declaration of that period as the data stood at the end of this month and of
//! the month before), and the declarations the accountant has to clarify.

use chrono::Datelike;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::decl_period::DeclPeriod;
use crate::model::rates::YearRates;
use crate::model::status::{Group, Timeline};
use crate::queries::declaration::declaration_as_of;
use crate::queries::fixed_month::fixed_month_as_of;
use crate::queries::income::{Known, changes_of_prior_periods, record};
use crate::registers::fop_income::IncomeKind;
use crate::rules::notices::FopNotice;

/// A refund of an advance of an earlier period recorded in the month.
#[derive(Debug, Clone, PartialEq)]
pub struct PriorRefund {
    pub refund: Date,
    pub receipt: Date,
    pub amount: Amount,
}

/// A correction of the income of an earlier period recorded in the month.
#[derive(Debug, Clone, PartialEq)]
pub struct PriorCorrection {
    pub recorded: Date,
    pub payment: Date,
    /// The change of the income; a reduction is negative.
    pub amount: Amount,
}

/// The change of the tax already accrued for one earlier period.
#[derive(Debug, Clone, PartialEq)]
pub struct PriorAdjustment {
    /// The change of the single tax (a negative value is a reduction).
    pub single_tax: Amount,
    /// The change of the military levy of the 3rd group.
    pub military_levy: Amount,
    /// The declarations that included the advance in the income and need clarifying (п. 50.1 ПКУ).
    pub declarations: Vec<String>,
    /// In the same year, the declaration of the current period, whose rows 13 / 24 are taken from
    /// the last filed declaration of the previous period.
    pub next: Option<String>,
    pub refunds: Vec<PriorRefund>,
    pub corrections: Vec<PriorCorrection>,
}

/// What is recalculated for a refund: the cumulative declaration of the 3rd group (a legal
/// entity) or the 15 % of a month of the 1st–2nd groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Cumulative(Year, DeclPeriod),
    Fixed(Period),
}

fn money(a: Amount) -> String {
    module_sdk_ledger::kernel::format_amount_ua(a)
}

fn date(d: Date) -> String {
    d.format("%d.%m.%Y").to_string()
}

/// The records of the month that change one earlier period.
#[derive(Debug, Clone)]
struct Changes {
    target: Target,
    /// The earliest receipt.
    first: Date,
    refunds: Vec<PriorRefund>,
    corrections: Vec<PriorCorrection>,
}

/// The adjustments of the earlier periods for the refunds and corrections recorded in `period`.
pub fn prior_adjustments(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Vec<PriorAdjustment>> {
    let mut changes: Vec<Changes> = Vec::new();
    for m in changes_of_prior_periods(ctx, org, period.first_day(), period.last_day())? {
        let r = record(&m)?;
        let Some(receipt) = r.income_date else {
            continue;
        };
        let Some(target) = target_of(timeline, receipt, period) else {
            continue;
        };
        let at = match changes.iter().position(|c| c.target == target) {
            Some(at) => at,
            None => {
                changes.push(Changes {
                    target,
                    first: receipt,
                    refunds: Vec::new(),
                    corrections: Vec::new(),
                });
                changes.len() - 1
            }
        };
        let of_target = &mut changes[at];
        of_target.first = of_target.first.min(receipt);
        if r.kind == IncomeKind::Correction {
            of_target.corrections.push(PriorCorrection {
                recorded: m.moment.date,
                payment: receipt,
                amount: r.amount,
            });
        } else {
            of_target.refunds.push(PriorRefund {
                refund: m.moment.date,
                receipt,
                amount: r.amount,
            });
        }
    }
    changes
        .into_iter()
        .map(|c| adjustment(ctx, org, timeline, period, c))
        .collect()
}

/// What a change of the income of the receipt recalculates; `None`: the payer had no status then,
/// or nothing was accrued before this quarter.
fn target_of(timeline: &Timeline, receipt: Date, period: Period) -> Option<Target> {
    let status = timeline.on(receipt).map(OnDate::into_value)?;
    if status.group.is_some_and(Group::is_fixed) {
        return Some(Target::Fixed(Period::of(receipt)));
    }
    if receipt.year() < period.year() {
        return Some(Target::Cumulative(Year::of(receipt), DeclPeriod::Year));
    }
    // In the same year the tax is accrued up to the previous quarter.
    let last = period.quarter_start().month().checked_sub(1)?;
    DeclPeriod::of_month(last).map(|dp| Target::Cumulative(Year::of(receipt), dp))
}

/// The change of the tax of one earlier period.
fn adjustment(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
    changes: Changes,
) -> Result<PriorAdjustment> {
    let Changes {
        target,
        first,
        refunds,
        corrections,
    } = changes;
    let now = period.last_day();
    let before = dates::prev_day(period.first_day());
    Ok(match target {
        Target::Cumulative(year, dp) => {
            let rates = YearRates::load(ctx, year)?;
            let a = declaration_as_of(ctx, org, year, dp, now)?;
            let b = declaration_as_of(ctx, org, year, dp, before)?;
            // The declarations of the year from the quarter of the earliest receipt to the
            // period recalculated: each of them included the advance in the income.
            let declarations = [
                DeclPeriod::Q1,
                DeclPeriod::H1,
                DeclPeriod::M9,
                DeclPeriod::Year,
            ]
            .into_iter()
            .filter(|p| p.end_month() >= first.month() && p.end_month() <= dp.end_month())
            .map(|p| p.label_of(year))
            .collect();
            let next = (year == period.year_of())
                .then(|| DeclPeriod::of_month(period.quarter_start().month() + 2))
                .flatten()
                .map(|p| p.label_of(year));
            PriorAdjustment {
                single_tax: a.g3_tax(&rates) - b.g3_tax(&rates),
                military_levy: a.levy_accrued() - b.levy_accrued(),
                declarations,
                next,
                refunds,
                corrections,
            }
        }
        Target::Fixed(month) => {
            let tax = |k: Date| -> Result<Amount> {
                Ok(
                    fixed_month_as_of(ctx, org, timeline, month, Known::through(k))?
                        // A month before the start of the books has no excess tax of the books.
                        .or_before_start(|_| None)
                        // saturate: a month without the fixed tax has no excess
                        .map_or(Amount::ZERO, |f| f.excess_tax),
                )
            };
            PriorAdjustment {
                single_tax: tax(now)? - tax(before)?,
                military_levy: Amount::ZERO,
                declarations: vec![DeclPeriod::Year.label_of(month.year_of())],
                next: None,
                refunds,
                corrections,
            }
        }
    })
}

impl PriorAdjustment {
    /// Why the tax changed, for the text of the entry.
    pub fn reason(&self) -> &'static str {
        match (self.refunds.is_empty(), self.corrections.is_empty()) {
            (false, true) => "повернення авансу покупцю (уточнююча декларація)",
            (true, _) => "уточнення доходу за оплатою покупця",
            (false, false) => "повернення авансу й уточнення доходу за оплатою покупця",
        }
    }

    /// The warnings of the closing: the accountant corrects the declarations.
    pub fn notices(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        if !self.refunds.is_empty() {
            out.push(Notice::new(
                FopNotice::RefundPriorPeriod,
                self.refund_text(),
            ));
        }
        if !self.corrections.is_empty() {
            out.push(Notice::new(
                FopNotice::IncomeCorrectedPriorPeriod,
                self.correction_text(),
            ));
        }
        out
    }

    /// The changes of the tax and the levy in words.
    fn effects(&self) -> String {
        let change = |what: &str, v: Amount| {
            if v.is_negative() {
                format!("{what} за той період зменшено на {}", money(-v))
            } else {
                format!("{what} за той період збільшено на {}", money(v))
            }
        };
        let mut effects = Vec::new();
        if !self.single_tax.is_zero() {
            effects.push(change("єдиний податок", self.single_tax));
        }
        if !self.military_levy.is_zero() {
            effects.push(change("військовий збір", self.military_levy));
        }
        if effects.is_empty() {
            "змінюється дохід того періоду (ліміт групи), податок — ні".to_string()
        } else {
            effects.join(", ")
        }
    }

    fn refund_text(&self) -> String {
        let refunds: Vec<String> = self
            .refunds
            .iter()
            .map(|r| {
                format!(
                    "{} від {} (аванс, отриманий {})",
                    money(r.amount),
                    date(r.refund),
                    date(r.receipt)
                )
            })
            .collect();
        let mut text = format!(
            "Повернення покупцю {} зменшує дохід періоду, у якому аванс включено до доходу, а не дохід періоду повернення (пп. 5 п. 292.11 ПКУ; ЗІР 107.01.07 № 42109). Подайте уточнюючу декларацію за {} (п. 50.1 ПКУ): {}",
            refunds.join("; "),
            self.declarations.join(", "),
            self.effects()
        );
        if let Some(next) = &self.next {
            text.push_str(&format!(
                ". Уточнюючу подайте до подання декларації за {next}: її рядки податку попереднього періоду (13 і 24, юридичної особи — 09 і 20) беруться з останньої поданої декларації, інакше повернення зменшить податок і в декларації за {next}, і в уточнюючій"
            ));
        }
        text
    }

    fn correction_text(&self) -> String {
        let corrections: Vec<String> = self
            .corrections
            .iter()
            .map(|c| {
                let change = if c.amount.is_negative() {
                    format!("зменшено на {}", money(-c.amount))
                } else {
                    format!("збільшено на {}", money(c.amount))
                };
                format!(
                    "дохід за оплатою від {} {change} документом від {}",
                    date(c.payment),
                    date(c.recorded)
                )
            })
            .collect();
        format!(
            "Документи показали, за чий товар заплатив покупець: {}. Дохід комісіонера — лише винагорода (п. 292.4 ПКУ), а змінюється дохід періоду надходження (п. 292.6 ПКУ): {}. Якщо декларацію за {} уже подано, виправте її: до граничного строку — «звітною новою», після нього — уточнюючою (п. 50.1 ПКУ)",
            corrections.join("; "),
            self.effects(),
            self.declarations.join(", ")
        )
    }
}
