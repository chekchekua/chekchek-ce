//! `closing.cash_flow_and_equity_checks` (96): checks of the year before the annual statements,
//! without entries.
//!
//! * Cash flow (form № 3, НП(С)БО 1):
//!   - `cash_flow_item_missing`: entries on cash accounts (subconto «Стаття руху грошових коштів»)
//!     without an item. The statements infer the item from the corresponding account, so the
//!     warning asks to check the inferred line rather than blocking the year;
//!   - `cash_flow_internal_misused`: an item of kind `internal` (movements between cash accounts)
//!     used against a non-cash account, so the flow disappears from form № 3.
//!
//!   Exchange differences of the step `fx_revaluation` are classified automatically (line 3410) and
//!   are not checked; a transfer between two cash accounts is internal by nature.
//! * Equity (form № 4): `equity_movement_unclassified`: entries on the equity accounts 40–46
//!   without the subconto «Стаття руху капіталу»; form № 4 puts them into line 4290 «Інші зміни в
//!   капіталі».
//!
//! Opening balances (entries against 00) are not movements of the year and are not checked.

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::words;
use std::collections::{BTreeMap, BTreeSet};

use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::core_catalogs::{CashFlowItemData, CashFlowKind};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::format::money;
use module_sdk_ledger::closing::StepKind;

/// Subconto kind of the cash flow items.
const CASH_FLOW_ITEM: &str = "cash_flow_item";
/// Subconto kind of the equity movements.
const EQUITY_MOVEMENT: &str = "equity_movement";
/// Source of the FX revaluation entries (classified to line 3410 automatically).
const FX_SOURCE: &str = "fx_revaluation";
/// Equity accounts checked for the equity movement (Наказ 291, клас 4 без 47–49).
const EQUITY_ROOTS: &[&str] = &[
    acc::REGISTERED_CAPITAL.code(),
    acc::REVALUATION_CAPITAL.code(),
    acc::ADDITIONAL_CAPITAL.code(),
    acc::RESERVE_CAPITAL.code(),
    acc::RETAINED_EARNINGS.code(),
    acc::WITHDRAWN_CAPITAL.code(),
    acc::UNPAID_CAPITAL.code(),
];
/// How many accounts a diagnostic lists.
const MAX_LISTED: usize = 10;

