//! Closing steps of the module.
//!
//! | order | code | what |
//! |---:|---|---|
//! | 15 | `fop.income_check` | classification of receipts, non-monetary settlements, consistency |
//! | 16 | `fop.limit_check` | use of the income limit (п. 291.4, 293.4 ПКУ) |
//! | 17 | `fop.staff_check` | employees of groups 1–2, services of the 2nd group |
//! | after 17 | `fop.lease_depreciation` | the depreciation of the own and leased objects in the expenses of a ФОП on the general system, the payments for assets and the taxes booked as expenses before the update |
//! | 64 | `fop.single_tax` | Дт 949 (98) Кт 641 — ЄП |
//! | 65 | `fop.military_levy` | Дт 949 Кт 642 — ВЗ ФОП і юрособи 3 групи |
//! | 66 | `fop.esv_self` | Дт 949 Кт 651 — ЄСВ за себе |
//! | 67 | `fop.general_pdfo` | Дт 949 Кт 641 / 642 — ПДФО і ВЗ ФОП на загальній системі |
//!
//! Accruals go to 949 before step 70 closes it to 79. The scope of every step is a month;
//! the quarter of the 3rd group is checked inside the step.

mod asset_payments;
mod fop_esv_self;
mod fop_general_pdfo;
mod fop_income_check;
mod fop_lease_depreciation;
mod fop_limit_check;
mod fop_military_levy;
mod fop_single_tax;
mod fop_staff_check;
mod former_expenses;
mod goods_payments;
mod method_change;
mod own_depreciation;
mod registration_month;
mod tax_payments;
mod tax_transition;

pub use fop_esv_self::EsvSelfStep;
pub use fop_general_pdfo::GeneralPdfoStep;
pub use fop_income_check::IncomeCheck;
pub use fop_lease_depreciation::{LeaseDepreciationStep, STEP as LEASE_DEPRECIATION};
pub use fop_limit_check::LimitCheck;
pub use fop_military_levy::MilitaryLevyStep;
pub use fop_single_tax::SingleTaxStep;
pub use fop_staff_check::StaffCheck;

use crate::model::status::{Group, Timeline};
use crate::model::taxes::{FopExpense, FopTax};
use module_sdk_ledger::prelude::*;

// Whether the organization has a status (a single tax payer status) in a month.
use crate::registers::fop_income::{active_in as active, single_in};

/// Registers the closing steps in the order of the closing.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.closing_step(IncomeCheck)
        .closing_step(LimitCheck)
        .closing_step(StaffCheck)
        .closing_step(LeaseDepreciationStep)
        .closing_step(SingleTaxStep)
        .closing_step(MilitaryLevyStep)
        .closing_step(EsvSelfStep)
        .closing_step(GeneralPdfoStep);
}

/// Why a step of the single tax is not shown.
const SINGLE_TAX: &str = "єдиний податок";
/// Why a step of a FOP on the general system is not shown.
const GENERAL_SYSTEM: &str = "загальна система оподаткування ФОП";

fn date(d: Date) -> String {
    d.format("%d.%m.%Y").to_string()
}

/// The tax with the account of its settlements (its card in «Податки та збори») and
/// the expense item of its accrual.
fn ids(
    r: &ReadCtx<'_>,
    tax: FopTax,
    item: FopExpense,
) -> Result<(module_sdk_ledger::core_catalogs::TaxSettlement, Id)> {
    Ok((
        module_sdk_ledger::core_catalogs::require_tax_settlement(r, tax.code())?,
        item.item(r)?.id,
    ))
}

