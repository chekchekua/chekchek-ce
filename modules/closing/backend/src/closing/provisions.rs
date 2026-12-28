//! `closing.provisions` (48): «Нарахування й перегляд забезпечень». The provisions of the future
//! expenses of the accounting policy ([`ProvisionRule`]: the warranty repairs, the claims, the
//! onerous contracts), Дт 92, 93, 94 Кт 472–474, and the review of their balances by the document
//! «Перегляд забезпечень» ([`crate::documents::provision_review`]).
//!
//! НП(С)БО 11 п. 12: a provision is created for the future operating expenses, and its amount is an
//! expense; п. 15: the amount is an estimate on the balance date; п. 16: it covers only the
//! expenses it was created for (the documents of the expenses post them to Дт 47x).
//!
//! П. 17: the balance is reviewed on every balance date and corrected. The step brings it to the
//! amount the accountant named: a decrease is Дт 47x Кт 719 whatever the year of the provision (п. 5:
//! a liability that is not to be repaid «включається до складу доходу звітного періоду»; Інструкція
//! № 291: Дт 47 Кт 71), an increase is Дт 92, 93, 94 Кт 47x. Nobody but the accountant knows the
//! amount, so without the document the step posts nothing and warns on 31 December. An error of a
//! past year is not a review: it goes to 44 (НП(С)БО 6 п. 4) by a manual entry.
//!
//! The base «revenue» is the net turnover of 70 of the month, without VAT, and without the returns
//! (704) when the account is the whole group 70. It runs after the steps that post income and
//! before the closing of the income and expenses (70).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kernel::{Rounding, format_date_ua};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind, Ref};

use crate::documents::provision_review::{PROVISIONS as REVIEWED, Reviewed, reviewed_within};
use crate::domain::format::{money, period_title};
use crate::model::changed_rules::PROVISIONS_BY_POLICY;
use crate::model::policy::{ClosingPolicy, ProvisionBase, ProvisionRule};
use crate::rules::notices::ClosingNotice;