pub struct CashFlowAndEquityChecks;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.cash_flow_and_equity_checks` (96).
    pub CashFlowAndEquityChecksStep = "closing.cash_flow_and_equity_checks"
);

/// Opening balances (against 00) are not movements of the year.
fn is_opening(e: &StoredGlEntry) -> bool {
    e.entry.dr == OPENING || e.entry.cr == OPENING
}

/// Auxiliary account of opening balances.
const OPENING: &str = acc::OPENING_BALANCES.code();

#[derive(Default)]
struct Tally {
    count: usize,
    amount: Amount,
}

impl ClosingStep for CashFlowAndEquityChecks {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        CashFlowAndEquityChecksStep::CODE
    }

    fn label(&self) -> &str {
        "Контроль статей руху грошових коштів і капіталу"
    }

    fn order(&self) -> u32 {
        96
    }

    fn scope(&self) -> StepScope {
        StepScope::YearEnd
    }

    /// The items make the forms № 3 and № 4, the financial statements of a legal entity (Закон
    /// № 996-XIV ст. 2 ч. 1, ст. 11): a ФОП files none.
    fn applies(&self) -> Option<module_sdk_ledger::Visibility> {
        Some(module_sdk_ledger::Visibility::legal_entity())
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let year = Year {
            read: &read,
            org,
            chart: read.chart()?,
            period,
        };
        let mut out = StepOutcome::skipped();
        year.cash_flow(&mut out)?;
        year.equity(&mut out)?;
        if out.diagnostics.is_empty() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::YearClassificationOk,
                format!(
                    "Рух грошових коштів і зміни капіталу за {} рік класифіковано за статтями",
                    period.year()
                ),
            )));
        }
        Ok(out)
    }
}

/// The entries without an item, by account.
#[derive(Default)]
struct ByAccount(BTreeMap<String, Tally>);

impl ByAccount {
    fn add(&mut self, account: &str, amount: Amount) {
        let t = self.0.entry(account.to_string()).or_default();
        t.count += 1;
        t.amount += amount;
    }

    fn list(&self) -> String {
        self.0
            .iter()
            .take(MAX_LISTED)
            .map(|(a, t)| {
                format!(
                    "{a} — {} ({})",
                    money(t.amount),
                    words::counted(t.count, ["проводка", "проводки", "проводок"])
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The year whose entries the step reads.
struct Year<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    chart: Chart,
    period: Period,
}

impl Year<'_, '_> {
    /// The movements of the year on the accounts, each entry once.
    fn movements<'q>(
        &self,
        accounts: impl IntoIterator<Item = &'q str>,
    ) -> Result<Vec<StoredGlEntry>> {
        let mut seen: BTreeSet<i64> = BTreeSet::new();
        let mut movements = Vec::new();
        for account in accounts {
            let entries = self.read.gl_entries(&EntryQuery {
                org: Some(*self.org),
                from: Some(self.period.year_start().first_day()),
                to: Some(self.period.last_day()),
                account: Some(account.to_string()),
                ..Default::default()
            })?;
            movements.extend(
                entries
                    .into_iter()
                    .filter(|e| seen.insert(e.id) && !is_opening(e)),
            );
        }
        Ok(movements)
    }

    /// The cash accounts: the leaf accounts with the cash flow item, and the place of the item.
    fn cash_accounts(&self) -> BTreeMap<String, usize> {
        self.chart
            .all()
            .filter(|a| self.chart.is_leaf(&a.code))
            .filter_map(|a| {
                a.subconto_index(CASH_FLOW_ITEM)
                    .map(|i| (a.code.clone(), i))
            })
            .collect()
    }

    /// The items of the movements between own cash accounts.
    fn internal_items(&self) -> Result<BTreeSet<String>> {
        let mut internal = BTreeSet::new();
        for i in self.read.catalog_items(CASH_FLOW_ITEM, None)? {
            if i.data_draft::<CashFlowItemData>().strict()?.kind == Some(CashFlowKind::Internal) {
                internal.insert(i.id.to_string());
            }
        }
        Ok(internal)
    }

    /// The entries of cash without an item, or with the item of an internal movement against
    /// another account.
    fn cash_flow(&self, out: &mut StepOutcome) -> Result<()> {
        let cash = self.cash_accounts();
        let internal = self.internal_items()?;
        let mut missing = ByAccount::default();
        let mut misused = ByAccount::default();
        for e in self.movements(cash.keys().map(String::as_str))? {
            if e.source == FX_SOURCE {
                continue;
            }
            let e = &e.entry;
            let (account, item) = match (cash.get(e.dr.as_str()), cash.get(e.cr.as_str())) {
                (Some(i), None) => (&e.dr, &e.dr_sub[*i]),
                (None, Some(i)) => (&e.cr, &e.cr_sub[*i]),
                // A transfer between cash accounts.
                (Some(_), Some(_)) | (None, None) => continue,
            };
            match item {
                None => missing.add(account, e.amount),
                Some(id) if internal.contains(id) => misused.add(account, e.amount),
                Some(_) => {}
            }
        }

        if let Some(first) = missing.0.keys().next() {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::CashFlowItemMissing,
                    format!(
                        "Рух грошових коштів за {} рік без статті руху коштів: {}",
                        self.period.year(),
                        missing.list()
                    )))
                .cause("Звіт про рух грошових коштів (форма № 3) складається за статтями; без статті рядок визначається за кореспондуючим рахунком автоматично")
                .link(super::links::account_card(
                    self.org,
                    self.period.year_start().first_day(),
                    self.period.last_day(),
                    first,
                )),
            );
        }
        if !misused.0.is_empty() {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::CashFlowInternalMisused,
                    format!(
                        "Стаття «внутрішнє переміщення» використана в розрахунках з негрошовими рахунками: {}",
                        misused.list()
                    )))
                .cause("Внутрішнє переміщення між власними рахунками не потрапляє у форму № 3; оплата постачальнику чи надходження від покупця з такою статтею зникне зі звіту"),
            );
        }
        Ok(())
    }

    /// The entries of the equity without the item of the equity movement.
    fn equity(&self, out: &mut StepOutcome) -> Result<()> {
        let roots = EQUITY_ROOTS
            .iter()
            .copied()
            .filter(|root| self.chart.get(root).is_some());
        let mut unclassified = ByAccount::default();
        for e in self.movements(roots)? {
            for (account, sub) in [
                (&e.entry.dr, &e.entry.dr_sub),
                (&e.entry.cr, &e.entry.cr_sub),
            ] {
                if !EQUITY_ROOTS.iter().any(|r| account.starts_with(r)) {
                    continue;
                }
                let index = self
                    .chart
                    .get(account)
                    .and_then(|a| a.subconto_index(EQUITY_MOVEMENT));
                if index.is_some_and(|index| sub[index].is_none()) {
                    unclassified.add(account, e.entry.amount);
                }
            }
        }

        if !unclassified.0.is_empty() {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::EquityMovementUnclassified,
                    format!(
                        "Зміни власного капіталу за {} рік без статті руху капіталу: {}",
                        self.period.year(),
                        unclassified.list()
                    )))
                .cause("Звіт про власний капітал (форма № 4) розподіляє зміни за статтями; некласифіковані зміни потрапляють у рядок 4290 «Інші зміни в капіталі»"),
            );
        }
        Ok(())
    }
}
