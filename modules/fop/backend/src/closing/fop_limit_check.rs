//! Step 16 `fop.limit_check` «Єдиний податок: ліміт доходу»: the use of the
//! income limit (п. 291.4, 293.4, 293.5, пп. 298.2.3 ПКУ); warnings, the closing is not blocked.

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{Gate, RuleScope};

use super::{SINGLE_TAX, single_in};
use crate::model::changed_rules::OPENING_INCOME;
use crate::model::status::{Timeline, org_kind};
use crate::model::taxes::FopTax;
use crate::model::visibility::for_single_tax;
use crate::queries::limit::{platform_income_notice, untaxed_excess};
use crate::registers::fop_income::INCOME_LIMIT;
use crate::rules::notices::FopNotice;

/// «Ручна операція» of the ledger.
const MANUAL_OPERATION: &str = "manual_operation";

pub struct LimitCheck;

impl ClosingStep for LimitCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        "fop.limit_check"
    }
    fn label(&self) -> &str {
        "Єдиний податок: ліміт доходу"
    }
    /// A month of the general system has nothing of the single tax to show.
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((for_single_tax(), SINGLE_TAX))
    }
    fn order(&self) -> u32 {
        16
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let t = Timeline::load(&cx.read(), org)?;
        // The payer may have left the single tax after the excess, as the law tells.
        let before_update = excess_of_closed_months(&cx.read(), org, &t, period)?;
        if !single_in(&t, period) {
            return Ok(match before_update {
                Some(notice) => StepOutcome {
                    diagnostics: vec![Diagnostic::from(notice)],
                    ..Default::default()
                },
                None => StepOutcome::skipped(),
            });
        }
        // п. 291.4, 293.4 (ФОП), 293.5 (юрособа), пп. 298.2.3 ПКУ; не блокує закриття:
        // the rule of the registry `fop.income_limit` (one check)
        let mut diagnostics =
            cx.check_rules(org, period, &RuleScope::rules(&[INCOME_LIMIT]), Gate::Close)?;
        // The reminder of the income outside the business from 01.01.2027 (п. 292.17 ПКУ).
        diagnostics.extend(
            platform_income_notice(&cx.read(), org, period.last_day())?.map(Diagnostic::from),
        );
        diagnostics.extend(before_update.map(Diagnostic::from));
        Ok(StepOutcome {
            diagnostics,
            ..Default::default()
        })
    }
}

/// The warning of the first open month after an update: the income over the limit in the months
/// closed by then that a release before this one taxed at the rate of the group, for it did not count
/// the income before the start of accounting. The program does not change a closed month. Nothing
/// about a quarter whose tax the accountant has added by hand.
fn excess_of_closed_months(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Option<Notice>> {
    let Some(last) = module_sdk_ledger::rule_start::fixed_through(ctx, org, &OPENING_INCOME)?
    else {
        return Ok(None);
    };
    if Period::of(dates::next_day(last)) != period {
        return Ok(None);
    }
    // The income before the start is of the year the books start in, which may be closed.
    let Some(start) = module_sdk_ledger::closing::accounting_start(ctx, org)? else {
        return Ok(None);
    };
    let mut quarters = untaxed_excess(ctx, org, timeline, Year::of(start), last)?;
    let Some(first) = quarters.first().map(|q| q.quarter) else {
        return Ok(None);
    };
    let days = (first.quarter_start().first_day(), period.last_day());
    let by_hand = added_by_hand(ctx, org, days)?;
    if by_hand.contains(&quarters.iter().map(|q| q.tax).sum()) {
        return Ok(None);
    }
    quarters.retain(|q| !by_hand.contains(&q.tax));
    if quarters.is_empty() {
        return Ok(None);
    }

    let listed: Vec<String> = quarters
        .iter()
        .map(|q| {
            format!(
                "{} квартал {} року — понад ліміт {} грн, не донараховано єдиного податку {} грн",
                q.quarter.quarter(),
                q.quarter.year(),
                format::amount(q.excess),
                format::amount(q.tax)
            )
        })
        .collect();
    Ok(Some(Notice::new(
        FopNotice::ExcessInClosedMonths,
        format!(
            "З доходом до початку обліку дохід {} року перевищив ліміт, а закриті місяці оподатковано за звичайною ставкою, без підвищеної: {}. Закритих місяців програма не змінила",
            first.year(),
            listed.join("; ")
        ),
    )))
}

/// The sums of the single tax the accountant accrued by «Ручна операція» within the days.
fn added_by_hand(ctx: &ReadCtx<'_>, org: &Id, (from, to): (Date, Date)) -> Result<Vec<Amount>> {
    let tax = match org_kind(ctx, org)? {
        OrgKind::Legal => FopTax::SingleTaxLegal,
        _ => FopTax::SingleTaxFop,
    };
    let Some(tax) = tax.find(ctx)? else {
        return Ok(Vec::new());
    };
    let account = module_sdk_ledger::core_catalogs::tax_account(&tax)?;
    let id = tax.id.to_string();
    let chart = ctx.chart()?;
    let mut out = Vec::new();
    for e in ctx.key_entries(org, &SubcontoKey::new(&account, &id), Some(from), Some(to))? {
        let credited = chart.is_under(&e.entry.cr, &account)
            && e.entry.cr_sub[0].as_deref() == Some(id.as_str());
        if credited
            && ctx
                .document_opt(&e.recorder_id)?
                .is_some_and(|d| d.doc_type == MANUAL_OPERATION)
        {
            out.push(e.entry.amount);
        }
    }
    Ok(out)
}
