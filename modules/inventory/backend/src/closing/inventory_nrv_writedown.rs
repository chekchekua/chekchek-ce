//! `inventory.nrv_writedown` (order 49): on a balance sheet date (month, quarter or year, according
//! to the policy `inventory.nrvTestPeriod`), reports the write-downs of the period to net
//! realisable value (П(С)БО 9 п. 24–28) once the cost is final (after production 32–39, the markup
//! of the goods sold 44 and the capitalised costs 47, before 70), and gives a reminder when the stock
//! was not tested.

use crate::rules::notices::InventoryNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::std_params;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::year_frame::category;

use crate::documents::{InventoryWritedown, RESTORATION_INCOME, WRITEDOWN_ACCOUNT};
use crate::domain::costing::SOURCE;
use crate::model::policy::NrvTestPeriod;
use crate::reports::WRITEDOWNS_REPORT;

pub struct NrvWritedownStep;

module_sdk_ledger::closing_step_kind!(
    /// The step «Уцінка запасів до чистої вартості реалізації».
    pub NrvWritedown = "inventory.nrv_writedown"
);

/// The accounts of the line «Запаси» of the balance sheet (НП(С)БО 9 п. 6; Інструкція № 291, клас 2).
const INVENTORIES: &[&str] = &[
    acc::MATERIALS.code(),
    acc::LOW_VALUE_ITEMS.code(),
    acc::PRODUCTION.code(),
    acc::PRODUCTION_DEFECTS.code(),
    acc::SEMI_FINISHED_PRODUCTS.code(),
    acc::FINISHED_GOODS.code(),
    acc::AGRICULTURAL_PRODUCTS.code(),
    acc::GOODS.code(),
];

/// Code of the step.
pub const NRV_STEP: &str = NrvWritedown::CODE;

impl ClosingStep for NrvWritedownStep {
    fn version(&self) -> u32 {
        1
    }
    /// The accounting of a legal entity (Закон № 996-XIV ст. 2 ч. 1): not applicable to a ФОП.
    fn legal_entity_only(&self) -> bool {
        true
    }

    fn code(&self) -> &str {
        NRV_STEP
    }

    fn label(&self) -> &str {
        "Уцінка запасів до чистої вартості реалізації"
    }

    fn order(&self) -> u32 {
        49
    }

    fn scope(&self) -> StepScope {
        // The balance dates come from the policy and are checked inside.
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let policy = cx.policy(org, period.last_day())?;
        let test = NrvTestPeriod::of(&policy)?;
        let Some(first) = test.interval(period) else {
            return passed_over(cx, org, period, test);
        };
        let (from, to) = (first.first_day(), period.last_day());

        let carried = carried_inventories(cx, org, to)?;
        let docs = cx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![InventoryWritedown::CODE.to_string()]),
            from: Some(from),
            to: Some(to),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })?;
        let (posted, drafts): (Vec<_>, Vec<_>) = docs.iter().partition(|d| d.is_posted());

        let mut out = StepOutcome::default();
        for draft in drafts {
            out.diagnostics.push(not_posted(draft));
        }
        let on = module_sdk_ledger::kernel::format_date_ua(to);
        if !posted.is_empty() {
            let (down, up) = revalued(cx, &posted)?;
            let report = Link::Report {
                code: WRITEDOWNS_REPORT.into(),
                params: std_params(org, from, to, Value::Null),
            };
            out.diagnostics.push(
                Notice::new(
                    InventoryNotice::NrvWritedownDone,
                    format!(
                        "Запаси на {on} оцінено за чистою вартістю реалізації: уцінка {} грн, відновлення {} грн",
                        module_sdk_ledger::kernel::format_amount_ua(down),
                        module_sdk_ledger::kernel::format_amount_ua(up)
                    ),
                )
                .link(report)
                .into(),
            );
        } else if carried.is_positive() && !is_entrepreneur(cx, org)? {
            out.diagnostics.push(
                Notice::new(
                    InventoryNotice::NrvTestReminder,
                    format!(
                        "Дата балансу {on}: запаси на {} грн. Якщо чиста вартість реалізації якихось запасів нижча за собівартість (псування, застарілість, падіння цін), оформіть «Уцінку запасів до чистої вартості реалізації» (НП(С)БО 9 п. 24–26)",
                        module_sdk_ledger::kernel::format_amount_ua(carried)
                    ),
                )
                .into(),
            );
        } else {
            return Ok(StepOutcome::skipped());
        }
        Ok(out)
    }
}

