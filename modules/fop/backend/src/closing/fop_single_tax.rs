//! Step 64 `fop.single_tax` «Нарахування єдиного податку»: Дт 949 Кт 641. The fixed tax and the 15
//! % of groups 1–2 are accrued monthly, the tax of the 3rd group in the last month of the quarter —
//! also when the payer left the 3rd group within the quarter (п. 294.6 ПКУ) —, the difference of the minimum tax liability of agricultural land in December.

use module_sdk_ledger::acc;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::core_catalogs::{OrgKind, TaxSettlement};
use module_sdk_ledger::format;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::status_doc;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::kernel::OnDate;

use super::{
    LEFT_BEHIND, SINGLE_TAX, accrual, also, date, earlier_quarter, group_3_in, ids, left_behind,
    single_in, taxed_before,
};
use crate::domain::calendar;
use crate::domain::decl_period::DeclPeriod;
use crate::model::policy::FopPolicy;
use crate::model::rates::YearRates;
use crate::model::status::{Group, ThirdGroupRate, Timeline, org_kind};
use crate::model::taxes::{FopExpense, FopTax};
use crate::model::visibility::for_single_tax;
use crate::queries::council_rate::EarlierRate;
use crate::queries::income::Known;
use crate::queries::{declaration, fixed_month, minimum_tax, prior_refunds};

/// Code of the step.
const SINGLE_TAX_STEP: &str = "fop.single_tax";

pub struct SingleTaxStep;

impl ClosingStep for SingleTaxStep {
    /// 2: the tax of group 3 in the last month of the quarter whose status ended before that month.
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        SINGLE_TAX_STEP
    }
    fn label(&self) -> &str {
        "Нарахування єдиного податку"
    }
    /// A month of the general system has nothing of the single tax to show.
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((for_single_tax(), SINGLE_TAX))
    }
    fn order(&self) -> u32 {
        64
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
        let timeline = Timeline::load(&cx.read(), org)?;
        // A refund of an advance of an earlier tax period changes the tax of that period, whatever
        // the status of this month.
        let prior = prior_refunds::prior_adjustments(&cx.read(), org, &timeline, period)?;

        let mut tax = SingleTax {
            org,
            period,
            timeline: &timeline,
            legal: org_kind(&cx.read(), org)? == OrgKind::Legal,
            out: StepOutcome::default(),
        };
        if !prior.is_empty() {
            tax.prior_periods(cx, &prior)?;
        }
        if single_in(&timeline, period) {
            tax.overdue_rate_3(cx)?;
            tax.fixed_month(cx)?;
            tax.martial_month(cx)?;
        }
        // The status of the 3rd group may have ended in an earlier month of the quarter.
        tax.group_3_quarter(cx)?;
        if single_in(&timeline, period) {
            tax.minimum_tax(cx)?;
        }

        if tax.out.movements.is_empty() && tax.out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        Ok(tax.out)
    }
}

/// The single tax of a month while the step accrues it.
struct SingleTax<'a> {
    org: &'a Id,
    period: Period,
    timeline: &'a Timeline,
    /// A legal entity on the single tax.
    legal: bool,
    out: StepOutcome,
}

