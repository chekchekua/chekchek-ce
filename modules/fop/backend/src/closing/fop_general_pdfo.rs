//! Step 67 `fop.general_pdfo` «ФОП на загальній системі: ПДФО і військовий збір»: Дт 949 Кт 641 /
//! 642, cumulative from 1 January, at the end of a quarter (п. 177.5 ПКУ). As the first step after
//! the accrual of the ESV for himself (66), it reports the findings of the month under the registry
//! rule `fop.esv_minimum`.

use crate::model::taxes::{FopExpense, FopTax};
use module_sdk_ledger::acc;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::core_catalogs::{OrgKind, TaxSettlement};
use module_sdk_ledger::format;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::{Gate, ProfileFlag, RuleScope};

use super::{
    EarlierQuarter, GENERAL_SYSTEM, LEFT_BEHIND, accrual, also, date, earlier_quarter, ids,
    left_behind,
};
use crate::domain::calendar;
use crate::model::status::Timeline;
use crate::queries::general;

pub struct GeneralPdfoStep;

impl ClosingStep for GeneralPdfoStep {
    /// 2: the tax in the last month of the quarter whose status ended before that month.
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        "fop.general_pdfo"
    }
    fn label(&self) -> &str {
        "ФОП на загальній системі: ПДФО і військовий збір"
    }
    /// A ФОП only: a legal entity pays no ЄСВ за себе, files no ПДФО of an entrepreneur and is
    /// never of groups 1–2 (пп. 1–3 п. 291.4 ПКУ).
    fn applies(&self) -> Option<Visibility> {
        Some(crate::model::visibility::for_fop())
    }
    /// A month of the single tax has nothing of the general system to show.
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((Visibility::flag(ProfileFlag::GeneralSystem), GENERAL_SYSTEM))
    }
    fn order(&self) -> u32 {
        67
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }
    fn posts_to(&self) -> &[&str] {
        const { &[acc::OTHER_OPERATING_EXPENSE_ITEMS.code()] }
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        // The ESV for himself accrued by the step 66 is at least the minimum contribution.
        let esv = cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[crate::rules::ESV_MINIMUM_CODE]),
            Gate::Close,
        )?;
        let mut out = self.general(cx, org, period)?;
        if !esv.is_empty() {
            out.skipped = false;
            out.diagnostics.extend(esv);
        }
        Ok(out)
    }
}

impl GeneralPdfoStep {
    /// The PDFO and the military levy of the general system at the end of a quarter.
    fn general(&self, tx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = *tx;
        let t = Timeline::load(&ctx, org)?;
        if !period.is_quarter_end() || crate::model::status::org_kind(&ctx, org)? == OrgKind::Legal
        {
            return Ok(StepOutcome::skipped());
        }
        if !general::taxed_in(&ctx, org, &t, (period.quarter_start(), period))? {
            return self.left(tx, org, &t, period);
        }
        let now = general::general_tax(&ctx, org, period.last_day())?;
        let (pdfo_before, ml_before) = general::given_before(&ctx, org, &t, period)?;
        let (pdfo, ml) = (now.pdfo - pdfo_before, now.military_levy - ml_before);
        let mut out = StepOutcome::default();
        let (pdfo_tax, pdfo_item) = ids(tx, FopTax::PdfoFop, FopExpense::PdfoFop)?;
        // ВЗ загальної системи — окремий податок з кодом 11011000: 11011700 — лише для ФОП на
        // спрощеній системі (Класифікація доходів бюджету, наказ Мінфіну № 11)
        let (ml_tax, ml_item) = ids(
            tx,
            FopTax::MilitaryLevyFopGeneral,
            FopExpense::FopMilitaryLevy,
        )?;
        let label = if period.is_year_end() {
            format!("{} рік", period.year())
        } else {
            format!("{} квартал {}", period.quarter(), period.year())
        };
        accrual(
            &mut out,
            acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
            Some(pdfo_item),
            &pdfo_tax,
            pdfo,
            format!("ПДФО ФОП (загальна система) за {label}"),
        );
        accrual(
            &mut out,
            acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
            Some(ml_item),
            &ml_tax,
            ml,
            format!("Військовий збір ФОП на загальній системі за {label}"),
        );
        let step = self.code();
        let pdfo_earlier = earlier_quarter(&ctx, org, step, period, &pdfo_tax)?;
        let ml_earlier = earlier_quarter(&ctx, org, step, period, &ml_tax)?;
        corrections(
            &mut out,
            (&pdfo_tax, pdfo_item, pdfo_earlier.as_ref()),
            (&ml_tax, ml_item, ml_earlier.as_ref()),
        );
        let due = due(&ctx, org, period)?;
        out.diagnostics.push(Diagnostic::from(Notice::new(
            FopNotice::GeneralDue,
            format!(
                "Чистий оподатковуваний дохід з початку року {} грн: ПДФО {} грн{}, ВЗ {} грн{}; {due} (п. 177.5 ПКУ)",
                format::amount(now.net_income),
                format::amount(pdfo),
                also(pdfo_earlier.as_ref()),
                format::amount(ml),
                also(ml_earlier.as_ref())
            ),
        )));
        Ok(out)
    }

