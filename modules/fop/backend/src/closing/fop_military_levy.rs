//! Step 65 `fop.military_levy` «Нарахування військового збору (ЄП)»: Дт 949 Кт 642. The ВЗ of
//! groups 1–2 is accrued monthly; the 1 % of the 3rd group's income (a FOP and a legal entity) is
//! accrued in the last month of the quarter (п. 16¹ підрозд. 10 розд. XX ПКУ).

use crate::model::taxes::{FopExpense, FopTax};
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{OrgKind, TaxSettlement};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;

use super::{
    EarlierQuarter, SINGLE_TAX, accrual, earlier_quarter, group_3_in, ids, left_behind, single_in,
};
use crate::domain::decl_period::DeclPeriod;
use crate::model::policy::FopPolicy;
use crate::model::status::{Group, Timeline, org_kind};
use crate::model::visibility::for_single_tax;
use crate::queries::fixed_month::LevyExempt;
use crate::queries::{declaration, fixed_month, prior_refunds};
use crate::registers::fop_holiday::HolidayKind;

/// Code of the step.
const MILITARY_LEVY_STEP: &str = "fop.military_levy";

pub struct MilitaryLevyStep;

impl ClosingStep for MilitaryLevyStep {
    /// 2: the levy of group 3 in the last month of the quarter whose status ended before that month.
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        MILITARY_LEVY_STEP
    }
    fn label(&self) -> &str {
        "Нарахування військового збору (ЄП)"
    }
    /// A month of the general system has nothing of the single tax to show.
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((for_single_tax(), SINGLE_TAX))
    }
    fn order(&self) -> u32 {
        65
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }
    fn posts_to(&self) -> &[&str] {
        const {
            &[
                acc::ADMINISTRATIVE_EXPENSES.code(),
                acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
            ]
        }
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = cx.read();
        let t = Timeline::load(&ctx, org)?;
        // A refund of an advance of an earlier tax period changes the 3rd group's levy of that
        // period (the message is in the single tax step).
        let prior = prior_refunds::prior_adjustments(&ctx, org, &t, period)?;

        // юрособа 3 групи — платник ВЗ з 01.01.2025 (пп. 3 пп. 1.1 п. 16¹ підрозд. 10 розд. XX
        // ПКУ); 1–2 груп і фіксованого ВЗ у неї немає
        let legal = org_kind(&ctx, org)? == OrgKind::Legal;
        let (tax, item) = if legal {
            ids(cx, FopTax::MilitaryLevyLegal, FopExpense::LegalMilitaryLevy)?
        } else {
            ids(cx, FopTax::MilitaryLevyFop, FopExpense::FopMilitaryLevy)?
        };
        // The levy goes where the single tax goes (НП(С)БО 16 п. 18 names both).
        let account = if legal {
            FopPolicy::of(&ctx, org, period.last_day())?
                .single_tax_expense_account
                .account()
        } else {
            acc::OTHER_OPERATING_EXPENSE_ITEMS.code()
        };
        let mut levy = Levy {
            account,
            tax,
            item,
            out: StepOutcome::default(),
        };
        for a in prior.iter().filter(|a| !a.military_levy.is_zero()) {
            levy.accrue(
                a.military_levy,
                format!(
                    "Зміна військового збору за {} — {}",
                    a.declarations.join(", "),
                    a.reason()
                ),
            );
        }
        if single_in(&t, period) && !legal {
            levy.fixed_month(&ctx, org, &t, period)?;
        }
        // The status of the 3rd group may have ended in an earlier month of the quarter.
        levy.group_3_quarter(&ctx, org, &t, period, legal)?;

        if levy.out.movements.is_empty() && levy.out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        Ok(levy.out)
    }
}

/// The military levy of a month while the step accrues it.
struct Levy {
    /// The account of the expense.
    account: &'static str,
    tax: TaxSettlement,
    item: Id,
    out: StepOutcome,
}

impl Levy {
    fn accrue(&mut self, amount: Amount, comment: String) {
        accrual(
            &mut self.out,
            self.account,
            Some(self.item),
            &self.tax,
            amount,
            comment,
        );
    }

    /// The fixed levy of groups 1–2 for the month.
    fn fixed_month(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        t: &Timeline,
        period: Period,
    ) -> Result<()> {
        // A month the closing closes is kept by the books: never before their start.
        let month = fixed_month::fixed_month(ctx, org, t, period)?.or_before_start(|_| None);
        let Some(month) = month else {
            return Ok(());
        };
        if let Some(why) = month.levy_exempt {
            let why = match why {
                LevyExempt::Mobilized => "військова служба",
                LevyExempt::CombatTerritory => "територія бойових дій або тимчасової окупації",
                LevyExempt::Holiday(HolidayKind::Illness) => "звільнення за хворобою",
                LevyExempt::Holiday(HolidayKind::Vacation) => "звільнення на час відпустки",
            };
            let notice = Notice::new(
                FopNotice::MilitaryLevyExempt,
                format!(
                    "{} — {why}: військовий збір не нараховано (п. 16¹ підрозд. 10 розд. XX ПКУ)",
                    period.label_ua()
                ),
            );
            self.out.diagnostics.push(notice.into());
        }
        self.accrue(
            month.military_levy,
            format!(
                "Військовий збір ФОП групи {} за {}",
                month.group,
                period.label_ua()
            ),
        );
        Ok(())
    }

    /// The levy of the 3rd group for the quarter that ends with the month.
    fn group_3_quarter(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        t: &Timeline,
        period: Period,
        legal: bool,
    ) -> Result<()> {
        let Some(dp) = DeclPeriod::of_month(period.month()) else {
            return Ok(());
        };
        let in_group_3 = t
            .periods(period.quarter_start().first_day(), period.last_day())
            .iter()
            .any(|(_, _, s)| s.group == Some(Group::G3));
        let payer = if legal {
            "юридичної особи"
        } else {
            "ФОП"
        };
        if !in_group_3 {
            // An earlier quarter may have stayed closed by a former calculation.
            let left = left_behind(ctx, org, MILITARY_LEVY_STEP, period, &self.tax, |month| {
                group_3_in(t, month)
            })?;
            self.earlier(left, payer);
            return Ok(());
        }

        // Reads the data as of the month: refunds recorded later go to their own months.
        let year = period.year_of();
        let declared = |dp: DeclPeriod| -> Result<Amount> {
            let d = declaration::declaration_as_of(ctx, org, year, dp, period.last_day())?;
            Ok(d.levy_accrued())
        };
        let now = declared(dp)?;
        let prev = match dp.prev() {
            Some(prev) => declared(prev)?,
            None => Amount::ZERO,
        };
        // The levy for the months of the starting quarter before the start is already in the
        // opening balance of 642, so it is not accrued again.
        let before = crate::queries::opening::of_year(ctx, org, year)?
            // saturate: no opening data — nothing accrued before the start
            .map_or(Amount::ZERO, |o| o.accrued_before_start(period).1);
        self.accrue(
            now - prev - before,
            format!(
                "Військовий збір 1 % {payer} групи 3 за {}",
                dp.quarter_label(year)
            ),
        );
        let earlier = earlier_quarter(ctx, org, MILITARY_LEVY_STEP, period, &self.tax)?;
        self.earlier(earlier, payer);
        Ok(())
    }

    /// The correction of the quarter before, which stayed closed by a former calculation.
    fn earlier(&mut self, earlier: Option<EarlierQuarter>, payer: &str) {
        if let Some(e) = earlier {
            self.accrue(
                e.amount,
                e.content(&format!("військового збору {payer} групи 3")),
            );
        }
    }
}