impl SingleTax<'_> {
    /// Accrues the tax: a legal entity by the expense account of its policy (92 of НП(С)БО 16
    /// п. 18, or 949), a ФОП, which keeps no accounting policy, on 949.
    fn accrue(&mut self, cx: &StepCtx<'_, '_>, amount: Amount, comment: String) -> Result<()> {
        let (tax, item) = self.settlement(cx)?;
        let account = self.expense_account(cx)?;

        accrual(&mut self.out, account, Some(item), &tax, amount, comment);
        Ok(())
    }

    /// The settlement of the tax and its expense item.
    fn settlement(&self, cx: &StepCtx<'_, '_>) -> Result<(TaxSettlement, Id)> {
        let tax = if self.legal {
            FopTax::SingleTaxLegal
        } else {
            FopTax::SingleTaxFop
        };
        ids(cx, tax, FopExpense::SingleTax)
    }

    /// The account the tax is accrued on.
    fn expense_account(&self, cx: &StepCtx<'_, '_>) -> Result<&'static str> {
        if !self.legal {
            return Ok(acc::OTHER_OPERATING_EXPENSE_ITEMS.code());
        }
        let policy = FopPolicy::of(&cx.read(), self.org, self.period.last_day())?;
        Ok(policy.single_tax_expense_account.account())
    }

    fn notice(&mut self, code: FopNotice, message: String) {
        self.out.diagnostics.push(Notice::new(code, message).into());
    }

    /// The tax of earlier periods that a refund of an advance or a correction of the income changes.
    fn prior_periods(
        &mut self,
        cx: &StepCtx<'_, '_>,
        prior: &[prior_refunds::PriorAdjustment],
    ) -> Result<()> {
        for a in prior {
            self.out
                .diagnostics
                .extend(a.notices().into_iter().map(Into::into));
            if !a.single_tax.is_zero() {
                self.accrue(
                    cx,
                    a.single_tax,
                    format!(
                        "Зміна єдиного податку за {} — {}",
                        a.declarations.join(", "),
                        a.reason()
                    ),
                )?;
            }
        }
        Ok(())
    }

    /// 3 % without VAT is in force beyond the window of its cancellation: the payer had to move to
    /// 5 % or to the general system (пп. 5 п. 293.8 ПКУ).
    fn overdue_rate_3(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        let ctx = cx.read();
        let overdue = status_doc::overdue_rate3(
            &ctx,
            self.org,
            self.period.first_day(),
            self.period.last_day(),
        )?;
        if let Some(overdue) = overdue {
            self.out.diagnostics.push(overdue.notice(&ctx)?.into());
        }
        Ok(())
    }

    /// The fixed tax and the 15 % of groups 1–2 for the month.
    fn fixed_month(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        if self.legal {
            return Ok(());
        }
        // A month the closing closes is kept by the books: never before their start.
        let month = fixed_month::fixed_month_as_of(
            &cx.read(),
            self.org,
            self.timeline,
            self.period,
            Known::through(self.known()),
        )?
        .or_before_start(|_| None);
        let Some(month) = month else {
            return Ok(());
        };

        let label = self.period.label_ua();
        if let Some(holiday) = &month.holiday {
            let why = if holiday == "ILLNESS" {
                "звільнення за хворобою"
            } else {
                "звільнення на час відпустки"
            };
            self.notice(
                FopNotice::TaxHolidayMonth,
                format!("{label} — {why} (п. 295.5 ПКУ): єдиний податок не нараховано"),
            );
        }
        if let Some(exempt) = &month.tax_exempt {
            let why = exemption(exempt);
            self.notice(
                FopNotice::SingleTaxExempt,
                format!("{label} — {why}: єдиний податок не нараховано"),
            );
        }
        if month.single_tax.is_positive()
            && let Some(rate) =
                EarlierRate::of_month(&cx.read(), self.org, self.timeline, self.period)?
        {
            self.out.diagnostics.push(rate.notice().into());
        }
        self.accrue(
            cx,
            month.single_tax,
            format!("Єдиний податок групи {} за {label}", month.group),
        )?;
        self.accrue(
            cx,
            month.excess_tax,
            format!("Єдиний податок 15 % з доходу понад ліміт за {label}"),
        )
    }

    /// п. 9 підрозд. 8 розд. XX ПКУ: a month of the 2 % regime is a separate tax period (пп. 9.6),
    /// so the tax is for the month, not for the quarter.
    fn martial_month(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        let martial_now = self
            .timeline
            .single_on(self.period.last_day())
            .map(OnDate::into_value)
            .is_some_and(|s| s.rate == Some(ThirdGroupRate::Two));
        if !martial_now {
            return Ok(());
        }
        let month = declaration::martial_month(&cx.read(), self.org, self.timeline, self.period)?;
        let Some((income, rate, tax)) = month else {
            return Ok(());
        };
        self.accrue(
            cx,
            tax,
            format!(
                "Єдиний податок третьої групи за ставкою {} (п. 9 підрозд. 8 розд. XX ПКУ) за {}: дохід {} грн",
                rate.format_ua(),
                self.period.label_ua(),
                format::amount(income)
            ),
        )
    }

    /// The tax of the 3rd group for the quarter that ends with the month: without the 15 % of
    /// groups 1–2, which are accrued monthly.
    fn group_3_quarter(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        let (org, period) = (self.org, self.period);
        let Some(dp) = DeclPeriod::of_month(period.month()) else {
            return Ok(());
        };
        let quarter = self
            .timeline
            .periods(period.quarter_start().first_day(), period.last_day());
        // A quarter wholly under the 2 % regime has no quarterly declaration.
        let all_martial = quarter
            .iter()
            .all(|(_, _, s)| s.rate == Some(ThirdGroupRate::Two));
        if all_martial || !quarter.iter().any(|(_, _, s)| s.group == Some(Group::G3)) {
            return self.left_group_3(cx);
        }

        let ctx = cx.read();
        let year = period.year_of();
        let rates = YearRates::load(&ctx, year)?;
        let declared = |dp: DeclPeriod| -> Result<Amount> {
            let d = declaration::declaration_as_of(&ctx, org, year, dp, self.known())?;
            Ok(d.g3_tax(&rates))
        };
        let now = declared(dp)?;
        let prev = match dp.prev() {
            Some(prev) => declared(prev)?,
            None => Amount::ZERO,
        };
        // The tax that the previous program accrued for the months of the starting quarter before
        // the start (the opening balance of 641) is not accrued again.
        let before = crate::queries::opening::of_year(&ctx, org, year)?
            // saturate: no opening data — nothing accrued before the start
            .map_or(Amount::ZERO, |o| o.accrued_before_start(period).0);
        let amount = now - prev - before;
        let count = crate::model::policy::payment_count(&ctx, org, period.last_day())?;
        let cal = NormCalendar::load(&ctx)?;
        let deadline = calendar::quarterly(&cal, period.last_day(), count)?;

        let quarter = dp.quarter_label(year);
        self.accrue(cx, amount, format!("Єдиний податок групи 3 за {quarter}"))?;
        let (tax, _) = self.settlement(cx)?;
        let earlier = earlier_quarter(&ctx, org, SINGLE_TAX_STEP, period, &tax)?;
        if let Some(e) = &earlier {
            self.accrue(cx, e.amount, e.content("єдиного податку групи 3"))?;
        }
        // The sum to pay is that of the declaration, with the part the previous program accrued.
        let due = now - prev;
        let parts = if before.is_zero() {
            String::new()
        } else {
            format!(
                " (з них нараховано до початку обліку {} грн, у цьому закритті {} грн)",
                format::amount(before),
                format::amount(amount)
            )
        };
        self.notice(
            FopNotice::SingleTaxDue,
            format!(
                "Єдиний податок до сплати за {quarter}: {} грн{parts}{}. Декларацію подати до {}, податок сплатити до {}",
                format::amount(due),
                also(earlier.as_ref()),
                date(deadline.submit),
                date(deadline.pay)
            ),
        );
        Ok(())
    }

    /// The quarter has no tax of the 3rd group, but an earlier one of the year had and stayed closed by
    /// a former calculation: its correction is entered here.
    fn left_group_3(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        // Without the tax there is no need for its card.
        if !taxed_before(self.period, |month| group_3_in(self.timeline, month)) {
            return Ok(());
        }
        let (tax, _) = self.settlement(cx)?;
        let earlier = left_behind(
            &cx.read(),
            self.org,
            SINGLE_TAX_STEP,
            self.period,
            &tax,
            |month| group_3_in(self.timeline, month),
        )?;
        let Some(earlier) = earlier else {
            return Ok(());
        };
        self.accrue(
            cx,
            earlier.amount,
            earlier.content("єдиного податку групи 3"),
        )?;
        self.notice(
            FopNotice::SingleTaxDue,
            format!(
                "Єдиний податок групи 3 за {}: {} грн — {LEFT_BEHIND}",
                earlier.label,
                format::amount(earlier.amount),
            ),
        );
        Ok(())
    }

    /// In December, the positive difference of the minimum tax liability of agricultural land: it is a
    /// part of the single tax of the year (п. 297-1.7, 297-1.8 ПКУ), so it is accrued as the tax.
    fn minimum_tax(&mut self, cx: &StepCtx<'_, '_>) -> Result<()> {
        if self.period.month() != 12 {
            return Ok(());
        }
        let ctx = cx.read();
        let year = self.period.year_of();
        let Some(liability) = minimum_tax::of_year(&ctx, self.org, self.timeline, year)? else {
            return Ok(());
        };
        // Without a posted calculation there is no difference to accrue; the notices say so.
        let increase = liability.increase().filter(|sum| !sum.is_zero());
        for notice in liability.notices {
            self.out.diagnostics.push(notice.into());
        }
        let Some(increase) = increase else {
            return Ok(());
        };
        self.accrue(
            cx,
            increase,
            format!("Збільшення єдиного податку на різницю мінімального податкового зобов'язання за {year} рік"),
        )?;
        let deadline = minimum_tax::deadlines(&ctx, self.org, self.timeline, year)?;
        self.notice(
            FopNotice::SingleTaxDue,
            format!(
                "Єдиний податок за {year} рік збільшено на різницю мінімального податкового зобов'язання: {} грн (п. 297-1.7 ПКУ). Декларацію подати до {}, податок сплатити до {}",
                format::amount(increase),
                date(deadline.submit),
                date(deadline.pay)
            ),
        );
        Ok(())
    }

    /// A repeated run of the closing of this month sees the data of the month: refunds recorded
    /// later go to their own months.
    fn known(&self) -> Date {
        self.period.last_day()
    }
}

/// Why the single tax of the month is not accrued.
fn exemption(exempt: &fixed_month::TaxExempt) -> &'static str {
    match exempt {
        fixed_month::TaxExempt::Mobilized => {
            "військова служба під час мобілізації (п. 25 підрозд. 10 розд. XX ПКУ)"
        }
        fixed_month::TaxExempt::CombatTerritory => {
            "територія бойових дій або тимчасової окупації (п. 11 підрозд. 8 розд. XX ПКУ)"
        }
        fixed_month::TaxExempt::FirstPeriod => {
            "місяць державної реєстрації, перший податковий період — з наступного місяця (п. 294.4 ПКУ)"
        }
    }
}
