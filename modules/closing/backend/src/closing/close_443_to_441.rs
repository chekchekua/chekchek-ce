//! `closing.close_443_to_441` (95): at the year end, the profit used in the reporting period (443:
//! dividends, reserve capital and other uses of the profit) is closed to the retained earnings,
//! leaving the balance of 44 on one sub-account (Інструкція № 291, субрахунок 443 «Прибуток,
//! використаний у звітному періоді»: «Сальдо на цьому субрахунку у кінці року закривається у
//! кореспонденції із субрахунками 441 та/або 442 з виведенням сальдо на одному з цих субрахунків»).
//! The step runs after the result of the year is closed to 44 (90):
//!
//! 1. 443 is closed to 441 up to the credit balance of 441 (Дт 441 Кт 443), and the rest to 442 (Дт
//!    442 Кт 443);
//! 2. if 441 still has a credit balance and 442 a debit balance, they are netted by the smaller of
//!    the two (Дт 441 Кт 442), so 44 keeps its balance on one sub-account.
//!
//! A year without a balance of 443 is skipped: the norm ties the single sub-account to the closing
//! of 443.
//!
//! The entries of 443 carry the equity movement of each part on both sides; the netting of 441 and
//! 442 carries «Чистий прибуток (збиток) за звітний період» on both sides. All these entries stay
//! within the column «Нерозподілений прибуток» of form № 4 and net to zero there.

use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Account;

use crate::domain::format::money;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::{acc, end_of, net_by_side, net_or_zero, subs};
use module_sdk_ledger::closing::steps::NET_PROFIT_MOVEMENT;
use module_sdk_ledger::gl::CarriedSide;
use std::collections::BTreeMap;

/// Profit used in the reporting period.
pub const USED_PROFIT: &str = module_sdk_ledger::acc::PROFIT_USED.code();

/// Subconto kind of the equity movements.
const EQUITY_MOVEMENT: &str = "equity_movement";

