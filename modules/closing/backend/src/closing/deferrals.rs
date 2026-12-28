//! `closing.deferrals` (21): «Списання витрат і визнання доходів майбутніх періодів». The monthly
//! share of a deferred expense, Дт 23, 91–94 Кт 39, and of a deferred income, Дт 69 Кт 70, 71, 73,
//! 74, by the schedule of its card «Об'єкт розподілу в часі»
//! ([`module_sdk_ledger::deferrals::WriteOffSchedule`]).
//!
//! НП(С)БО 16 п. 7, 8: an expense is recognized in the period of the income it serves, and an asset
//! that gives benefits during several periods is spread between them systematically; НП(С)БО 15
//! п. 12: the income of a service of an indefinite number of acts accrues evenly over its period.
//!
//! The share brings the balance of the object to the one due at the end of the month
//! ([`Due::at`]), so the balance of 39 or 69 follows the schedule whatever was posted by hand:
//! * an amount posted in a month or before it covers the whole schedule: when it comes after the
//!   start, its first share catches up with the months that passed;
//! * an opening balance is what is left, and it covers the months still ahead;
//! * a return of a part of the payment reduces the shares of the months still ahead;
//! * a share already written off by hand is not written off again.
//!
//! It runs before the overhead (40) and the cost of services (42), which take the shares on 91 and
//! 23, and before the closing of the income and expenses (70). A card without the account of the
//! write-off is left to the accountant, with a warning when its share is due; a card without a
//! schedule, with a warning while its object has a balance.

use chrono::Datelike;
use std::collections::BTreeMap;

use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::acc::{self, AnyAccount};
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::closing::RunningTotal;
use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::closing::{Link, StepKind};
use module_sdk_ledger::deferrals::{DEFERRAL, DeferralData, WriteOffSchedule};
use module_sdk_ledger::gl::{CarriedSide, CorrQuery, SideBalanceRow, split_by_rows};
use module_sdk_ledger::kernel::{Exact, Rounding, dates};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use super::past_year::PastYearAmount;
use crate::domain::format::{money, period_title};
use crate::model::changed_rules::DEFERRALS_BY_SCHEDULE;
use crate::queries::services_cost::beginning;

