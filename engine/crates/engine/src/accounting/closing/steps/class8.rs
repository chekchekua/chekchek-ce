//! `class8_writeoff` (8) «Списання рахунків класу 8»: the balance of 80–84 at the end of the month
//! goes to the function accounts 23 and 91–94, as Дт 23 / 91–94 Кт 80–84 (Інструкція № 291, клас 8
//! абз. 5: «з щомісячним списанням сальдо рахунків у кореспонденції з рахунком 23 і рахунками класу
//! 9»; кореспонденція 80–84 за кредитом — лише 23, 91, 92, 93, 94). The costs of repairing defects
//! go the same way to 24 (рахунок 24: за дебетом — «витрати на виправлення браку»; розд. I: a pair
//! that the Instruction does not give is set by the enterprise). It runs before the costing of 23,
//! the write-off of 24 and the allocation of 91 (32–40) and before the closing of class 9 (70), so
//! they see the expenses of the month.
//!
//! For each leaf account and subconto (expense item, division) of class 8:
//! 1. the part that belongs to a function account recorded with the entries
//!    ([`crate::gl::GlEntry::origin`]: under the scheme «класи 8 і 9», a module's «Дт 92 Кт 661»
//!    was written as «Дт 811 Кт 661») goes to that account with its subconto, its cost object and
//!    its set of dimensions (`origin_carrier`, `origin_dims`: the analytics R of the function
//!    account travel through 80x and come back, and never stand on 80x itself; grouping by the cost
//!    object is required);
//! 2. the rest (a manual operation, a document posted straight to 80–84) goes to the account of
//!    «Відповідність витрат класу 8» ([`crate::accounting::costs::function_account`]: the table,
//!    the cost centre, the expense item);
//! 3. what nothing maps stays: the rule `engine.class8_closed` of the step «Контрольні перевірки»
//!    stops the closing, naming the account and the amount, and this step says why.
//!
//! The write path writes off the entries of the closing steps immediately (the pair «Дт 831 Кт 131,
//! Дт 92 Кт 831»), so their order does not matter. Under the scheme «лише клас 9» the step also
//! writes off a manual entry on 80–84 by the mapping (the norm of the monthly write-off holds
//! whenever class 8 has a balance) and warns that the policy does not keep class 8.

use crate::acc;
use std::collections::BTreeMap;

use chrono::NaiveDate;

use crate::analytics::Analytics;
use crate::gl::{CarriedDims, CarriedSide};
use crate::prelude::*;

use super::code;
use crate::accounting::closing::document::MONTH_CLOSING;
use crate::accounting::closing::gl::{BalanceKey, end_of, net_by_side};
use crate::accounting::costs::element::{BYPASS_ACCOUNTS, FUNCTION_ACCOUNTS, INTERNAL};
use crate::accounting::costs::{
    CostScheme, TRANSIT_ACCOUNT, class8_transit, cost_scheme, function_account, sub_of,
    writeoff_entries,
};
use crate::accounting::format::money;
use crate::accounting::invariants::notices::EngineClosingNotice;
use crate::notice::Notice;
use crate::typed::AnyDocRef;

/// The accounts of class 8 (Інструкція № 291: 80–84; 85 excluded by the order № 148 of
/// 26.05.2022).
pub const CLASS8_ACCOUNTS: [&str; 5] = ["80", "81", "82", "83", "84"];

pub struct Class8Writeoff;

impl ClosingStep for Class8Writeoff {
    // 2: the cost object and set of the function account come back from `origin_*`, and the R
    // values of the address of «Відповідність витрат класу 8» go to its side
    // 3: the costs recorded for 24 go to 24, not by the mapping to 23
    fn version(&self) -> u32 {
        3
    }
    fn code(&self) -> &str {
        code::CLASS8_WRITEOFF
    }

    /// Legal entity accounting (Закон № 996-XIV ст. 2 ч. 1): a step that did nothing for a ФОП is
    /// marked as not applying (it still runs, because the closing of a ФОП may need it).
    fn legal_entity_only(&self) -> bool {
        true
    }

    fn label(&self) -> &str {
        "Списання рахунків класу 8"
    }

    fn order(&self) -> u32 {
        8
    }