pub struct Close443;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.close_443_to_441` (95).
    pub Close443Step = "closing.close_443_to_441"
);

impl ClosingStep for Close443 {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        Close443Step::CODE
    }

    fn label(&self) -> &str {
        "Списання використаного прибутку (443 → 441, 442)"
    }

    fn order(&self) -> u32 {
        95
    }

    fn posts_to(&self) -> &[&str] {
        &[acc::RETAINED_PROFIT, acc::RETAINED_LOSS, USED_PROFIT]
    }

    fn scope(&self) -> StepScope {
        StepScope::YearEnd
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let at = end_of(period);
        // The netting of 441 and 442 is a part of the closing of 443 («з виведенням сальдо на
        // одному з цих субрахунків»): a year without used profit stays unchanged, because the norm
        // of 443 does not cover it (Реалізація; unverified).
        if read.account(USED_PROFIT)?.is_none() {
            return Ok(StepOutcome::skipped());
        }
        let used = net_by_side(&read, org, USED_PROFIT, at)?;
        if used.is_empty() {
            return Ok(StepOutcome::skipped());
        }

        let mut out = StepOutcome::default();
        let total: Amount = used.values().copied().sum();
        if total.is_negative() {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::UsedProfitCredit,
                    format!(
                        "Рахунок 443 має кредитове сальдо {}: використаний прибуток не може бути від'ємним",
                        money(-total)
                    )))
                .cause("Сторно нарахування дивідендів або відрахувань більше, ніж нараховано в році"),
            );
            return Ok(out);
        }
        // Credit balance of 441 and debit balance of 442 after the result of the year (90).
        let mut covering = Covering {
            read: &read,
            year: period.year(),
            retained: -net_or_zero(&read, org, acc::RETAINED_PROFIT, at)?,
            loss: net_or_zero(&read, org, acc::RETAINED_LOSS, at)?,
            to_441: Amount::ZERO,
            to_442: Amount::ZERO,
        };
        covering.close_used(&used, &mut out)?;
        out.diagnostics.push(covering.closed(total));
        covering.net_44(&mut out)?;
        Ok(out)
    }
}

/// The closing of 443 to 441 and 442, and their netting.
struct Covering<'a, 'c> {
    read: &'a ReadCtx<'c>,
    year: i32,
    /// The credit balance of 441, less the parts closed to it.
    retained: Amount,
    /// The debit balance of 442, with the parts closed to it.
    loss: Amount,
    to_441: Amount,
    to_442: Amount,
}

impl Covering<'_, '_> {
    /// Closes every part of 443 to 441 within its credit balance, and the rest to 442.
    fn close_used(
        &mut self,
        used: &BTreeMap<(String, CarriedSide), Amount>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let chart = self.read.chart()?;
        // A credit part of 443 (a storno) returns to 441 first and widens its credit balance.
        let (negative, positive): (Vec<_>, Vec<_>) =
            used.iter().partition(|(_, net)| net.is_negative());
        for ((account, sub), net) in negative.into_iter().chain(positive) {
            let net = *net;
            let on_441 = if net.is_negative() {
                net
            } else {
                net.min(self.retained.max(Amount::ZERO))
            };
            let on_442 = net - on_441;
            for (target, amount, to) in [
                (
                    module_sdk_ledger::acc::RETAINED_PROFIT.any(),
                    on_441,
                    "на нерозподілений прибуток",
                ),
                (
                    module_sdk_ledger::acc::UNCOVERED_LOSSES.any(),
                    on_442,
                    "на непокриті збитки",
                ),
            ] {
                if amount.is_zero() {
                    continue;
                }
                out.movements.entry(
                    GlEntry::between(target.account(), Account::parse(account, &chart)?, amount)
                        .dr_subs(subs(&sub.sub))
                        .cr_carried(sub)
                        .content(format!(
                            "Списання прибутку, використаного у {} році, {to}",
                            self.year
                        )),
                );
            }
            self.retained -= on_441;
            self.loss += on_442;
            self.to_441 += on_441;
            self.to_442 += on_442;
        }
        Ok(())
    }

    fn closed(&self, total: Amount) -> Diagnostic {
        Diagnostic::from(Notice::new(
            ClosingNotice::UsedProfitClosed,
            if self.to_442.is_zero() {
                format!(
                    "Прибуток, використаний у {} році, {} списано на рахунок 441",
                    self.year,
                    money(total)
                )
            } else {
                format!(
                    "Прибуток, використаний у {} році, {} списано: {} на рахунок 441 у межах нерозподіленого прибутку, {} на рахунок 442",
                    self.year,
                    money(total),
                    money(self.to_441),
                    money(self.to_442)
                )
            },
        ))
    }

    /// Nets the credit balance of 441 and the debit balance of 442, so 44 keeps its balance on one
    /// sub-account.
    fn net_44(&self, out: &mut StepOutcome) -> Result<()> {
        let netting = self.retained.min(self.loss);
        if !netting.is_positive() {
            return Ok(());
        }
        let mut e = GlEntry::between(
            module_sdk_ledger::acc::RETAINED_PROFIT.account(),
            module_sdk_ledger::acc::UNCOVERED_LOSSES.account(),
            netting,
        )
        .content(format!(
            "Покриття непокритих збитків нерозподіленим прибутком на кінець {} року",
            self.year
        ));
        if let Some(m) = self
            .read
            .catalog_by_code(EQUITY_MOVEMENT, NET_PROFIT_MOVEMENT)?
        {
            let chart = self.read.chart()?;
            let kinds = [(EQUITY_MOVEMENT, m.id)];
            e = e.dr_by_kind(&chart, kinds).cr_by_kind(&chart, kinds);
        }
        out.movements.entry(e);
        out.diagnostics.push(Diagnostic::from(Notice::new(ClosingNotice::RetainedNetted,
            format!(
                "Сальдо рахунку 44 виведено на один субрахунок: {} непокритих збитків покрито нерозподіленим прибутком (Дт 441 Кт 442)",
                money(netting)
            ))));
        Ok(())
    }
}