pub struct Provisions;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.provisions` (48).
    pub ProvisionsStep = "closing.provisions"
);

/// Income item of a decrease (seeded by the module).
pub const RELEASE_ITEM: &str = "provision_release";

/// The accounts the step posts to: the provisions, the expenses and the income of a decrease.
const POSTS_TO: &[&str] = &[
    acc::PENSION_PROVISION.code(),
    acc::WARRANTY_PROVISION.code(),
    acc::OTHER_PROVISIONS.code(),
    acc::LAND_RESTORATION_PROVISION.code(),
    acc::ADMINISTRATIVE_EXPENSES.code(),
    acc::SELLING_EXPENSES.code(),
    acc::OTHER_OPERATING_EXPENSES.code(),
    acc::OTHER_OPERATING_INCOME_ITEMS.code(),
];

impl ClosingStep for Provisions {
    fn version(&self) -> u32 {
        1
    }

    fn code(&self) -> &str {
        ProvisionsStep::CODE
    }

    fn label(&self) -> &str {
        "Нарахування й перегляд забезпечень (472–474)"
    }

    fn order(&self) -> u32 {
        48
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    /// The step is new to the books of an earlier release: a month closed without it stays closed.
    fn added_by_rule(&self) -> Option<&'static str> {
        Some(PROVISIONS_BY_POLICY.code)
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let date = period.last_day();
        if !module_sdk_ledger::rule_start::acts_on(&read, org, &PROVISIONS_BY_POLICY, date)? {
            return Ok(StepOutcome::skipped_because(
                "Місяць закрито попередньою версією програми, у якій цього кроку не було",
            ));
        }

        let policy = ClosingPolicy::for_org(&read, org, date)?;
        let month = Month {
            read: &read,
            org,
            period,
            rules: policy.provisions.rules(),
        };
        let mut out = StepOutcome::default();
        let mut accrued: BTreeMap<String, Amount> = BTreeMap::new();
        for rule in month.rules {
            let amount = month.accrue(rule, &mut out)?;
            *accrued
                .entry(rule.provision_account.code().to_string())
                .or_default() += amount;
        }
        let total: Amount = accrued.values().copied().sum();
        if total.is_positive() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::ProvisionsAccrued,
                format!(
                    "{}: нараховано забезпечень {}",
                    period_title(period),
                    money(total)
                ),
            )));
        }

        let reviewed = reviewed_within(&read, org, period.first_day(), date)?;
        month.review(&reviewed, &accrued, &mut out)?;
        if period.is_year_end() {
            month.remind(&reviewed, &accrued, &mut out)?;
        }
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The provisions of a month.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    rules: &'a [ProvisionRule],
}

impl Month<'_, '_> {
    /// Accrues the provision of a row of the policy; returns its amount.
    fn accrue(&self, rule: &ProvisionRule, out: &mut StepOutcome) -> Result<Amount> {
        let amount = match (rule.base, rule.rate, rule.amount) {
            (ProvisionBase::Revenue, Some(rate), _) => self
                .revenue(rule.revenue_code())?
                .percent(rate, Rounding::Kopeck),
            (ProvisionBase::Fixed, _, Some(amount)) => amount,
            // `policy.set` rejects a row without its rate or amount.
            (ProvisionBase::Revenue, None, _) | (ProvisionBase::Fixed, _, None) => Amount::ZERO,
        };
        if !amount.is_positive() {
            return Ok(Amount::ZERO);
        }
        let content = format!(
            "Нарахування забезпечення «{}» за {}",
            rule.name,
            self.period.label_ua()
        );
        self.expense(
            &rule.expense_account,
            rule.expense_item,
            &rule.provision_account,
            amount,
            content,
            out,
        )?;
        Ok(amount)
    }

    /// Дт the account of the expenses Кт the provision.
    fn expense(
        &self,
        account: &Account,
        item: Option<Ref<ExpenseItem>>,
        provision: &Account,
        amount: Amount,
        content: String,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let chart = self.read.chart()?;
        let analytics = Analytics::of(item.map(|i| (ExpenseItem::CODE, i.id())))?;
        out.movements.entry(
            GlEntry::between(account.clone(), provision.clone(), amount)
                .dr_analytics(&chart, &analytics)
                .content(content),
        );
        Ok(())
    }

    /// The net income of the month on `account`: the credit less the debit (the VAT, and the
    /// returns under the group 70), without the closing to 79.
    fn revenue(&self, account: &str) -> Result<Amount> {
        let rows = self.read.corr_turnovers(
            self.org,
            account,
            self.period.first_day(),
            self.period.last_day(),
        )?;
        Ok(rows
            .iter()
            .filter(|r| !r.corr.starts_with(acc::FINANCIAL_RESULTS.code()))
            // An entry inside the group moves no income.
            .filter(|r| !r.corr.starts_with(account))
            .map(|r| r.cr - r.dr)
            .sum())
    }

    /// The credit balance of a provision at the end of the month, with what the step accrued.
    fn balance(&self, account: &str, accrued: &BTreeMap<String, Amount>) -> Result<Amount> {
        let net =
            self.read
                .account_net(self.org, &AccountQuery::new(account), end_of(self.period))?;
        Ok(match accrued.get(account) {
            Some(accrued) => *accrued - net,
            None => -net,
        })
    }

    /// Brings every reviewed provision to the amount its document names (НП(С)БО 11 п. 17).
    fn review(
        &self,
        reviewed: &[(Reviewed, Document)],
        accrued: &BTreeMap<String, Amount>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let chart = self.read.chart()?;
        let release = Analytics::of(
            self.read
                .catalog_by_code(IncomeItem::CODE, RELEASE_ITEM)?
                .map(|i| (IncomeItem::CODE, i.id)),
        )?;
        for (r, review) in reviewed {
            let left = self.balance(r.account.code(), accrued)?;
            let title = format!(
                "рахунок {}, перегляд № {} від {}",
                r.account.code(),
                review.number,
                format_date_ua(review.date)
            );
            if left > r.required {
                out.movements.entry(
                    GlEntry::between(
                        r.account.clone(),
                        acc::OTHER_OPERATING_INCOME_ITEMS.account(),
                        left - r.required,
                    )
                    .cr_analytics(&chart, &release)
                    .content(format!("Зменшення забезпечення: {title}")),
                );
            } else if left < r.required {
                let short = r.required - left;
                let rule = self
                    .rules
                    .iter()
                    .find(|p| p.provision_account.code() == r.account.code());
                let Some(expense) = r
                    .expense_account
                    .clone()
                    .or_else(|| rule.map(|p| p.expense_account.clone()))
                else {
                    out.diagnostics.push(Diagnostic::from(Notice::new(
                        ClosingNotice::ProvisionReview,
                        format!(
                            "Забезпечення не збільшено на {}: {title} — рахунку витрат не вказано",
                            money(short)
                        ),
                    )));
                    continue;
                };
                self.expense(
                    &expense,
                    rule.and_then(|p| p.expense_item),
                    &r.account,
                    short,
                    format!("Збільшення забезпечення: {title}"),
                    out,
                )?;
            }
        }
        Ok(())
    }

    /// The reminder of 31 December: the balances nobody reviewed, those of the rows of the policy
    /// and those that came to the books without a row (the opening balances, a manual entry): п. 17
    /// asks to review every one.
    fn remind(
        &self,
        reviewed: &[(Reviewed, Document)],
        accrued: &BTreeMap<String, Amount>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut seen: BTreeSet<&str> = reviewed.iter().map(|(r, _)| r.account.code()).collect();
        for rule in self.rules {
            let account = rule.provision_account.code();
            if !seen.insert(account) {
                continue;
            }
            let left = self.balance(account, accrued)?;
            if !left.is_positive() {
                continue;
            }
            out.diagnostics
                .push(self.unreviewed(&format!("«{}» ({account})", rule.name), left));
        }

        let mut others: BTreeMap<String, Amount> = BTreeMap::new();
        for account in REVIEWED {
            let query = AccountQuery::new(account);
            for row in self
                .read
                .account_balance(self.org, &query, end_of(self.period))?
            {
                if !seen.contains(row.account.as_str()) {
                    *others.entry(row.account.clone()).or_default() -= row.net();
                }
            }
        }
        for (account, left) in others.iter().filter(|(_, left)| left.is_positive()) {
            out.diagnostics
                .push(self.unreviewed(&format!("на рахунку {account}"), *left));
        }
        Ok(())
    }

    /// The warning that the balance `left` of the provision `what` was not reviewed.
    fn unreviewed(&self, what: &str, left: Amount) -> Diagnostic {
        Diagnostic::from(Notice::new(
            ClosingNotice::ProvisionReview,
            format!(
                "Забезпечення {what} на {}: залишок {} не переглянуто",
                format_date_ua(self.period.last_day()),
                money(left)
            ),
        ))
        .cause("Залишок забезпечення переглядають на кожну дату балансу і, якщо треба, збільшують або зменшують (НП(С)БО 11 п. 17). Скільки ще знадобиться, програма не знає")
    }
}
