//! The inventory of the reserve on 31.12 ([`YearEnd::take_inventory`]).

use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind as _;

use super::RESERVE_ACCOUNT;
use super::before_start::before_start_diagnostic;
use super::inventory::InventoryTable;
use super::need::{Need, estimate_diagnostics, need_on};
use super::parts::{ReservePart, ReserveSum, held, reserve_entries, split_parts};
use crate::model::policy::PayrollPolicy;
use crate::payroll::calc::Env;
use crate::payroll::documents::posting::seeded;
use crate::payroll::rules::notices::PayrollClosingNotice as N;

/// The reserve on 31.12.
pub(super) struct YearEnd<'a, 'r> {
    pub ctx: &'a ReadCtx<'r>,
    pub env: &'a Env<'a>,
    pub org: &'a Id,
    pub chart: &'a Chart,
    pub on: chrono::NaiveDate,
    /// What 471 holds after the entries the step made before the inventory.
    pub balance: Amount,
}

impl YearEnd<'_, '_> {
    /// Brings 471 to the need: charges a shortage, reverses an excess (red storno), and shows the
    /// calculation of the need by employee.
    pub fn take_inventory(&self, policy: &PayrollPolicy, out: &mut StepOutcome) -> Result<()> {
        // The calculation of the need, row by row: the same numbers that add up to the need
        // (Положення № 879 розд. III п. 8.2, 8.6: the inventory states the provision «разом із
        // відповідними розрахунками»).
        let mut breakdown = InventoryTable::new(self.on);
        let need = need_on(
            self.ctx,
            self.env,
            self.org,
            policy,
            self.on,
            Some(&mut breakdown),
        )?;
        estimate_diagnostics(&need, self.on, out);
        before_start_diagnostic(&need.before_start, out);

        let diff = need.total - self.balance;
        let held = self.held(out)?;
        let corrections = if diff.is_zero() {
            Vec::new()
        } else {
            self.correct(&need, diff, held, out)?
        };

        out.diagnostics.push(
            Diagnostic::from(Notice::new(
                N::VacationReserveInventoryResult,
                self.text(&need, diff, &corrections),
            ))
            .table(breakdown.finish(need.total, self.balance, diff)),
        );
        Ok(())
    }

    /// What 471 holds of each part is its balance by the item of the part on the side of 471: the
    /// accountant's opening balance and manual entries with their item, every entry of the program
    /// with its part, and this step's entries too.
    fn held(&self, out: &StepOutcome) -> Result<ReserveSum> {
        let items = (
            seeded(self.ctx, ExpenseItem::CODE, ReservePart::Pay.item())?.to_string(),
            seeded(self.ctx, ExpenseItem::CODE, ReservePart::Esv.item())?.to_string(),
        );
        let items = (items.0.as_str(), items.1.as_str());
        let booked = self.ctx.gl_entries(&EntryQuery {
            org: Some(*self.org),
            to: Some(self.on),
            account: Some(RESERVE_ACCOUNT.to_string()),
            ..Default::default()
        })?;
        let mut sum = held(self.chart, booked.iter().map(|b| &b.entry), items)?;
        sum += held(self.chart, out.movements.gl.iter(), items)?;
        Ok(sum)
    }

    /// Posts the correction `diff` and returns it by expense account.
    ///
    /// The parts of the correction are the exact remainders of each part (НП(С)БО 11 п. 17): the
    /// ESV of the need less the ESV on 471, and the pay as the rest (the pay of the need less the
    /// pay on 471). If the ESV need falls (a specialist of a Дія Сіті resident), the correction
    /// reverses the ESV, not the pay.
    fn correct(
        &self,
        need: &Need,
        diff: Amount,
        held: ReserveSum,
        out: &mut StepOutcome,
    ) -> Result<Vec<(String, Amount)>> {
        let need_esv: Amount = need.by_key.values().map(|s| s.esv).sum();
        let esv = need_esv - held.esv;
        let parts = ReserveSum {
            pay: diff - esv,
            esv,
        };
        let text = format!(
            "Інвентаризація забезпечення виплат відпусток на {}: {}",
            module_sdk_ledger::kernel::format_date_ua(self.on),
            if diff.is_positive() {
                "донарахування"
            } else {
                "сторно надлишку"
            }
        );
        let mut corrections: Vec<(String, Amount)> = Vec::new();
        for (key, sum) in split_parts(parts, &need.by_key)? {
            if sum.total().is_zero() {
                continue;
            }
            match corrections.iter_mut().find(|(a, _)| *a == key.account) {
                Some((_, s)) => *s += sum.total(),
                None => corrections.push((key.account.clone(), sum.total())),
            }
            reserve_entries(
                self.ctx,
                self.chart,
                &key,
                sum,
                |part| format!("{text} — {}", part.label()),
                out,
            )?;
        }
        Ok(corrections)
    }

    fn text(&self, need: &Need, diff: Amount, corrections: &[(String, Amount)]) -> String {
        let by_account = if corrections.is_empty() {
            String::new()
        } else {
            format!(
                " ({})",
                corrections
                    .iter()
                    .map(|(a, x)| format!(
                        "Дт {a} Кт 471 {}",
                        module_sdk_ledger::kernel::format_amount_ua(*x)
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let without_esv = if need.without_esv > 0 {
            format!(
                ". Спеціалістів резидента Дія Сіті без ЄСВ: {} — їхні відпускні покриває мінімальний страховий внесок (ч. 14¹ ст. 8 Закону № 2464-VI; тимчасово)",
                need.without_esv
            )
        } else {
            String::new()
        };
        format!(
            "Інвентаризація забезпечення виплат відпусток на {}: потрібно {} грн (невикористані дні × середньоденна × (1 + ЄСВ), розрахунок за працівниками — у таблиці), на рахунку 471 {} грн; коригування {} грн{by_account}{without_esv}",
            module_sdk_ledger::kernel::format_date_ua(self.on),
            module_sdk_ledger::kernel::format_amount_ua(need.total),
            module_sdk_ledger::kernel::format_amount_ua(self.balance),
            module_sdk_ledger::kernel::format_amount_ua(diff),
        )
    }
}
