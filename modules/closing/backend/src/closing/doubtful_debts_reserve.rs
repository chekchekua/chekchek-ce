//! `closing.doubtful_debts_reserve` (46): the reserve for doubtful debts on the balance date
//! (НП(С)БО 10 «Дебіторська заборгованість», п. 7–10; Інструкція 291, рахунок 38).
//!
//! * The base: the current receivables that are financial assets (НП(С)БО 10 п. 7), that is 34, 36,
//!   37 but 371, 378, 379 (`crate::domain::receivables`), on the accounts of the policy. The policy
//!   rejects 378 and 379, and the step leaves out their rows.
//! * The reserve required on the balance date is estimated by the method of the accounting policy
//!   (`closing.doubtfulDebts.method`, НП(С)БО 10 п. 8):
//!   - `absolute`: the absolute sum of the doubtful debt from the latest posted act «Оцінка
//!     сумнівної дебіторської заборгованості» of the reviewed period, within the debt of the
//!     debtor on the balance date (a debt paid after the act has no doubtful part);
//!   - `aging`: the coefficient of doubtfulness by groups of the term of non-payment
//!     (`agingBuckets`) applied to the receivables aged by the core
//!     (`module_sdk_ledger::settlements::aging`).
//! * The reserve is kept on 38 by debtor and by the article of the receivable
//!   (`acc::DOUBTFUL_DEBTS_PROVISION`, its subconto in the type: a counterparty and an item of
//!   «Статті дебіторської заборгованості»): the article gives the line of the balance the reserve
//!   reduces (1120 / 1125 / 1140 / 1155 of form № 1, the rules of the editions). A blank article (a
//!   manual entry, an earlier base) is the article `trade`; the editions show it in the same line.
//!   A base whose 38 had entries before the article was added keeps one article
//!   (`engine.chart_matches_program` tells why).
//! * The debtor of a receivable is typed by the analytics of its account
//!   (`module_sdk_ledger::settlements::aging::Debtor`). An employee (an accountable person on 372,
//!   which the policy may list) is reserved by the employee, the third analytics of 38 (the
//!   accepted method: the reserve on 372 «в аналітиці по конкретному боржнику», if the policy names
//!   the account). The term of non-payment counts from the end of the term of the advance report,
//!   and for the opening balances from their date ([`overdue_days`]). Every base has that
//!   analytics: a base of an older format epoch is rejected (`store::FORMAT_EPOCH` 9). A debtor of
//!   another kind of analytics (a sub-account of the user under 37 with its own analytics) has no
//!   place on 38: the step warns and tells the accountant how to reserve such a debt by hand, and
//!   keeps the reserve without a counterparty while the policy covers such debtors.
//! * An increase is an operating expense: Дт 944 «Сумнівні та безнадійні борги» Кт 38 (НП(С)БО 10
//!   п. 10, НП(С)БО 16 п. 21). A reserve larger than required is released: Дт 38 Кт 719 «Інші
//!   доходи від операційної діяльності». The expense and the income are the net change of a
//!   debtor's reserve; a reserve that only moves between articles is Дт 38 Кт 38
//!   (`crate::domain::receivables::reserve_moves`).
//! * Review: on the annual balance date, or every quarter by the policy (`period`).
//! * Without a method that creates the reserve (not chosen, or «не створювати», the right of a
//!   micro-enterprise or a non-entrepreneurial society, НП(С)БО 25 розд. I п. 7) the step posts
//!   nothing, but never silently. A posted act of assessment of the reviewed period gives a warning
//!   that leads to the option of the policy (`Link::Policy`); otherwise the step says why it
//!   skipped, and at the year end it reminds about receivables unpaid for more than a year.

use chrono::Datelike;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::changed_rules::{RESERVE_WITHIN_DEBT, RESERVE_WITHOUT_DEBTOR};
use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::accounts::Chart;
use module_sdk_ledger::catalog::Names;
use module_sdk_ledger::closing::RunningTotal;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::core_catalogs::{IncomeItem, OrgKind, RECEIVABLE_ITEM, ReceivableItem};
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::words;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{Counterparty, Employee, ExpenseItem, Organization};
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::notice::{Notice, NoticeCatalog};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, acts_on, fixed_through};
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::year_frame::category;