/// What the quarter before the one that ends with `period` lacks on the account of `tax`: its month
/// stays closed by a former calculation of step `step`, and the tax of a quarter is the total of the
/// year less the recomputed total of the earlier quarters, so the difference is in neither. It is
/// entered separately in the quarter in which it is found, within the year (Положення № 88 п. 4.6,
/// 4.11). An empty quarter, a quarter closed again: nothing.
fn earlier_quarter(
    ctx: &ReadCtx<'_>,
    org: &Id,
    step: &str,
    period: Period,
    tax: &module_sdk_ledger::core_catalogs::TaxSettlement,
) -> Result<Option<EarlierQuarter>> {
    if period.month() <= 3 {
        return Ok(None);
    }
    let month = period.prev_quarter();
    let kept = module_sdk_ledger::closing::kept_by_month(ctx, org, step, month)?;
    Ok(kept
        .map(|k| k.credited(tax.account()))
        .filter(|sum| !sum.is_zero())
        .map(|amount| EarlierQuarter {
            amount,
            label: format!("{} квартал {}", month.quarter(), month.year()),
        }))
}

/// The correction of the year in a quarter without a month of the tax (`taxed`): the difference of a
/// closed quarter passes to the next one, which may be closed too, so any earlier quarter of the year
/// may have left it.
fn left_behind(
    ctx: &ReadCtx<'_>,
    org: &Id,
    step: &str,
    period: Period,
    tax: &module_sdk_ledger::core_catalogs::TaxSettlement,
    taxed: impl Fn(Period) -> bool,
) -> Result<Option<EarlierQuarter>> {
    if !taxed_before(period, &taxed) {
        return Ok(None);
    }
    let last = period.prev_quarter();
    let earlier = earlier_quarter(ctx, org, step, period, tax)?;
    Ok(earlier.map(|e| {
        if last.quarter_start().through(last).any(&taxed) {
            return e;
        }
        EarlierQuarter {
            label: format!("попередні квартали {} року", period.year()),
            ..e
        }
    }))
}

/// Whether an earlier quarter of the year had a month of the tax.
fn taxed_before(period: Period, taxed: impl Fn(Period) -> bool) -> bool {
    let (first, last) = (period.year_of().first_period(), period.prev_quarter());
    first <= last && first.through(last).any(taxed)
}

/// Whether the month has a day of the 3rd group.
fn group_3_in(timeline: &Timeline, month: Period) -> bool {
    timeline
        .periods(month.first_day(), month.last_day())
        .iter()
        .any(|(_, _, s)| s.group == Some(Group::G3))
}

/// What to do with a correction of [`left_behind`].
const LEFT_BEHIND: &str = "виправлення, бо період закрито за попереднім розрахунком. Якщо цей податок уже нараховано ручною операцією, скасуйте її проведення. Звірте суму з поданою декларацією; якщо в ній її немає, подайте уточнюючу декларацію";

/// The correction of an earlier quarter ([`earlier_quarter`]).
struct EarlierQuarter {
    amount: Amount,
    /// «1 квартал 2027».
    label: String,
}

impl EarlierQuarter {
    /// The content of its entry; `tax`: the tax in the genitive.
    fn content(&self, tax: &str) -> String {
        format!(
            "Виправлення {tax} за {}: після оновлення програми розрахунок інший, а квартал лишився закритим",
            self.label
        )
    }

    /// The end of the notice about the sum to pay.
    fn also(&self) -> String {
        format!(
            " і ще {} грн — виправлення за {}",
            module_sdk_ledger::format::amount(self.amount),
            self.label
        )
    }
}

/// The end of the notice about the sum to pay: nothing without a correction.
fn also(earlier: Option<&EarlierQuarter>) -> String {
    match earlier {
        Some(e) => e.also(),
        None => String::new(),
    }
}

/// Дт `dr` Кт the settlement account of `tax` (from its card).
fn accrual(
    out: &mut StepOutcome,
    dr: &str,
    expense_item: Option<Id>,
    tax: &module_sdk_ledger::core_catalogs::TaxSettlement,
    amount: Amount,
    content: String,
) {
    let mut e = tax.credit(dr, amount).content(content);
    if let Some(i) = expense_item {
        e = e.dr_subs([i]);
    }
    out.movements.entry(e);
}
