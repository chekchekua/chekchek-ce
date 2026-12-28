//! Step `production.final_check` (39). Once the levels have closed 91 and 24, it checks that 23
//! equals the WIP valued by the levels and has no credit balance (the registry rules
//! `production.overhead_fully_allocated`, `production.wip_matches_ledger` and
//! `production.wip_not_credit`, one rule for each check) and that 24 is closed. Checking the stock
//! register against 25 and 26 is left to the month-end rule of the `stock` mirror
//! (`engine.register_matches_ledger_month_end`, the step «Контрольні перевірки»). It also names the
//! unfinished orders whose materials the output of the month took ([`super::unvalued_orders`]).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{Gate, RuleScope};

use super::unvalued_orders::unvalued_orders;
use super::{codes_from_final_check, money, step};
use crate::queries::month_data::MonthData;
use crate::rules::notices::ProductionNotice;
use crate::rules::overhead::OVERHEAD_FULLY_ALLOCATED;
use crate::rules::wip::{WIP_MATCHES_LEDGER, WIP_NOT_CREDIT};
use module_sdk_ledger::notice::Notice;

/// Step 39: after the levels 91 and 24 are closed, 23 equals the WIP valued by the levels.
pub struct FinalCheck;

impl ClosingStep for FinalCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        step::FINAL_CHECK
    }

    fn label(&self) -> &str {
        "Виробництво: підсумкова перевірка"
    }

    fn order(&self) -> u32 {
        39
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        if !module_sdk_ledger::closing::applicability::module_runs(
            &cx.read(),
            crate::model::MODULE,
            org,
            period,
        )? {
            return Ok(StepOutcome::skipped());
        }
        // The registry rules check the month: 91 = 0, 23 = WIP and 23 has no credit balance.
        let rules = cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[OVERHEAD_FULLY_ALLOCATED, WIP_MATCHES_LEDGER, WIP_NOT_CREDIT]),
            Gate::Close,
        )?;
        let read = cx.read();
        let data = MonthData::load(&read, org, period, &codes_from_final_check(read.app()))?;
        let mut out = StepOutcome::default();
        let names = read.names();
        out.diagnostics.extend(rules);
        for ((d, p), a) in &data.ledger.bal24 {
            if a.is_zero() {
                continue;
            }
            // The defects step and the level steps (`production_defects`,
            // `production_level::defects`) write off every balance of 24 of the month, and an error
            // in them stops the closing before this step. A balance left over is therefore a bug in
            // the program, not a problem in the data.
            return Err(Error::internal(format!(
                "після закриття на рахунку 24 лишилося {} ({}, «{}»)",
                money(*a),
                data.settings(d)?.name,
                // saturate: a key without a product shows blank
                p.as_deref().map(|x| names.get(x)).unwrap_or_default()
            )));
        }
        if out.diagnostics.is_empty() {
            // The costs of a development are an asset, not the work in progress of the products.
            let rows = data.ledger.raw23.values().flatten();
            let in_progress = rows.filter(|(side, _)| !data.is_development(side));
            let total: Amount = in_progress.map(|(_, amount)| *amount).sum();
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::Closed,
                format!(
                    "Рахунки 91 і 24 закрито; незавершене виробництво на кінець місяця {}",
                    money(total)
                ),
            )));
        }
        unvalued_orders(&read, &data, &mut out)?;
        Ok(out)
    }
}