    fn posts_to(&self) -> &[&str] {
        const {
            &[
                acc::MATERIAL_COSTS.code(),
                acc::LABOR_COSTS.code(),
                acc::SOCIAL_CONTRIBUTIONS.code(),
                acc::AMORTIZATION.code(),
                acc::OTHER_OPERATING_COSTS.code(),
                acc::ELEMENT_COSTS_TRANSIT.code(),
                acc::PRODUCTION.code(),
                acc::PRODUCTION_DEFECTS.code(),
                acc::OVERHEADS.code(),
                acc::ADMINISTRATIVE_EXPENSES.code(),
                acc::SELLING_EXPENSES.code(),
                acc::OTHER_OPERATING_EXPENSES.code(),
            ]
        }
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let month = Class8Month::read(&read, org, period)?;
        let mut out = StepOutcome::default();
        out.diagnostics.extend(month.mixed_schemes()?);
        if month.balances.is_empty() {
            out.skipped = out.diagnostics.is_empty();
            return Ok(out);
        }

        let recorded = month.recorded_functions()?;
        let mut total = Amount::ZERO;
        let mut by_mapping = Amount::ZERO;
        for (key, balance) in &month.balances {
            let written_off = match recorded.get(key) {
                Some(functions) => month.write_off_recorded(key, functions, &mut out),
                None => Amount::ZERO,
            };
            total += written_off;
            let rest = *balance - written_off;
            if !rest.is_zero() && month.write_off_mapped(key, rest, &mut out)? {
                total += rest;
                by_mapping += rest;
            }
        }

        if month.scheme == CostScheme::Class9 && !by_mapping.is_zero() {
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::Class8NotKept,
                    format!(
                        "За обліковою політикою рахунки класу 8 не ведуться, але на них є витрати {}: їх списано на рахунки витрат за відповідністю",
                        money(by_mapping)
                    ),
                )
                .cause("Ручна операція чи документ провели витрати на рахунок класу 8 «Витрати за елементами»")
                .into(),
            );
        }
        if !total.is_zero() {
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::Class8WrittenOff,
                    format!(
                        "Витрати за елементами {} списано на рахунки 23, 24, 91–94{}",
                        money(total),
                        if month.transit {
                            " через технічний рахунок 899"
                        } else {
                            ""
                        }
                    ),
                )
                .into(),
            );
        }
        Ok(out)
    }
}

/// A function account with its side (slots, cost object, set), as an entry of class 8 recorded it.
type FunctionSide = (String, CarriedSide);

/// The amounts of a balance of class 8 by the function account they belong to.
type ByFunction = BTreeMap<FunctionSide, Amount>;

/// Class 8 of an organization at the end of a month, with the policy it is written off by.
struct Class8Month<'a> {
    read: &'a ReadCtx<'a>,
    org: &'a Id,
    period: Period,
    chart: Chart,
    /// The balances of 80–84 by leaf account and side.
    balances: BTreeMap<BalanceKey, Amount>,
    scheme: CostScheme,
    /// Whether the write-off goes through the technical account 899.
    transit: bool,
}

impl<'a> Class8Month<'a> {
    fn read(read: &'a ReadCtx<'a>, org: &'a Id, period: Period) -> Result<Self> {
        let chart = read.chart()?;
        let mut balances = BTreeMap::new();
        for account in CLASS8_ACCOUNTS {
            if chart.get(account).is_some() {
                balances.extend(net_by_side(read, org, account, end_of(period))?);
            }
        }
        let date = period.last_day();
        let scheme = cost_scheme(read, org, date)?;
        let transit = class8_transit(read, org, date)? && chart.get(TRANSIT_ACCOUNT).is_some();
        Ok(Class8Month {
            read,
            org,
            period,
            chart,
            balances,
            scheme,
            transit,
        })
    }

    /// The turnovers of `account` in the month, by corresponding account.
    fn turnovers(&self, account: &str) -> Result<Vec<crate::gl::CorrRow>> {
        let (from, to) = (self.period.first_day(), self.period.last_day());
        self.read.corr_turnovers(self.org, account, from, to)
    }