use super::past_year::PastYearAmount;
use crate::documents::{assessed_amounts, latest_assessment};
use crate::domain::format::{money, period_title};
use crate::domain::receivables::{ReserveArticle, ReserveMove, reserve_moves};
use crate::model::policy::{
    ClosingPolicy, DOUBTFUL_METHOD_OPTION, DoubtfulDebts, DoubtfulMethod, ReviewPeriod,
};
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::settlements::aging::{Debtor, Receivable, aged_receivables};

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.doubtful_debts_reserve` (46).
    pub DoubtfulDebtsReserveStep = "closing.doubtful_debts_reserve"
);

/// Reserve account.
pub const RESERVE: &str = acc::DOUBTFUL_DEBTS_PROVISION.code();
/// Expense account of the reserve.
pub const EXPENSE: &str = acc::BAD_DEBTS.code();
/// Income account of the release of an excess reserve.
pub const RELEASE: &str = acc::OTHER_OPERATING_INCOME_ITEMS.code();
/// Expense item of the reserve (seeded by the module).
pub const EXPENSE_ITEM: &str = "doubtful_debts";
/// Income item of the release (seeded by the module).
pub const INCOME_ITEM: &str = "doubtful_debts_release";

pub struct DoubtfulDebtsReserve;

/// The warning about a quarter skipped because the policy says «на річну дату балансу», while the
/// organization has interim balance dates (`closing.doubtful_debts_year_period_without_right`): the
/// policy of an older base keeps a value that `policy.set` now rejects.
fn year_period_without_right() -> Diagnostic {
    Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsYearPeriodWithoutRight,
        "Резерв сумнівних боргів на квартальну дату балансу не обчислено: в обліковій політиці — «На річну дату балансу», а підприємство складає проміжний баланс"))
    .cause(crate::model::policy::PERIOD_YEAR_REFUSED)
    .link(Link::Policy {
        option: crate::model::policy::DOUBTFUL_PERIOD_OPTION.to_string(),
    })
}

/// The warning about a posted act of assessment while the policy creates no reserve: the act is not
/// passed over silently, so the warning names it and leads to the option of the policy.
fn act_without_method(act: &Document, total: Amount, method: Option<DoubtfulMethod>) -> Diagnostic {
    let chosen = match method {
        Some(DoubtfulMethod::None) => "обрано «Не створювати»",
        Some(DoubtfulMethod::Absolute | DoubtfulMethod::Aging) | None => "метод не обрано",
    };
    Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsActWithoutMethod,
        format!(
            "Проведено акт оцінки сумнівної дебіторської заборгованості № {} від {} на {}, але резерв не нараховано: в обліковій політиці {chosen}",
            act.number,
            module_sdk_ledger::kernel::format_date_ua(act.date),
            money(total)
        )))
    .cause("Резерв сумнівних боргів визначається методом облікової політики (НП(С)БО 10 п. 8); не створювати його мають право лише мікропідприємства й непідприємницькі товариства (НП(С)БО 25 розд. I п. 7)")
    .link(Link::Policy {
        option: DOUBTFUL_METHOD_OPTION.to_string(),
    })
}

/// Start of the reviewed period ending with `period`.
fn review_start(period: Period, review: ReviewPeriod) -> Date {
    match review {
        ReviewPeriod::Year => period.year_start().first_day(),
        ReviewPeriod::Quarter => period.quarter_start().first_day(),
    }
}

/// The debtor of a reserve on 38: a counterparty (the first analytics), an employee (the third)
/// or none (a reserve entered without a debtor).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Holder {
    None,
    Counterparty(Ref<Counterparty>),
    Employee(Ref<Employee>),
}

impl Holder {
    fn counterparty(self) -> Option<Ref<Counterparty>> {
        match self {
            Holder::Counterparty(c) => Some(c),
            Holder::Employee(_) | Holder::None => None,
        }
    }

    fn employee(self) -> Option<Ref<Employee>> {
        match self {
            Holder::Employee(e) => Some(e),
            Holder::Counterparty(_) | Holder::None => None,
        }
    }

    fn id(self) -> Option<Id> {
        match self {
            Holder::Counterparty(c) => Some(c.id()),
            Holder::Employee(e) => Some(e.id()),
            Holder::None => None,
        }
    }
}

/// A key of the reserve on 38: the debtor and the article.
type Key = (Holder, ReserveArticle);

/// The reserve of each debtor by article.
type ByHolder = BTreeMap<Holder, BTreeMap<ReserveArticle, Amount>>;

impl ClosingStep for DoubtfulDebtsReserve {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        DoubtfulDebtsReserveStep::CODE
    }

    fn label(&self) -> &str {
        "Резерв сумнівних боргів"
    }

    fn order(&self) -> u32 {
        46
    }

    fn posts_to(&self) -> &[&str] {
        &[EXPENSE, RELEASE, RESERVE]
    }

    fn running_total(&self, _period: Period) -> RunningTotal {
        // The reserve on the date less its balance.
        RunningTotal::OfBooks
    }

    fn scope(&self) -> StepScope {
        StepScope::QuarterEnd
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let date = period.last_day();
        let policy = ClosingPolicy::for_org(&read, org, date)?.doubtful_debts;
        if no_reserve_of_entrepreneur(&read, org, period, &policy)? {
            return Ok(StepOutcome::skipped());
        }
        if !policy.reviews(period) {
            return not_a_balance_date(&read, org, date);
        }
        let chart = read.chart()?;
        check_employee_analytics(&chart)?;

        let accounts = policy.account_codes();
        let review = Review {
            read: &read,
            org,
            date,
            from: review_start(period, policy.period),
            accounts: &accounts,
            policy: &policy,
            former: !acts_on(&read, org, &RESERVE_WITHOUT_DEBTOR, date)?,
            within_debt: acts_on(&read, org, &RESERVE_WITHIN_DEBT, date)?,
        };
        let mut out = StepOutcome::default();
        let required = match policy.reserving_method() {
            None | Some(DoubtfulMethod::None) => return review.without_method(period),
            Some(DoubtfulMethod::Absolute) => match review.assessed(&mut out)? {
                Some(required) => required,
                None => return Ok(out),
            },
            Some(DoubtfulMethod::Aging) => review.aged(&mut out)?,
        };

        let account = ReserveAccount::load(&read, &chart)?;
        let mut current = account.balances(org, period)?;
        if review.keeps_without_debtor()? {
            keep_without_debtor(&mut current, &mut out);
        }
        let need = account.by_holder(&required);
        let mut have = account.by_holder(&current);
        account.assign_without_debtor(&need, &mut have, review.former, &mut out);
        if !review.former {
            account.cover_overdrawn(&need, &mut have, &mut out);
        }
        let past = [
            review.past_year(period, reserve_without_debtor(&have))?,
            review.past_year_excess(period, &account, &have)?,
        ];
        let (created, released) = account.post_changes(&need, &have, &mut out)?;
        out.diagnostics
            .extend(past.into_iter().flatten().filter_map(|p| p.warning()));

        let total: Amount = required.values().copied().sum();
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::DoubtfulDebtsReserved,
            format!(
                "Резерв сумнівних боргів на кінець {}: {} (нараховано {}, зменшено {})",
                period_title(period).to_lowercase(),
                money(total),
                money(created),
                money(released)
            ),
        )));
        if out.movements.is_empty() {
            out.skipped = true;
        }
        Ok(out)
    }
}

/// The reserve without a debtor already on 38, of all the articles.
fn reserve_without_debtor(have: &ByHolder) -> Amount {
    ReserveArticle::ALL
        .into_iter()
        .map(|article| reserve_at(have, Holder::None, article))
        .sum()
}

/// A ФОП draws up no balance sheet (Закон № 996-XIV ст. 2 ч. 1), so nothing reminds him of a
/// reserve. One he chose himself, by the terms of non-payment or by a posted act, is still made.
fn no_reserve_of_entrepreneur(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    policy: &DoubtfulDebts,
) -> Result<bool> {
    let card = read.catalog_item_of(Organization::CODE, org)?;
    if OrgKind::of(&card)? != OrgKind::Fop
        || policy.reserving_method() == Some(DoubtfulMethod::Aging)
    {
        return Ok(false);
    }
    let from = review_start(period, policy.period);
    Ok(latest_assessment(read, org, from, period.last_day())?.is_none())
}

/// The step on a quarter that the policy does not review.
fn not_a_balance_date(read: &ReadCtx<'_>, org: &Id, date: Date) -> Result<StepOutcome> {
    let mut out = StepOutcome::skipped();
    let year = Year::of(date);
    // A value stored before `policy.set` refused it: never passed over silently.
    if !category::annual_balance_only(read, org, year)? {
        out.diagnostics.push(year_period_without_right());
    }
    Ok(out)
}

/// The reserve of an employee (an accountable person on 372) is kept on 38 by the employee, in the
/// third analytics of 38. A database of an older format epoch is rejected before it opens
/// (`store::FORMAT_EPOCH` 9), so a 38 without this analytics is a defect of the chart, not a state of
/// the data.
fn check_employee_analytics(chart: &Chart) -> Result<()> {
    let third = chart
        .get(RESERVE)
        .and_then(|a| a.subconto_index(Employee::CODE));
    if third != Some(2) {
        return Err(Error::internal(
            "рахунок 38 без третьої аналітики «Працівники»",
        ));
    }
    Ok(())
}

/// The review of the receivables on a balance date: gives the reserve that the policy requires.
struct Review<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    /// The balance date and the start of the reviewed period.
    date: Date,
    from: Date,
    /// The accounts of the policy.
    accounts: &'a [String],
    policy: &'a DoubtfulDebts,
    /// The month was closed by an earlier release ([`RESERVE_WITHOUT_DEBTOR`]): a receivable without
    /// a debtor stays out of the reserve.
    former: bool,
    /// The reserve by the act is not above the debt ([`RESERVE_WITHIN_DEBT`]).
    within_debt: bool,
}

impl Review<'_, '_> {
    /// Whether the accountant keeps the reserve without a debtor by hand: the policy covers
    /// receivables whose debtor 38 cannot name.
    fn keeps_without_debtor(&self) -> Result<bool> {
        Ok(covers_other_debtors(&self.read.chart()?, self.accounts))
    }

    /// The last day of the past year, when an earlier release closed that year without `rule` and
    /// this review is the first one after it.
    fn past_year_without(&self, rule: &ChangedRule, period: Period) -> Result<Option<Date>> {
        let end = dates::prev_day(period.year_start().first_day());
        let kept = fixed_through(self.read, self.org, rule)?;
        Ok(kept
            .filter(|day| *day >= end && self.from <= dates::next_day(*day) && self.date > *day)
            .map(|_| end))
    }

    /// The reserve above the debt that the past year closed by the former rule left on 38 (`have`):
    /// this review releases it to the income of the current year. The reserve made since then is no
    /// error of that year.
    fn past_year_excess(
        &self,
        period: Period,
        account: &ReserveAccount<'_, '_>,
        have: &ByHolder,
    ) -> Result<Option<PastYearAmount>> {
        let Some(end) = self.past_year_without(&RESERVE_WITHIN_DEBT, period)? else {
            return Ok(None);
        };
        // The policy of that day: another method made no reserve by an act.
        let policy = ClosingPolicy::for_org(self.read, self.org, end)?.doubtful_debts;
        if policy.reserving_method() != Some(DoubtfulMethod::Absolute) {
            return Ok(None);
        }
        let then = account.by_holder(&account.balances(self.org, Period::of(end))?);
        let left = have
            .iter()
            .filter_map(|(holder, reserve)| {
                let then = then.get(holder)?;
                Some((*holder, sum_of(reserve).min_of(sum_of(then))))
            })
            .collect();
        let excess = above_debts(&left, &debts_on(self.read, self.org, end)?);

        let year = end.year();
        Ok(Some(PastYearAmount {
            amount: excess,
            year,
            period,
            what: format!("резерв сумнівних боргів, більший за борг дебіторів на 31.12.{year}"),
            entry: "Дт 38 Кт 44",
            before_filing: format!(
                "відкрийте грудень {year} року, проведіть акт оцінки на суми, не більші за борг на 31.12.{year}, і закрийте місяці знову — резерв буде правильним у своєму році"
            ),
        }))
    }

    /// The reserve without a debtor that the past year closed by the former rule had to have on its
    /// last day (НП(С)БО 6 п. 4) and that is not on 38 yet (`have`). `None` on the later reviews:
    /// the first one after the update has recognized it.
    fn past_year(&self, period: Period, have: Amount) -> Result<Option<PastYearAmount>> {
        let Some(end) = self.past_year_without(&RESERVE_WITHOUT_DEBTOR, period)? else {
            return Ok(None);
        };

        // The policy of that day: what it did not require was no error.
        let policy = ClosingPolicy::for_org(self.read, self.org, end)?.doubtful_debts;
        if policy.reserving_method() != Some(DoubtfulMethod::Aging) {
            return Ok(None);
        }
        let accounts = policy.account_codes();
        let then = Review {
            read: self.read,
            org: self.org,
            date: end,
            from: end,
            accounts: &accounts,
            policy: &policy,
            former: false,
            within_debt: true,
        };
        let required: Amount = then
            .aged(&mut StepOutcome::default())?
            .iter()
            .filter(|((holder, _), _)| *holder == Holder::None)
            .map(|(_, v)| *v)
            .sum();

        let year = end.year();
        Ok(Some(PastYearAmount {
            amount: required - have,
            year,
            period,
            what: format!(
                "резерв сумнівних боргів на заборгованість без контрагента, якого облікова політика вимагала на 31.12.{year}"
            ),
            entry: "Дт 44 Кт 38",
            before_filing: format!(
                "відкрийте місяці до грудня {year} року, вкажіть контрагента цієї заборгованості й закрийте їх знову — резерв потрапить у свій рік"
            ),
        }))
    }

    /// The policy creates no reserve: nothing is posted, but a posted act and old receivables are
    /// never passed over silently.
    fn without_method(&self, period: Period) -> Result<StepOutcome> {
        let mut out = StepOutcome::default();
        if let Some(act) = latest_assessment(self.read, self.org, self.from, self.date)? {
            let total: Amount = assessed_amounts(&act)?.values().copied().sum();
            out.diagnostics
                .push(act_without_method(&act, total, self.policy.method));
        }
        if period.is_year_end() {
            out.diagnostics.extend(self.old_receivables()?);
        }

        if out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped_because(
                "Резерв сумнівних боргів обліковою політикою не передбачено: метод резерву не обрано або обрано «Не створювати»",
            ));
        }
        // A warning about a posted act is the result of the step, not a skip.
        out.skipped = !out
            .diagnostics
            .iter()
            .any(|d| d.code() == ClosingNotice::DoubtfulDebtsActWithoutMethod.code());
        Ok(out)
    }

    /// The warning about the receivables not paid within the horizon of the current receivables,
    /// counted from the balance date (НП(С)БО 10 п. 4: «протягом дванадцяти місяців з дати балансу»,
    /// counted in months, not 365 days).
    fn old_receivables(&self) -> Result<Option<Diagnostic>> {
        let months = keys::CURRENT_RECEIVABLE_MONTHS.on(self.read, self.date)?;
        let back = i32::try_from(months).map_err(|_| {
            Error::internal(format!("норма current_receivable_months: {months} місяців"))
        })?;
        let horizon = dates::add_months(self.date, -back);

        let old: Vec<_> = reserve_base(self.read, self.org, self.accounts, self.date)?
            .into_iter()
            .filter(|(r, _)| r.parts.iter().any(|p| p.since < horizon))
            .collect();
        if old.is_empty() {
            return Ok(None);
        }

        let total: Amount = old.iter().map(|(r, _)| r.balance).sum();
        Ok(Some(
            Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsNotConfigured,
                format!(
                    "Дебіторська заборгованість {} ({}) не погашена понад рік; резерв сумнівних боргів обліковою політикою не передбачено",
                    money(total),
                    words::counted(
                        old.len(),
                        ["дебітор", "дебітори", "дебіторів"]
                    )
                )))
            .cause("НП(С)БО 10 п. 7–8: поточна дебіторська заборгованість відображається за чистою реалізаційною вартістю, тобто за вирахуванням резерву сумнівних боргів"),
        ))
    }

    /// The part of the reserve on 38 that is above the debts on the balance date.
    fn reserve_above_debts(&self) -> Result<Amount> {
        let chart = self.read.chart()?;
        let account = ReserveAccount::load(self.read, &chart)?;
        let have = account
            .by_holder(&account.balances(self.org, Period::of(self.date))?)
            .iter()
            .map(|(holder, reserve)| (*holder, sum_of(reserve)))
            .collect();
        Ok(above_debts(
            &have,
            &debts_on(self.read, self.org, self.date)?,
        ))
    }

    /// The method of the absolute sum: the reserve of the latest posted act of the reviewed period.
    /// `None` when there is none: the step is skipped with a warning.
    fn assessed(&self, out: &mut StepOutcome) -> Result<Option<BTreeMap<Key, Amount>>> {
        let Some(act) = latest_assessment(self.read, self.org, self.from, self.date)? else {
            let mut text = format!(
                "Резерв сумнівних боргів на {} не переглянуто: немає проведеного акта оцінки сумнівної дебіторської заборгованості з {}",
                module_sdk_ledger::kernel::format_date_ua(self.date),
                module_sdk_ledger::kernel::format_date_ua(self.from)
            );
            let above = self.reserve_above_debts()?;
            if above.is_positive() {
                text.push_str(&format!(
                    ". Резерв більший за борг дебіторів на {}: проведіть акт на суми, не більші за борг, і закрийте місяць знову",
                    money(above)
                ));
            }
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsAssessmentMissing, text))
                .cause("Облікова політика встановлює метод абсолютної суми сумнівної заборгованості (НП(С)БО 10 п. 8): суму оцінює комісія за кожним дебітором"),
            );
            out.skipped = true;
            return Ok(None);
        };

        let mut required = assessed_amounts(&act)?;
        let limited = if self.within_debt {
            within_debts(&mut required, &debts_on(self.read, self.org, self.date)?)
        } else {
            Vec::new()
        };

        let names = self.read.names();
        let mut text = format!(
            "Резерв визначено за актом оцінки сумнівної заборгованості № {} від {}",
            act.number,
            module_sdk_ledger::kernel::format_date_ua(act.date)
        );
        for l in limited {
            let debtor = l.debtor.id().to_string();
            text.push_str(&format!(
                ". {}: в акті {}, а борг на {} — {}, тож резерв — у межах боргу",
                names.opt(Some(&debtor)),
                money(l.assessed),
                module_sdk_ledger::kernel::format_date_ua(self.date),
                money(l.debt)
            ));
        }
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ClosingNotice::DoubtfulDebtsAssessment,
            text,
        )));
        Ok(Some(
            required
                .into_iter()
                .map(|((cp, article), v)| ((Holder::Counterparty(cp), article), v))
                .collect(),
        ))
    }

    /// The method of the coefficient of doubtfulness by the term of non-payment.
    fn aged(&self, out: &mut StepOutcome) -> Result<BTreeMap<Key, Amount>> {
        let mut required: BTreeMap<Key, Amount> = BTreeMap::new();
        // The doubtful part of the debtors that the reserve cannot name, by name.
        let mut others: BTreeMap<String, Amount> = BTreeMap::new();
        // The doubtful part of the receivables without a debtor (blank analytics), by account.
        let mut without: BTreeMap<String, Amount> = BTreeMap::new();

        let names = self.read.names();
        let terms = Terms::load(self.read, self.org, self.date)?;
        let without_rule = if self.former {
            WithoutDebtor::Former
        } else if self.keeps_without_debtor()? {
            WithoutDebtor::ByHand
        } else {
            WithoutDebtor::Reserved
        };
        // The opening debts whose dates nobody entered, by the name of the debtor.
        let mut undated: BTreeMap<String, Amount> = BTreeMap::new();
        for (r, article) in reserve_base(self.read, self.org, self.accounts, self.date)? {
            let reserve = self.reserve_of(&r, &terms);
            let unknown: Amount = r.parts.iter().filter(|p| p.undated).map(|p| p.amount).sum();
            if matches!(r.debtor, Debtor::Counterparty(_)) && unknown.is_positive() {
                *undated.entry(debtor_name(&names, &r)).or_default() += unknown;
            }
            match &r.debtor {
                Debtor::Counterparty(cp) => {
                    *required
                        .entry((Holder::Counterparty(*cp), article))
                        .or_default() += reserve;
                }
                // The reserve of an accountable person is recorded under the employee.
                Debtor::Employee(e) => {
                    *required.entry((Holder::Employee(*e), article)).or_default() += reserve;
                }
                // Another kind of analytics: 38 has no place for that debtor.
                Debtor::Other { .. } => {
                    *others.entry(debtor_name(&names, &r)).or_default() += reserve;
                }
                // A receivable without its debtor (the analytics left blank) is in the base like
                // the rest of its group; the warning names it.
                Debtor::None => {
                    *without.entry(r.account.clone()).or_default() += reserve;
                    if without_rule == WithoutDebtor::Reserved {
                        *required.entry((Holder::None, article)).or_default() += reserve;
                    }
                }
            }
        }

        others.retain(|_, v| v.is_positive());
        if !others.is_empty() {
            out.diagnostics.push(not_counterparty(&others));
        }
        without.retain(|_, v| v.is_positive());
        if !without.is_empty() {
            out.diagnostics.push(without_debtor(&without, without_rule));
        }
        if !undated.is_empty() {
            out.diagnostics.push(undated_debts(&undated, terms.opened));
        }
        required.retain(|_, v| !v.is_zero());
        Ok(required)
    }

    /// The doubtful part of a receivable. Each part takes the coefficient of its group, and the sum
    /// of a debtor is rounded to the kopeck once (НП(С)БО 10 п. 8).
    fn reserve_of(&self, r: &Receivable, terms: &Terms) -> Amount {
        let employee = match r.debtor {
            Debtor::Employee(e) => Some(e.id()),
            Debtor::Counterparty(_) | Debtor::Other { .. } | Debtor::None => None,
        };
        let reserve: Exact = r
            .parts
            .iter()
            .map(|p| {
                let days = match employee {
                    Some(e) => overdue_days(
                        p.since,
                        self.date,
                        terms.opened,
                        terms.deadlines.get(&(e, p.since)).copied(),
                    ),
                    None => p.days,
                };
                p.amount.exact() * self.policy.rate_for(days)
            })
            .sum();
        reserve.round(Rounding::Kopeck)
    }
}

fn sum_of(by_article: &BTreeMap<ReserveArticle, Amount>) -> Amount {
    by_article.values().copied().sum()
}

/// The part of the reserves that is above the debts of their counterparties.
fn above_debts(reserves: &BTreeMap<Holder, Amount>, debts: &Debts) -> Amount {
    reserves
        .iter()
        .filter_map(|(holder, reserve)| {
            // The whole reserve of a counterparty that owes nothing is above its debts.
            let above = match debts.get(&holder.counterparty()?) {
                Some(debt) => (*reserve - sum_of(debt)).max_of(Amount::ZERO),
                None => (*reserve).max_of(Amount::ZERO),
            };
            Some(above)
        })
        .sum()
}

/// The debts of the counterparties by article.
type Debts = BTreeMap<Ref<Counterparty>, BTreeMap<ReserveArticle, Amount>>;

/// The receivables of the counterparties on `date` that an act may assess: all of 34, 36 and 37,
/// whatever accounts the policy names.
fn debts_on(read: &ReadCtx<'_>, org: &Id, date: Date) -> Result<Debts> {
    let accounts = [
        acc::SHORT_TERM_BILLS_RECEIVED.code(),
        acc::CUSTOMERS.code(),
        acc::OTHER_DEBTORS_GROUP.code(),
    ]
    .map(str::to_string);
    let mut out = Debts::new();
    for (r, article) in reserve_base(read, org, &accounts, date)? {
        if let Debtor::Counterparty(cp) = r.debtor {
            *out.entry(cp).or_default().entry(article).or_default() += r.balance;
        }
    }
    Ok(out)
}

/// A debtor whose debt is below the sum of the act.
struct Limited {
    debtor: Ref<Counterparty>,
    assessed: Amount,
    debt: Amount,
}

/// Limits the sums of the act to the debts. A sum above the debt of its article goes to the other
/// debts of the debtor (a trade debt turned into a claim is still the assessed debt), and what is
/// above all of them is dropped.
fn within_debts(
    required: &mut BTreeMap<(Ref<Counterparty>, ReserveArticle), Amount>,
    debts: &Debts,
) -> Vec<Limited> {
    let mut limited = Vec::new();
    let debtors: BTreeSet<Ref<Counterparty>> = required.keys().map(|(cp, _)| *cp).collect();
    for debtor in debtors {
        // An article without a debt has nothing to reserve.
        let debt = |article| match debts.get(&debtor).and_then(|d| d.get(&article)) {
            Some(debt) => *debt,
            None => Amount::ZERO,
        };
        let mut assessed = Amount::ZERO;
        let mut above = Amount::ZERO;
        for article in ReserveArticle::ALL {
            if let Some(sum) = required.get_mut(&(debtor, article)) {
                assessed += *sum;
                let kept = (*sum).min_of(debt(article));
                above += *sum - kept;
                *sum = kept;
            }
        }
        for article in ReserveArticle::ALL {
            let sum = required.entry((debtor, article)).or_default();
            let moved = above.min_of(debt(article) - *sum);
            *sum += moved;
            above -= moved;
        }
        if above.is_positive() {
            limited.push(Limited {
                debtor,
                assessed,
                debt: assessed - above,
            });
        }
    }
    required.retain(|_, v| !v.is_zero());
    limited
}

/// What the terms of the accountable sums count from.
struct Terms {
    /// The date of the opening balances.
    opened: Option<Date>,
    /// The deadlines of the advance reports (from the money module).
    deadlines: BTreeMap<(Id, Date), Date>,
}

impl Terms {
    fn load(read: &ReadCtx<'_>, org: &Id, date: Date) -> Result<Terms> {
        Ok(Terms {
            opened: opening_date(read, org, date)?,
            deadlines: report_deadlines(read, org, date)?,
        })
    }
}

/// While the policy covers debtors that 38 cannot name (a sub-account of the user with another
/// analytics), the reserve without a debtor is the accountant's reserve for them (the step does not
/// reserve them) and stays unchanged. Otherwise the step keeps it for the receivables without a
/// debtor, moves the rest to the debtors it reserves ([`ReserveAccount::assign_without_debtor`]) and
/// releases what is left.
fn keep_without_debtor(current: &mut BTreeMap<Key, Amount>, out: &mut StepOutcome) {
    let without: Amount = current
        .iter()
        .filter(|((holder, _), _)| *holder == Holder::None)
        .map(|(_, v)| *v)
        .sum();
    current.retain(|(holder, _), _| *holder != Holder::None);
    if without.is_zero() {
        return;
    }

    out.diagnostics.push(
            Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsKeptWithoutDebtor,
                format!(
                    "Резерв сумнівних боргів без контрагента {} (рахунок 38) крок не змінює",
                    money(without)
                )))
            .cause("Облікова політика називає рахунки резерву, дебітор яких не контрагент (рахунок 372 — працівник): резерв на таку заборгованість бухгалтер нараховує й зменшує ручною операцією без контрагента"),
    );
}

/// Account 38 of the organization: its articles, its balances and its entries.
struct ReserveAccount<'a, 'c> {
    read: &'a ReadCtx<'c>,
    names: Names<'a>,
    /// 38 keeps the article when the chart of the database has it (the second analytics); a
    /// database whose 38 had entries before the article was added keeps one article for all.
    by_article: bool,
    items: BTreeMap<ReserveArticle, Ref<ReceivableItem>>,
}

impl<'a, 'c> ReserveAccount<'a, 'c> {
    fn load(read: &'a ReadCtx<'c>, chart: &Chart) -> Result<Self> {
        let by_article = chart
            .get(RESERVE)
            .is_some_and(|a| a.subconto_index(RECEIVABLE_ITEM) == Some(1));
        let mut items = BTreeMap::new();
        if by_article {
            for article in ReserveArticle::ALL {
                if let Some(i) = read.catalog_by_code(RECEIVABLE_ITEM, article.code())? {
                    items.insert(article, Ref::new(i.id));
                }
            }
        }

        Ok(ReserveAccount {
            read,
            names: read.names(),
            by_article,
            items,
        })
    }

    /// The article under which 38 keeps the reserve.
    fn kept(&self, article: ReserveArticle) -> ReserveArticle {
        if self.by_article {
            article
        } else {
            ReserveArticle::Trade
        }
    }

    fn item(&self, article: ReserveArticle) -> Option<Ref<ReceivableItem>> {
        self.items.get(&article).copied()
    }

    /// The article of a stored analytics of 38.
    fn article_of(&self, id: Option<&str>) -> Result<ReserveArticle> {
        let id = module_sdk_ledger::stored_id(
            id,
            "аналітика «Стаття дебіторської заборгованості» рахунку 38",
        )?;
        Ok(id
            .and_then(|id| self.items.iter().find(|(_, r)| r.id() == id))
            .map(|(article, _)| *article)
            // saturate: blank: shown in the line of `trade` by every edition
            .unwrap_or(ReserveArticle::Trade))
    }

    /// The reserve already on 38 by debtor and article (credit balance).
    fn balances(&self, org: &Id, period: Period) -> Result<BTreeMap<Key, Amount>> {
        let mut current: BTreeMap<Key, Amount> = BTreeMap::new();
        if self.read.account(RESERVE)?.is_none() {
            return Ok(current);
        }

        let query = AccountQuery::new(RESERVE).by_subconto(3);
        for row in self.read.account_balance(org, &query, end_of(period))? {
            let [counterparty, article, employee] = &row.sub;
            let holder = match (
                debtor(employee.as_deref())?,
                debtor(counterparty.as_deref())?,
            ) {
                (Some(e), _) => Holder::Employee(Ref::new(e.id())),
                (None, Some(cp)) => Holder::Counterparty(cp),
                (None, None) => Holder::None,
            };
            let article = self.kept(self.article_of(article.as_deref())?);
            *current.entry((holder, article)).or_default() -= row.net();
        }
        Ok(current)
    }

    fn by_holder(&self, amounts: &BTreeMap<Key, Amount>) -> ByHolder {
        let mut out = ByHolder::new();
        for ((holder, article), v) in amounts {
            *out.entry(*holder)
                .or_default()
                .entry(self.kept(*article))
                .or_default() += *v;
        }
        out
    }

    /// The reserve without a debtor above its own need (the receivable got its debtor, was settled,
    /// or the accountant reserved the group with one sum) first moves to the debtors of the same
    /// article whose reserve falls short: Дт 38 [—] Кт 38 [дебітор]. НП(С)БО 10 п. 8 sets the
    /// balance of the reserve, so the part already there is neither released to income nor charged
    /// again. By the `former` rule only the employees took it.
    fn assign_without_debtor(
        &self,
        need: &ByHolder,
        have: &mut ByHolder,
        former: bool,
        out: &mut StepOutcome,
    ) {
        let short: Vec<Holder> = need
            .keys()
            .copied()
            .filter(|h| h.employee().is_some() || (!former && *h != Holder::None))
            .collect();
        for holder in short {
            for article in ReserveArticle::ALL {
                let lack = reserve_at(need, holder, article) - reserve_at(have, holder, article);
                self.pass(need, have, (Holder::None, holder), (article, lack), out);
            }
        }
    }

    /// A bad debt is written off within the reserve of its whole article (the method of the
    /// coefficient of doubtfulness, НП(С)БО 10 п. 9, 11), so the reserve of its debtor may be
    /// overdrawn. The reserve that the other debtors of the article no longer need covers it first;
    /// the rest is a new expense.
    fn cover_overdrawn(&self, need: &ByHolder, have: &mut ByHolder, out: &mut StepOutcome) {
        let holders: Vec<Holder> = have.keys().copied().collect();
        for to in &holders {
            for from in holders.iter().filter(|h| *h != to) {
                for article in ReserveArticle::ALL {
                    let lack = -reserve_at(have, *to, article);
                    self.pass(need, have, (*from, *to), (article, lack), out);
                }
            }
        }
    }

    /// Moves the reserve of an article that `from` does not need to `to`, up to `lack`.
    fn pass(
        &self,
        need: &ByHolder,
        have: &mut ByHolder,
        (from, to): (Holder, Holder),
        (article, lack): (ReserveArticle, Amount),
        out: &mut StepOutcome,
    ) {
        let spare = reserve_at(have, from, article) - reserve_at(need, from, article);
        let take = lack.min_of(spare);
        if !take.is_positive() {
            return;
        }
        let side = |h: Holder| {
            acc::DOUBTFUL_DEBTS_PROVISION.with((h.counterparty(), self.item(article), h.employee()))
        };
        let content = match from {
            Holder::None if to.employee().is_some() => format!(
                "Резерв сумнівних боргів без дебітора — за працівником: {}",
                self.who(to)
            ),
            Holder::None => format!(
                "Резерв сумнівних боргів без дебітора — за дебітором: {}",
                self.who(to)
            ),
            Holder::Counterparty(_) | Holder::Employee(_) => format!(
                "Резерв сумнівних боргів: {} замість {}",
                self.who(to),
                self.who(from)
            ),
        };
        out.movements
            .entry(acc::entry(side(from), side(to), take).content(content));
        for (holder, change) in [(from, -take), (to, take)] {
            *have.entry(holder).or_default().entry(article).or_default() += change;
        }
    }

    /// The name of the debtor in the content of an entry.
    fn who(&self, holder: Holder) -> String {
        match holder.id() {
            Some(id) => self.names.get(&id.to_string()).to_string(),
            None => "заборгованість без дебітора".to_string(),
        }
    }

    /// The entries that bring the reserve of each debtor to the required one. Returns the amounts
    /// created and released.
    fn post_changes(
        &self,
        need: &ByHolder,
        have: &ByHolder,
        out: &mut StepOutcome,
    ) -> Result<(Amount, Amount)> {
        let holders: BTreeSet<Holder> = need.keys().chain(have.keys()).copied().collect();
        let (expense, income) = (expense_item(self.read)?, income_item(self.read)?);
        let empty = BTreeMap::new();
        let (mut created, mut released) = (Amount::ZERO, Amount::ZERO);

        for holder in holders {
            let who = self.who(holder);
            let reserve = |article: ReserveArticle| {
                acc::DOUBTFUL_DEBTS_PROVISION.with((
                    holder.counterparty(),
                    self.item(article),
                    holder.employee(),
                ))
            };
            let moves = reserve_moves(
                // saturate: nothing needed for the debtor — no reserve
                need.get(&holder).unwrap_or(&empty),
                // saturate: nothing kept for the debtor means no reserve yet
                have.get(&holder).unwrap_or(&empty),
            );
            for m in moves {
                let entry = match m {
                    ReserveMove::Create(article, amount) => {
                        created += amount;
                        acc::entry(acc::BAD_DEBTS.with(expense), reserve(article), amount)
                            .content(format!("Нарахування резерву сумнівних боргів: {who}"))
                    }
                    ReserveMove::Release(article, amount) => {
                        released += amount;
                        let release = acc::OTHER_OPERATING_INCOME_ITEMS.with(income);
                        acc::entry(reserve(article), release, amount)
                            .content(format!("Зменшення резерву сумнівних боргів: {who}"))
                    }
                    ReserveMove::Reclass { from, to, amount } => {
                        acc::entry(reserve(from), reserve(to), amount).content(format!(
                            "Резерв сумнівних боргів за статтею «{}» замість «{}»: {who}",
                            to.label(),
                            from.label()
                        ))
                    }
                };
                out.movements.entry(entry);
            }
        }

        Ok((created, released))
    }
}

/// The expense item of the reserve (seeded by the module).
fn expense_item(read: &ReadCtx<'_>) -> Result<Option<Ref<ExpenseItem>>> {
    Ok(read
        .catalog_by_code(ExpenseItem::CODE, EXPENSE_ITEM)?
        .map(|i| Ref::new(i.id)))
}

/// The income item of the release (seeded by the module).
fn income_item(read: &ReadCtx<'_>) -> Result<Option<Ref<IncomeItem>>> {
    Ok(read
        .catalog_by_code(IncomeItem::CODE, INCOME_ITEM)?
        .map(|i| Ref::new(i.id)))
}

/// The aged receivables of the accounts of the policy that are a base of the reserve, with their
/// article. A group (37) gives its sub-accounts; 371 (advances paid, not a financial asset, НП(С)БО
/// 10 п. 7) is left out.
pub(crate) fn reserve_base(
    read: &ReadCtx<'_>,
    org: &Id,
    accounts: &[String],
    date: Date,
) -> Result<Vec<(Receivable, ReserveArticle)>> {
    // The budget money owed to the employer through a body of the Pension Fund (the Chornobyl
    // leave, Дт 377 [орган ПФУ] Кт 718) arises from the law (ст. 63 Закону № 796-XII), not from a
    // contract, so it is not a financial asset, like 378 (НП(С)БО 10 п. 7, НП(С)БО 13 п. 4).
    let pfu = read.catalog_by_code("counterparty", "pfu")?.map(|c| c.id);
    Ok(aged_receivables(read, org, accounts, date)?
        .into_iter()
        .filter(|r| {
            !(r.account
                .starts_with(module_sdk_ledger::acc::OTHER_DEBTORS.code())
                && matches!(&r.debtor, Debtor::Counterparty(cp) if Some(cp.id()) == pfu))
        })
        .filter_map(|r| {
            let article = ReserveArticle::of(&r.account).ok()?;
            Some((r, article))
        })
        .collect())
}

/// Whether the accounts of the policy cover receivables whose debtor 38 cannot name: neither a
/// counterparty nor an employee (a sub-account of the user with another analytics or none). The
/// step does not reserve them, so the accountant does, without a debtor.
fn covers_other_debtors(chart: &Chart, accounts: &[String]) -> bool {
    accounts.iter().any(|a| {
        chart.leaves(a).iter().any(|leaf| {
            ReserveArticle::of(&leaf.code).is_ok()
                && !matches!(
                    leaf.subconto.first().map(String::as_str),
                    Some(Counterparty::CODE | Employee::CODE)
                )
        })
    })
}

/// The name of the debtor of a receivable, with its account.
fn debtor_name(names: &Names<'_>, r: &Receivable) -> String {
    let id = r.debtor.id().map(|i| i.to_string());
    format!("{} (рахунок {})", names.opt(id.as_deref()), r.account)
}

/// The warning about the receivables of debtors that the reserve cannot name: a sub-account of the
/// user whose analytics is neither a counterparty nor an employee. The step tells the accountant
/// how to reserve them by hand, and it keeps such a reserve without a debtor.
fn not_counterparty(others: &BTreeMap<String, Amount>) -> Diagnostic {
    let total: Amount = others.values().copied().sum();
    let list = others
        .iter()
        .map(|(who, a)| format!("{who} — {}", money(*a)))
        .collect::<Vec<_>>()
        .join("; ");
    Diagnostic::from(Notice::new(ClosingNotice::DoubtfulDebtsNotCounterparty,
        format!(
            "Сумнівну частину заборгованості дебіторів, які не є контрагентами, {} до резерву сумнівних боргів не включено: {list}",
            money(total)
        )))
    .cause("Рахунок 38 ведеться за контрагентами й працівниками, а дебітора цих рахунків названо іншою аналітикою: резерв на таку заборгованість (НП(С)БО 10 п. 7–8) крок не нараховує. Нарахуйте його ручною операцією Дт 944 Кт 38 без контрагента — крок такий резерв не змінює")
}

/// The warning about the opening debts whose dates nobody entered: the reserve counts them from the
/// day of the balances, `opened`, so they may be older, and the reserve larger.
fn undated_debts(debts: &BTreeMap<String, Amount>, opened: Option<Date>) -> Diagnostic {
    let total: Amount = debts.values().copied().sum();
    let list = debts
        .iter()
        .map(|(who, a)| format!("{who} — {}", money(*a)))
        .collect::<Vec<_>>()
        .join("; ");
    let since = match opened {
        Some(day) => format!(
            "дати залишків {}",
            module_sdk_ledger::kernel::format_date_ua(day)
        ),
        None => "дати залишків".to_string(),
    };
    Diagnostic::from(Notice::new(
        ClosingNotice::DoubtfulDebtsUndated,
        format!(
            "Строк непогашення боргів із вступних залишків {} пораховано від {since}, бо дати боргу не вказано: {list}",
            money(total)
        ),
    ))
    .cause("Борг виник не пізніше за дату залишків, тож насправді він може бути старшим, а резерв (НП(С)БО 10 п. 8, 9) — більшим. Вкажіть «Дату виникнення» в рядку «Розрахунки з контрагентами» документа «Введення залишків»")
}

/// What the step does with the receivables without a debtor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WithoutDebtor {
    /// Reserves them by the article, without a debtor.
    Reserved,
    /// The policy covers debtors that 38 cannot name, and the accountant keeps the whole reserve
    /// without a debtor ([`keep_without_debtor`]).
    ByHand,
    /// Leaves them out: the month keeps the rule of the release that closed it
    /// ([`RESERVE_WITHOUT_DEBTOR`]).
    Former,
}

/// The warning about the receivables without a debtor: entries whose analytics was left blank (it
/// is optional on 34 «Короткострокові векселі одержані»). The coefficient of doubtfulness applies
/// to the whole balance of a group (НП(С)БО 10 п. 8, 9 name no debtor for it; only the absolute sum
/// rests on «аналізу платоспроможності окремих дебіторів»), so such a receivable is in the base of
/// the reserve, and 38 keeps its reserve by the article without a debtor. The blank analytics is
/// still a defect of the data, so the step names it, with what it did ([`WithoutDebtor`]).
fn without_debtor(by_account: &BTreeMap<String, Amount>, rule: WithoutDebtor) -> Diagnostic {
    let total: Amount = by_account.values().copied().sum();
    let list = by_account
        .iter()
        .map(|(account, a)| format!("рахунок {account} — {}", money(*a)))
        .collect::<Vec<_>>()
        .join("; ");
    let left_out = format!(
        "Сумнівну частину заборгованості без дебітора {} до резерву сумнівних боргів не включено: {list}",
        money(total)
    );
    let (message, cause) = match rule {
        WithoutDebtor::ByHand => (
            left_out,
            "У проводках на ці рахунки дебітора не заповнено, а облікова політика називає ще й рахунки, дебітор яких не контрагент і не працівник: резерв без контрагента на рахунку 38 веде бухгалтер. Нарахуйте його ручною операцією Дт 944 Кт 38 без контрагента (НП(С)БО 10 п. 8, 9)",
        ),
        WithoutDebtor::Former => (
            left_out,
            "У проводках на ці рахунки дебітора не заповнено. Місяць закрито попередньою версією програми, яка таку заборгованість до резерву не включала: закритий місяць її зберігає. Резерв на цю заборгованість (НП(С)БО 10 п. 8, 9) крок нарахує на першу дату балансу після відкритого місяця",
        ),
        WithoutDebtor::Reserved => (
            format!(
                "Резерв сумнівних боргів на заборгованість без дебітора {} нараховано без контрагента: {list}",
                money(total)
            ),
            "У проводках на ці рахунки контрагента не заповнено (на рахунку 34 «Короткострокові векселі одержані» він необов'язковий). За методом коефіцієнта сумнівності резерв визначають на всю заборгованість групи за строком непогашення (НП(С)БО 10 п. 8, 9), тому резерв нараховано на рахунку 38 без контрагента, зі статтею заборгованості. Заповніть контрагента в документі, яким записано цю заборгованість (для залишків — у документі «Введення залишків»), проведіть його й перезакрийте місяць: резерв перейде на контрагента без доходу й витрат. Не переносьте заборгованість на контрагента проводкою за тим самим рахунком: строк непогашення почнеться з дати такої проводки. Без контрагента таку заборгованість не списати документом «Списання безнадійної дебіторської заборгованості»",
        ),
    };
    Diagnostic::from(Notice::new(
        ClosingNotice::DoubtfulDebtsWithoutDebtor,
        message,
    ))
    .cause(cause)
}

/// The date of the opening balances of the organization (the first posted «Введення залишків»): the
/// overdue term of an accountable sum entered with the balances counts from that day («для вступних
/// залишків — від дати введення»).
fn opening_date(read: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Option<Date>> {
    Ok(
        crate::documents::common::posted(read, org, "opening_balance", to)?
            .iter()
            .map(|d| d.date)
            .min(),
    )
}

/// The deadlines of the advance reports of `org` by employee and day of issue (the port
/// `module_sdk_ledger::ports::AccountableDeadlines` of the money module; empty without it). For
/// advances issued on the same day, the latest deadline counts.
fn report_deadlines(read: &ReadCtx<'_>, org: &Id, to: Date) -> Result<BTreeMap<(Id, Date), Date>> {
    let mut out: BTreeMap<(Id, Date), Date> = BTreeMap::new();
    if let Some(port) = read.port::<dyn module_sdk_ledger::ports::AccountableDeadlines>() {
        for d in port.deadlines(read, org, to)? {
            let e = out.entry((d.employee, d.issued)).or_insert(d.deadline);
            *e = (*e).max(d.deadline);
        }
    }
    Ok(out)
}

/// The days that an accountable sum issued on `since` is overdue on `date` (the accepted method).
/// They count from the day after the term of the advance report, the `deadline` of the money module
/// (ПКУ пп. 170.9.3, 170.9.4 в ред. Закону № 2888-IX, з 01.04.2023: «до закінчення місяця,
/// наступного за місяцем, у якому платник податку завершує таке відрядження / виконання окремої
/// цивільно-правової дії»; the end of a trip is the one in the report that covers the advance, and
/// the end of an action is the 2nd working day of the cash for the economic needs; before
/// 01.04.2023 the term counts banking days, пп. 170.9.2). For a sum entered with the opening
/// balances, they count from the date of the balances. Without a deadline (no money module, or a
/// debit that is not an advance of the register), the term is the end of the month after the month
/// of the issue.
fn overdue_days(since: Date, date: Date, opened: Option<Date>, deadline: Option<Date>) -> i64 {
    let from = if opened == Some(since) {
        since
    } else {
        deadline.unwrap_or_else(|| Period::of(since).next().last_day())
    };
    (date - from).num_days().max(0)
}

/// The reserve of a debtor and an article.
fn reserve_at(m: &ByHolder, holder: Holder, article: ReserveArticle) -> Amount {
    let reserve = m
        .get(&holder)
        .and_then(|by_article| by_article.get(&article));
    match reserve {
        Some(reserve) => *reserve,
        None => Amount::ZERO,
    }
}

/// The debtor of a stored subconto (`None` if blank). A text that is not an id means a damaged
/// database and gives an error that names it ([`module_sdk_ledger::stored_id`]).
fn debtor(id: Option<&str>) -> Result<Option<Ref<Counterparty>>> {
    Ok(module_sdk_ledger::stored_id(id, "аналітика «Дебітор» рахунку 38")?.map(Ref::new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewed_period_starts_with_the_quarter_or_the_year() {
        let p = |s: &str| -> Period { s.parse().unwrap() };
        let d = |s: &str| module_sdk_ledger::kernel::parse_date(s).unwrap();
        assert_eq!(
            review_start(p("2026-06"), ReviewPeriod::Quarter),
            d("2026-04-01")
        );
        assert_eq!(
            review_start(p("2026-12"), ReviewPeriod::Year),
            d("2026-01-01")
        );
        assert_eq!(
            review_start(p("2026-03"), ReviewPeriod::Quarter),
            d("2026-01-01")
        );
    }
}