/// A month without a test of the stock. A value stored before `policy.set` refused it: an interim
/// balance date passed over is never silent.
fn passed_over(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    period: Period,
    test: NrvTestPeriod,
) -> Result<StepOutcome> {
    let mut out = StepOutcome::skipped();
    if test == NrvTestPeriod::Year
        && !is_entrepreneur(cx, org)?
        && period.is_quarter_end()
        && !category::annual_balance_only(&cx.read(), org, Year::of(period.last_day()))?
    {
        out.diagnostics.push(
            Notice::new(
                InventoryNotice::NrvYearWithoutRight,
                "Запаси на квартальну дату балансу не перевірено на знецінення: в обліковій політиці — «На кінець року», а підприємство складає проміжний баланс",
            )
            .cause(crate::model::policy::NRV_YEAR_REFUSED)
            .link(Link::Policy {
                option: crate::model::policy::NRV_TEST_PERIOD_OPTION.to_string(),
            })
            .into(),
        );
    }
    Ok(out)
}

/// A ФОП draws up no balance sheet (Закон № 996-XIV ст. 2 ч. 1), so nothing reminds him of its
/// measurement; a write-down he posted himself is still reported.
fn is_entrepreneur(cx: &StepCtx<'_, '_>, org: &Id) -> Result<bool> {
    Ok(OrgKind::of(&cx.read().catalog_item_of(Organization::CODE, org)?)? == OrgKind::Fop)
}

/// The value of all inventories of the balance sheet at the end of `date`, as its line «Запаси» shows
/// it (НП(С)БО 9 п. 6, 24): the goods of a store less their markup (п. 22) and the work in progress
/// are inventories as much as the stock of a warehouse. Assets held for sale (286) are not.
fn carried_inventories(cx: &StepCtx<'_, '_>, org: &Id, date: Date) -> Result<Amount> {
    let read = cx.read();
    let mut carried = Amount::ZERO;
    for account in INVENTORIES {
        carried += net(&read, org, account, date)?;
    }
    carried -= net(&read, org, acc::ASSETS_HELD_FOR_SALE.code(), date)?;
    Ok(carried)
}

/// The debit balance of `account` with its sub-accounts (a credit is negative: 285).
fn net(read: &ReadCtx<'_>, org: &Id, account: &str, date: Date) -> Result<Amount> {
    if read.account(account)?.is_none() {
        return Ok(Amount::ZERO);
    }
    let rows = read.account_balance(
        org,
        &AccountQuery::new(account),
        MomentBound::end_of_day(date),
    )?;
    Ok(rows.iter().map(|r| r.net()).sum())
}

fn not_posted(draft: &Document) -> Diagnostic {
    Notice::new(
        InventoryNotice::NrvWritedownNotPosted,
        format!("Уцінку запасів {} не проведено", draft.number),
    )
    .cause("Документ збережено як чернетку: запаси на дату балансу показано за собівартістю, хоча комісія визначила нижчу чисту вартість реалізації")
    .link(Link::Document { id: draft.id })
    .into()
}

/// The write-downs and the restorations of the documents `posted`.
fn revalued(cx: &StepCtx<'_, '_>, posted: &[&Document]) -> Result<(Amount, Amount)> {
    let (mut down, mut up) = (Amount::ZERO, Amount::ZERO);
    for d in posted {
        for e in cx.recorder_entries(&d.id)? {
            if e.source != SOURCE {
                continue;
            }
            if e.entry.dr == WRITEDOWN_ACCOUNT {
                down += e.entry.amount;
            } else if RESTORATION_INCOME.covers(&e.entry.cr) {
                up += e.entry.amount;
            }
        }
    }
    Ok((down, up))
}