    /// The warning of a primary expense posted straight to 23 / 91–94 in a month with class 8
    /// turnovers: the section III of form № 2 and the analytics of the elements mix two schemes.
    fn mixed_schemes(&self) -> Result<Option<Diagnostic>> {
        let mut uses_class8 = false;
        for account in CLASS8_ACCOUNTS {
            uses_class8 = self.chart.get(account).is_some()
                && self.turnovers(account)?.iter().any(|r| !r.dr.is_zero());
            if uses_class8 {
                break;
            }
        }
        if !uses_class8 {
            return Ok(None);
        }

        let mut direct = Amount::ZERO;
        for account in FUNCTION_ACCOUNTS {
            if self.chart.get(account).is_none() {
                continue;
            }
            for r in self.turnovers(account)? {
                let internal = INTERNAL.iter().any(|p| r.corr.starts_with(p));
                let bypass = BYPASS_ACCOUNTS.iter().any(|p| r.account.starts_with(p));
                if !internal && !bypass {
                    direct += r.dr;
                }
            }
        }
        if direct.is_zero() {
            return Ok(None);
        }

        let cause = if self.scheme.keeps_class8() {
            "Частину витрат проведено до зміни облікової політики на «Класи 8 і 9» або ручною операцією зі списанням класу 8"
        } else {
            "Облікова політика — «Лише клас 9», але частину витрат проведено на рахунки класу 8"
        };
        let notice = Notice::new(
            EngineClosingNotice::Class8Mixed,
            format!(
                "{}: витрати проведено і на рахунки класу 8, і прямо на 23, 91–94 ({}): розділ III форми № 2 і аналітика елементів витрат складаються з двох схем",
                crate::accounting::format::period_title(self.period),
                money(direct)
            ),
        )
        .cause(cause);
        Ok(Some(notice.into()))
    }

    /// What belongs to a recorded function account, per leaf account and subconto, since the last
    /// closing. That closing left 80–84 without a balance (`engine.class8_closed`), and its
    /// write-off through 899 «Дт 899 Кт 811» names no function account, so it would not net against
    /// the expenses of its month (the next month would write them off again and reverse them). The
    /// closing being written is left out for the same reason.
    fn recorded_functions(&self) -> Result<BTreeMap<BalanceKey, ByFunction>> {
        let (since, skip) = closing_window(self.read, self.org, self.period)?;
        let mut recorded: BTreeMap<BalanceKey, ByFunction> = BTreeMap::new();
        let mut credits = Vec::new();
        for account in CLASS8_ACCOUNTS {
            if self.chart.get(account).is_none() {
                continue;
            }
            let to = self.period.last_day();
            for r in self
                .read
                .origin_turnovers(self.org, account, since, to, skip)?
            {
                let key = (r.account.clone(), CarriedSide::plain(r.sub.clone()));
                let function = (
                    r.origin.account.to_string(),
                    CarriedSide::new(
                        r.origin.sub.clone(),
                        r.origin.carrier,
                        CarriedDims::of(r.origin.dims),
                    ),
                );
                if r.debit {
                    let by_function = recorded.entry(key).or_default();
                    *by_function.entry(function).or_default() += r.amount;
                } else {
                    credits.push((key, function, r.amount));
                }
            }
        }
        for (key, function, amount) in credits {
            if let Some(v) = recorded.get_mut(&key).and_then(|m| m.get_mut(&function)) {
                *v -= amount;
            }
        }
        Ok(recorded)
    }

    /// Writes off a balance to the function accounts recorded with its entries. Returns what was
    /// written off.
    fn write_off_recorded(
        &self,
        key: &BalanceKey,
        functions: &ByFunction,
        out: &mut StepOutcome,
    ) -> Amount {
        let mut written_off = Amount::ZERO;
        for ((target, target_side), amount) in functions {
            if amount.is_zero() || !FUNCTION_ACCOUNTS.iter().any(|t| target.starts_with(t)) {
                continue;
            }
            for e in self.entries(key, target, target_side, *amount) {
                out.movements.entry(e);
            }
            written_off += *amount;
        }
        written_off
    }