pub struct Deferrals;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.deferrals` (21).
    pub DeferralsStep = "closing.deferrals"
);

/// The accounts the step posts to: 39 and 69 with the accounts of the expenses and the income.
const POSTS_TO: &[&str] = &[
    acc::PREPAID_EXPENSES.code(),
    acc::DEFERRED_INCOME.code(),
    acc::PRODUCTION.code(),
    acc::OVERHEADS.code(),
    acc::ADMINISTRATIVE_EXPENSES.code(),
    acc::SELLING_EXPENSES.code(),
    acc::OTHER_OPERATING_EXPENSES.code(),
    acc::SALES_REVENUE.code(),
    acc::OTHER_OPERATING_INCOME.code(),
    acc::OTHER_FINANCIAL_INCOME.code(),
    acc::OTHER_INCOME.code(),
];

/// The two accounts of the deferrals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deferred {
    /// 39 «Витрати майбутніх періодів».
    Expense,
    /// 69 «Доходи майбутніх періодів».
    Income,
}

impl Deferred {
    fn account(self) -> AnyAccount {
        match self {
            Deferred::Expense => acc::PREPAID_EXPENSES.any(),
            Deferred::Income => acc::DEFERRED_INCOME.any(),
        }
    }

    /// The position of the object in the analytics of the account.
    fn position(self) -> usize {
        match self {
            Deferred::Expense => 1,
            Deferred::Income => 0,
        }
    }

    /// The amount on the side of the account that grows it.
    fn grown(self, debit: Amount, credit: Amount) -> (Amount, Amount) {
        match self {
            Deferred::Expense => (debit, credit),
            Deferred::Income => (credit, debit),
        }
    }

    /// Whether `account` is one the shares go to.
    fn recognizes_on(self, account: &str) -> bool {
        let classes: &[&str] = match self {
            Deferred::Expense => &["23", "8", "9"],
            Deferred::Income => &["7"],
        };
        classes.iter().any(|c| account.starts_with(c))
    }

    /// Whether an entry with `account` writes off a share: the accounts of the shares, and 44 when
    /// the share of a past year is corrected (НП(С)БО 6 п. 4). Any other entry returns a part of
    /// the payment.
    fn writes_off_to(self, account: &str) -> bool {
        self.recognizes_on(account) || account.starts_with(acc::RETAINED_EARNINGS.code())
    }

    fn content(self, name: &str, period: Period) -> String {
        match self {
            Deferred::Expense => format!(
                "Списання витрат майбутніх періодів за {}: {name}",
                period.label_ua()
            ),
            Deferred::Income => format!(
                "Визнання доходів майбутніх періодів за {}: {name}",
                period.label_ua()
            ),
        }
    }
}

/// An amount that came to an object or was returned from it, and the part of the schedule it covers.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lot {
    /// Positive: posted to the object; negative: returned.
    amount: Amount,
    /// The part of the schedule, in its units (months or days), that the amount covers.
    covers: i64,
}

/// What must be left of an object by its schedule.
struct Due<'a> {
    schedule: WriteOffSchedule,
    lots: &'a [Lot],
}

impl Due<'_> {
    /// The balance due at the end of `date`: the part of every amount for the units still ahead.
    fn at(&self, date: Date) -> Amount {
        let ahead = self.schedule.left_after(date);
        let mut due = Exact::ZERO;
        for lot in self.lots {
            let part = Exact::from(lot.amount) * Exact::new(ahead.min(lot.covers).into());
            // An amount posted after the end of the schedule covers nothing ahead.
            if let Some(part) = part.checked_div(Exact::new(lot.covers.into()))
                && lot.covers > 0
            {
                due += part;
            }
        }
        due.round(Rounding::Kopeck)
    }
}

impl ClosingStep for Deferrals {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        DeferralsStep::CODE
    }

    fn label(&self) -> &str {
        "Списання витрат і визнання доходів майбутніх періодів (39, 69)"
    }

    fn order(&self) -> u32 {
        21
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn running_total(&self, _period: Period) -> RunningTotal {
        // The part of the schedule on the date less what is written off.
        RunningTotal::OfBooks
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    /// The step is new to the books of an earlier release: a month closed without it stays closed.
    fn added_by_rule(&self) -> Option<&'static str> {
        Some(DEFERRALS_BY_SCHEDULE.code)
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if !module_sdk_ledger::rule_start::acts_on(
            &read,
            org,
            &DEFERRALS_BY_SCHEDULE,
            period.last_day(),
        )? {
            return Ok(StepOutcome::skipped_because(
                "Місяць закрито попередньою версією програми, у якій цього кроку не було: частки за нього спише перший місяць, закритий за графіком",
            ));
        }
        let mut out = StepOutcome::default();
        let mut totals = Vec::new();
        for (deferred, done) in [
            (Deferred::Expense, "списано витрат майбутніх періодів"),
            (Deferred::Income, "визнано доходів майбутніх періодів"),
        ] {
            let month = Month {
                read: &read,
                org,
                period,
                deferred,
            };
            let shares = month.recognize(&mut out)?;
            if shares.total.is_positive() {
                totals.push(format!("{done} {}", money(shares.total)));
            }
            out.diagnostics.extend(month.past_year(shares).warning());
        }
        if !totals.is_empty() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::DeferralsWrittenOff,
                format!("{}: {}", period_title(period), totals.join("; ")),
            )));
        }
        // A warning about a card is a result: the step had data in the month.
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The shares written off in a month.
#[derive(Debug, Clone, Copy, Default)]
struct Shares {
    total: Amount,
    /// The part of the total for the months of the schedules in the past years.
    past_years: Amount,
}

/// The shares of a month on one of the accounts.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    deferred: Deferred,
}

impl Month<'_, '_> {
    /// Writes off the shares of every object with a schedule; returns their total.
    fn recognize(&self, out: &mut StepOutcome) -> Result<Shares> {
        let account = self.deferred.account().code();
        let keeps_object = self
            .read
            .chart()?
            .get(account)
            .is_some_and(|a| a.subconto.len() > self.deferred.position());
        if !keeps_object {
            return Ok(Shares::default());
        }

        let objects = self.balances()?;
        if objects.is_empty() {
            return Ok(Shares::default());
        }

        let lots = self.lots(&objects)?;
        let mut done = Shares::default();
        for (id, rows) in &objects {
            let Some(card) = self.read.catalog_item_opt(id)? else {
                continue;
            };
            let data = card.data::<DeferralData>()?;
            let balance = left_of(rows);
            let Some(schedule) = WriteOffSchedule::of(&data) else {
                out.diagnostics
                    .push(self.without_term(id, &card.name, &data, balance));
                continue;
            };
            let due = Due {
                schedule,
                lots: match lots.get(id) {
                    Some(lots) => lots,
                    None => &[],
                },
            };

            let share = balance - due.at(self.period.last_day()).max_of(Amount::ZERO);
            if !share.is_positive() {
                continue;
            }
            let posted = self.post(&card, data.recognition.as_ref(), rows, share, out)?;
            done.total += posted;
            let of_year = due.at(self.past_year_end()) - due.at(self.period.last_day());
            done.past_years += (posted - of_year).max_of(Amount::ZERO);
        }
        Ok(done)
    }

    fn past_year_end(&self) -> Date {
        dates::prev_day(self.period.year_start().first_day())
    }

    /// The part of the shares that belongs to the past years, for the warning.
    fn past_year(&self, shares: Shares) -> PastYearAmount {
        let year = self.past_year_end().year();
        let (what, entry) = match self.deferred {
            Deferred::Expense => (
                "частки витрат майбутніх періодів за його місяці, яких тоді не списано",
                "Дт 44 Кт 39",
            ),
            Deferred::Income => (
                "частки доходів майбутніх періодів за його місяці, яких тоді не визнано",
                "Дт 69 Кт 44",
            ),
        };
        PastYearAmount {
            amount: shares.past_years,
            year,
            period: self.period,
            what: what.to_string(),
            entry,
            before_filing: format!(
                "відкрийте цей місяць і грудень {year} року, проведіть суму бухгалтерською довідкою 31.12.{year} на рахунок із картки об'єкта і закрийте місяці знову"
            ),
        }
    }

    /// The balance rows of the objects with an amount left on the account. A row on the other side
    /// (a refund or a manual write-off without the item of the payment) reduces what is left of
    /// the object.
    fn balances(&self) -> Result<BTreeMap<Id, Vec<(CarriedSide, Amount)>>> {
        let mut out: BTreeMap<Id, Vec<(CarriedSide, Amount)>> = BTreeMap::new();
        let q = AccountQuery::new(self.deferred.account().code());
        for SideBalanceRow { side, net, .. } in
            self.read
                .account_balance_by_side(self.org, &q, end_of(self.period))?
        {
            let left = match self.deferred {
                Deferred::Expense => net,
                Deferred::Income => -net,
            };
            let object = side.sub.get(self.deferred.position()).cloned().flatten();
            if let Some(id) = object_id(object.as_deref())?
                && !left.is_zero()
            {
                out.entry(id).or_default().push((side, left));
            }
        }
        out.retain(|_, rows| left_of(rows).is_positive());
        Ok(out)
    }

    /// The amounts posted to the objects and returned from them from the start of the books.
    fn lots(
        &self,
        objects: &BTreeMap<Id, Vec<(CarriedSide, Amount)>>,
    ) -> Result<BTreeMap<Id, Vec<Lot>>> {
        let position = self.deferred.position();
        let account = self.deferred.account().code();
        let q = CorrQuery::new(account, beginning(), self.period.last_day())
            .by_subconto(position + 1)
            .by_corr_subconto(position + 1)
            .periodicity(Periodicity::Day);

        let mut schedules: BTreeMap<Id, Option<WriteOffSchedule>> = BTreeMap::new();
        let mut out: BTreeMap<Id, Vec<Lot>> = BTreeMap::new();
        for row in self.read.corr_turnovers_by_subconto(self.org, &q)? {
            let object = row.sub.get(position).cloned().flatten();
            let Some(id) = object_id(object.as_deref())?.filter(|id| objects.contains_key(id))
            else {
                continue;
            };
            // A transfer between the rows of one object changes nothing of its amount.
            if row.corr.starts_with(account)
                && row.corr_sub.get(position).cloned().flatten() == object
            {
                continue;
            }
            let schedule = match schedules.get(&id) {
                Some(s) => *s,
                None => {
                    let s = self.schedule(&id)?;
                    schedules.insert(id, s);
                    s
                }
            };
            let (Some(schedule), Some(day)) = (schedule, row.period) else {
                continue;
            };

            let (posted, taken) = self.deferred.grown(row.dr, row.cr);
            let lots = out.entry(id).or_default();
            if !posted.is_zero() {
                lots.push(Lot {
                    amount: posted,
                    // The opening balance is what is left after its date.
                    covers: if row.corr.is_empty() || row.corr == acc::OPENING_BALANCES.code() {
                        schedule.left_after(day)
                    } else {
                        schedule.whole()
                    },
                });
            }
            if !taken.is_zero() && !self.deferred.writes_off_to(&row.corr) {
                let before_month = dates::prev_day(Period::of(day).first_day());
                lots.push(Lot {
                    amount: -taken,
                    covers: schedule.left_after(before_month),
                });
            }
        }
        Ok(out)
    }

    fn schedule(&self, id: &Id) -> Result<Option<WriteOffSchedule>> {
        let Some(card) = self.read.catalog_item_opt(id)? else {
            return Ok(None);
        };
        Ok(WriteOffSchedule::of(&card.data::<DeferralData>()?))
    }

    /// The entries of the share of an object, by the balance rows of the account: the row gives its
    /// analytics to the side of 39 or 69, and its item of expenses to the address without one.
    fn post(
        &self,
        card: &CatalogItem,
        address: Option<&CostAddress>,
        rows: &[(CarriedSide, Amount)],
        share: Amount,
        out: &mut StepOutcome,
    ) -> Result<Amount> {
        let Some(address) = address.filter(|a| self.deferred.recognizes_on(a.account.code()))
        else {
            out.diagnostics
                .push(self.without_account(card, address, share));
            return Ok(Amount::ZERO);
        };
        let chart = self.read.chart()?;
        let own = self.deferred.account().account();
        let content = self.deferred.content(&card.name, self.period);
        // What is left of the object is within its rows on the side of the account: the share
        // leaves them, and its expenses keep their items.
        let on_side: Vec<_> = rows
            .iter()
            .filter(|(_, left)| left.is_positive())
            .cloned()
            .collect();
        for (side, amount) in split_by_rows(share, &on_side)? {
            let entry = match self.deferred {
                Deferred::Expense => {
                    let analytics = with_item_of(address, &side)?;
                    GlEntry::between(address.account.clone(), own.clone(), amount)
                        .dr_analytics(&chart, &analytics)
                        .cr_carried(&side)
                }
                Deferred::Income => GlEntry::between(own.clone(), address.account.clone(), amount)
                    .cr_analytics(&chart, &address.analytics)
                    .dr_carried(&side),
            };
            out.movements.entry(entry.content(content.clone()));
        }
        Ok(share)
    }

    /// The card of an object with a balance gives no schedule: nothing is written off.
    fn without_term(
        &self,
        id: &Id,
        name: &str,
        data: &DeferralData,
        balance: Amount,
    ) -> Diagnostic {
        let blank: Vec<&str> = [
            (data.write_off_start.is_none(), "«Списання з»"),
            (
                data.write_off_months.is_none_or(|months| months <= 0),
                "«Строк списання, міс.»",
            ),
            (data.recognition.is_none(), "«Рахунок списання»"),
        ]
        .into_iter()
        .filter_map(|(blank, field)| blank.then_some(field))
        .collect();
        let account = self.deferred.account().code();

        Diagnostic::from(Notice::new(
            ClosingNotice::DeferralWithoutTerm,
            format!(
                "«{name}»: на рахунку {account} залишок {}, а в картці не заповнено {} — за {} нічого не списано",
                money(balance),
                blank.join(", "),
                self.period.label_ua()
            ),
        ))
        .cause("Відкрийте картку об'єкта, заповніть ці поля й перезакрийте місяць: частки від місяця початку крок спише разом. Якщо суму списуєте вручну, попередження зникне, коли залишку не стане")
        .link(Link::Catalog {
            catalog_type: DEFERRAL.into(),
            id: *id,
        })
    }

    fn without_account(
        &self,
        card: &CatalogItem,
        address: Option<&CostAddress>,
        share: Amount,
    ) -> Diagnostic {
        let (account, accounts) = match self.deferred {
            Deferred::Expense => ("39", "витрат (23, 91–94)"),
            Deferred::Income => ("69", "доходів (70, 71, 73, 74)"),
        };
        let why = match address {
            Some(a) => format!("рахунок {} не є рахунком {accounts}", a.account.code()),
            None => "рахунку списання в картці немає".to_string(),
        };
        Diagnostic::from(Notice::new(
            ClosingNotice::DeferralWithoutAccount,
            format!(
                "«{}»: частку за {} {} з рахунку {account} не списано — {why}",
                card.name,
                self.period.label_ua(),
                money(share)
            ),
        ))
        .cause(format!("Заповніть у картці «Об'єкт розподілу в часі» поле «Рахунок списання» — рахунок {accounts} — і перезакрийте місяць. Якщо частки списуєте вручну, введіть ручну операцію: на списане вручну крок частки не нараховує"))
        .link(Link::Catalog {
            catalog_type: DEFERRAL.into(),
            id: card.id,
        })
    }
}

/// The analytics of the address, with the item of expenses of the row of 39 when the address has
/// none.
fn with_item_of(address: &CostAddress, side: &CarriedSide) -> Result<Analytics> {
    if address.analytics.get(ExpenseItem::CODE).is_some() {
        return Ok(address.analytics.clone());
    }
    let item = module_sdk_ledger::stored_id(side.sub[0].as_deref(), "стаття витрат рахунку 39")?;
    Ok(Analytics::of(item.map(|id| (ExpenseItem::CODE, id)))?.over(&address.analytics))
}

fn object_id(value: Option<&str>) -> Result<Option<Id>> {
    module_sdk_ledger::stored_id(value, "об'єкт розподілу в часі")
}

/// What is left of an object with the balance rows `rows`.
fn left_of(rows: &[(CarriedSide, Amount)]) -> Amount {
    rows.iter().map(|(_, left)| *left).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 12 000 for 12 months from October, posted in December, with 4 500 returned in January.
    #[test]
    fn a_return_reduces_only_the_months_ahead() {
        let day = |y, m, d| Date::from_ymd_opt(y, m, d).unwrap();
        let data = DeferralData {
            write_off_start: Some(day(2026, 10, 1)),
            write_off_months: Some(12),
            write_off_method: None,
            recognition: None,
        };
        let schedule = WriteOffSchedule::of(&data).unwrap();
        let mut lots = vec![Lot {
            amount: Amount::from_int(12_000),
            covers: 12,
        }];
        let due = |lots: &[Lot], date| Due { schedule, lots }.at(date);
        assert_eq!(due(&lots, day(2026, 12, 31)), Amount::from_int(9_000));
        lots.push(Lot {
            amount: Amount::from_int(-4_500),
            covers: 9,
        });
        assert_eq!(due(&lots, day(2027, 1, 31)), Amount::from_int(4_000));
        assert_eq!(due(&lots, day(2027, 9, 30)), Amount::ZERO);
    }
}