    /// The quarter has no day of the general system, but an earlier one of the year had and stayed
    /// closed by a former calculation: its correction is entered here.
    fn left(
        &self,
        tx: &ReadCtx<'_>,
        org: &Id,
        timeline: &Timeline,
        period: Period,
    ) -> Result<StepOutcome> {
        let (first, last) = (period.year_of().first_period(), period.prev_quarter());
        // Without the taxes there is no need for their cards.
        if first > last || !general::taxed_in(tx, org, timeline, (first, last))? {
            return Ok(StepOutcome::skipped());
        }
        let taxed = |month| general::general_in(timeline, month);
        let (pdfo_tax, pdfo_item) = ids(tx, FopTax::PdfoFop, FopExpense::PdfoFop)?;
        let (ml_tax, ml_item) = ids(
            tx,
            FopTax::MilitaryLevyFopGeneral,
            FopExpense::FopMilitaryLevy,
        )?;
        let left = |tax| left_behind(tx, org, self.code(), period, tax, taxed);
        let (pdfo, levy) = (left(&pdfo_tax)?, left(&ml_tax)?);
        let Some(label) = pdfo.as_ref().or(levy.as_ref()).map(|e| e.label.clone()) else {
            return Ok(StepOutcome::skipped());
        };
        let mut out = StepOutcome::default();
        corrections(
            &mut out,
            (&pdfo_tax, pdfo_item, pdfo.as_ref()),
            (&ml_tax, ml_item, levy.as_ref()),
        );
        // A tax without a correction is named with zero.
        let sum = |e: Option<EarlierQuarter>| {
            format::amount(e.into_iter().map(|e| e.amount).sum::<Amount>())
        };
        out.diagnostics.push(Diagnostic::from(Notice::new(
            FopNotice::GeneralDue,
            format!(
                "ФОП на загальній системі за {label}: ПДФО {} грн, військовий збір {} грн — {LEFT_BEHIND}",
                sum(pdfo),
                sum(levy)
            ),
        )));
        Ok(out)
    }
}

/// A tax with the item of its expense and the correction of the earlier quarters.
type Correction<'a> = (&'a TaxSettlement, Id, Option<&'a EarlierQuarter>);

/// The entries of the corrections of the ПДФО and of the military levy.
fn corrections(out: &mut StepOutcome, pdfo: Correction<'_>, levy: Correction<'_>) {
    for ((tax, item, earlier), name) in [
        (pdfo, "ПДФО ФОП (загальна система)"),
        (levy, "військового збору ФОП на загальній системі"),
    ] {
        if let Some(e) = earlier {
            accrual(
                out,
                acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
                Some(item),
                tax,
                e.amount,
                e.content(name),
            );
        }
    }
}

/// By when the declaration is filed and the tax is paid.
fn due(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<String> {
    Ok(if period.is_year_end() {
        let count = crate::model::policy::payment_count(ctx, org, period.last_day())?;
        let cal = NormCalendar::load(ctx)?;
        let d = calendar::general_annual(&cal, period.year_of(), count)?;
        format!(
            "декларацію про майновий стан і доходи подати до {}, сплатити до {}",
            date(d.submit),
            date(d.pay)
        )
    } else {
        let cal = NormCalendar::load(ctx)?;
        match crate::model::rates::FOP_GENERAL_ADVANCE_DAY.on(ctx, period.next().first_day())? {
            Some(day) => format!(
                "авансовий платіж сплатити до {}",
                date(calendar::general_advance(&cal, day, period)?)
            ),
            // Before Закон № 909-VIII (01.01.2016) the advances were 25 % of the previous
            // year's tax by 15.03, 15.05, 15.08 and 15.11 (пп. 177.5.1 ПКУ as worded before
            // 01.01.2016). That is a different base, so they are not computed.
            None => crate::model::rates::GENERAL_ADVANCE_BEFORE_2016.to_string(),
        }
    })
}