    /// Writes off `rest` of a balance to the account of «Відповідність витрат класу 8». Returns
    /// `false`, with a diagnostic, if nothing maps it.
    fn write_off_mapped(
        &self,
        key: &BalanceKey,
        rest: Amount,
        out: &mut StepOutcome,
    ) -> Result<bool> {
        let (account, side) = key;
        let item = sub_of(&self.chart, account, &side.sub, "expense_item");
        let division = sub_of(&self.chart, account, &side.sub, "division");
        let item_name = match self.stored(account, "expense_item", &item)? {
            Some(id) => self
                .read
                .catalog_item_opt(&id)?
                .map(|i| format!("стаття «{}»", i.name)),
            None => None,
        }
        .unwrap_or_else(|| "статтю не вказано".into());

        let to = self.period.last_day();
        let mapped = function_account(
            self.read,
            self.org,
            to,
            item.as_deref(),
            division.as_deref(),
        )?;
        let Some(mapped) = mapped else {
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::Class8NotMapped,
                    format!(
                        "{account} / {item_name} / {}: не визначено рахунок витрат, на який списати витрати класу 8",
                        money(rest)
                    ),
                )
                .cause("Проводка на рахунок класу 8 не має рахунку витрат документа, а стаття витрат і підрозділ не мають відповідності")
                .into(),
            );
            return Ok(false);
        };

        let target = mapped.account();
        // The R values of the row's address go to the side of the function account (the core splits
        // them at write time by the rules of the organization); the expense item and division are
        // those of the class 8 side, already in the slots.
        let address = if mapped.address.analytics.is_empty() {
            Analytics::new()
        } else {
            Analytics::of([
                ("expense_item", self.stored(account, "expense_item", &item)?),
                ("division", self.stored(account, "division", &division)?),
            ])?
            .over(&mapped.address.analytics)
        };
        let values: Vec<(&str, String)> = [("expense_item", item), ("division", division)]
            .into_iter()
            .filter_map(|(kind, value)| value.map(|v| (kind, v)))
            .collect();
        let target_side = CarriedSide::plain(crate::analytics::resolve::slots_of(
            &self.chart,
            target,
            &values,
        ));
        for e in self.entries(key, target, &target_side, rest) {
            let e = if address.is_empty() {
                e
            } else if e.dr.code() == target {
                e.dr_analytics(&self.chart, &address)
            } else {
                e.cr_analytics(&self.chart, &address)
            };
            out.movements.entry(e);
        }
        out.diagnostics.push(
            Notice::new(
                EngineClosingNotice::Class8Mapped,
                format!(
                    "{account} / {item_name} / {}: списано на рахунок {target} за {}",
                    money(rest),
                    mapped.by
                ),
            )
            .into(),
        );
        Ok(true)
    }

    /// The id in a subconto of `account`. A subconto that is not an id means a damaged database; the
    /// error names it by its analytics.
    fn stored(&self, account: &str, kind: &str, value: &Option<String>) -> Result<Option<Id>> {
        crate::document::stored_subconto(self.read.app(), kind, Some(account), value.as_deref())
    }

    /// The entries that write `amount` off the balance `key` to the function account `target` on
    /// its side `target_side`, so that the side of the function account gets them back.
    fn entries(
        &self,
        (account, side): &BalanceKey,
        target: &str,
        target_side: &CarriedSide,
        amount: Amount,
    ) -> Vec<GlEntry> {
        writeoff_entries(
            &self.chart,
            account,
            &side.sub,
            target,
            target_side.sub.clone(),
            amount,
            self.transit,
        )
        .into_iter()
        .map(|e| {
            if e.dr.code() == target {
                e.dr_carried(target_side)
            } else if e.cr.code() == target {
                e.cr_carried(target_side)
            } else {
                e
            }
        })
        .collect()
    }
}

/// The window of the origin turnovers for month `period` ([`ReadCtx::origin_turnovers`]): it starts
/// the day after the last posted month closing before it (`None` if no month was closed: from the
/// beginning). Also gives the closing document of the month itself, if it is already written, so
/// that it can be left out (its steps before this one wrote their expenses to class 8 and off
/// immediately).
fn closing_window(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<(Option<NaiveDate>, Option<AnyDocRef>)> {
    let since = read
        .all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![MONTH_CLOSING.into()]),
            to: period.first_day().pred_opt(),
            ..Default::default()
        })?
        .iter()
        .filter(|d| d.status == DocStatus::Posted)
        .map(|d| d.date)
        .max()
        .and_then(|d| d.succ_opt());
    // This is the same document that the orchestrator writes the closing of the month to.
    let skip = crate::accounting::closing::orchestrator::closing_document(read, org, period)?;
    Ok((since, skip.map(AnyDocRef)))
}
