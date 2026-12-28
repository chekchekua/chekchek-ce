//! The counts before the annual financial statements (Закон № 996-XIV ст. 10 ч. 1; Положення про
//! інвентаризацію № 879, розд. I п. 7, 10): which objects on the books no count covers in its term.
//!
//! The terms are norms with dates of effect: three months before the balance date for the
//! inventories, the non-current assets and the settlements; two months for the work in progress and
//! the money; the land, the buildings and other real estate once in three years. The modules that
//! keep the objects name them and their counts (`module_sdk_ledger::ports::InventoryCounts`).
//!
//! A subject is judged on the day of its latest count: what appeared on the books after it needs no
//! second count before the balance date.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::ports::{CountKey, CountObject, CountRecord, CountSubject, InventoryCounts};
use module_sdk_ledger::prelude::*;

use crate::model::norms::{ANNUAL_COUNT_MONTHS, MONEY_COUNT_MONTHS, REAL_ESTATE_COUNT_YEARS};

/// How many objects of a subject a text names; above that it gives their number.
const NAMED: usize = 3;

/// The objects of one subject that no count covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncounted {
    pub subject: CountSubject,
    /// The catalog items of the objects; `None` for an object without one.
    pub items: Vec<Option<Id>>,
}

/// The first day of the `months` before the balance date: 01.10 for 31.12 and three months.
pub fn window_start(balance: Date, months: u32) -> Result<Date> {
    let months = i32::try_from(months).map_err(Error::internal)?;
    Ok(dates::next_day(dates::add_months(balance, -months)))
}

/// The first day of the term of each kind of objects.
struct Terms {
    ordinary: Date,
    money: Date,
    real_estate: Date,
}

impl Terms {
    /// The terms of the statements on `balance`; `None` before Положення № 879 is in force.
    fn of(ctx: &dyn PostingReads, balance: Date) -> Result<Option<Self>> {
        let (Some((ordinary, _)), Some((money, _)), Some((years, _))) = (
            ANNUAL_COUNT_MONTHS.version(ctx, balance)?,
            MONEY_COUNT_MONTHS.version(ctx, balance)?,
            REAL_ESTATE_COUNT_YEARS.version(ctx, balance)?,
        ) else {
            return Ok(None);
        };
        Ok(Some(Terms {
            ordinary: window_start(balance, ordinary)?,
            money: window_start(balance, money)?,
            real_estate: window_start(balance, years.saturating_mul(12))?,
        }))
    }

    fn start(&self, subject: CountSubject) -> Date {
        match subject {
            CountSubject::RealEstate => self.real_estate,
            CountSubject::WorkInProgress | CountSubject::Cash | CountSubject::BankMoney => {
                self.money
            }
            CountSubject::NonCurrentAssets
            | CountSubject::Inventories
            | CountSubject::Settlements => self.ordinary,
        }
    }

    fn earliest(&self) -> Date {
        self.real_estate.min(self.ordinary).min(self.money)
    }
}

/// The counts of every module dated `from..=to`, by date.
pub fn counts(ctx: &dyn PostingReads, org: &Id, from: Date, to: Date) -> Result<Vec<CountRecord>> {
    let mut out = Vec::new();
    for module in ctx.app().contributions::<dyn InventoryCounts>() {
        out.extend(module.item().counts(ctx, org, from, to)?);
    }
    out.sort_by_key(|c| c.date);
    Ok(out)
}

/// What the counts in their terms cover, and the day of the latest count of each subject.
#[derive(Default)]
struct Covered {
    keys: BTreeSet<(CountSubject, CountKey)>,
    latest: BTreeMap<CountSubject, Date>,
}

impl Covered {
    fn by(counts: Vec<CountRecord>, terms: &Terms) -> Self {
        let mut out = Covered::default();
        for count in counts {
            for object in count.covers {
                if count.date < terms.start(object.subject) {
                    continue;
                }
                let latest = out.latest.entry(object.subject).or_insert(count.date);
                *latest = count.date.max(*latest);
                out.keys.insert((object.subject, object.key));
            }
        }
        out
    }

    /// Whether the object is on the books on the day its subject is judged and no count covers it.
    fn misses(&self, object: &CountObject, day: Date, last: Date) -> bool {
        let judged = match self.latest.get(&object.subject) {
            Some(latest) => *latest,
            None => last,
        };
        judged == day && !self.keys.contains(&(object.subject, object.key.clone()))
    }
}

/// The objects of `org` that no count covers for the statements on `balance`, as the books stand on
/// `at`. A legal entity alone counts before its statements (Положення № 879 розд. I п. 2: a ФОП
/// keeps no financial statements).
pub fn uncounted(
    ctx: &dyn PostingReads,
    org: &Id,
    balance: Date,
    at: Date,
) -> Result<Vec<Uncounted>> {
    if module_sdk_ledger::tax_profile::profile_on(ctx, org, balance)?.is_fop() {
        return Ok(Vec::new());
    }
    let Some(terms) = Terms::of(ctx, balance)? else {
        return Ok(Vec::new());
    };
    let last = at.min(balance);
    let covered = Covered::by(counts(ctx, org, terms.earliest(), last)?, &terms);

    let days: BTreeSet<Date> = covered.latest.values().copied().chain([last]).collect();
    let mut missing: BTreeMap<CountSubject, BTreeMap<CountKey, Option<Id>>> = BTreeMap::new();
    for module in ctx.app().contributions::<dyn InventoryCounts>() {
        for day in &days {
            for object in module.item().objects(ctx, org, *day)? {
                if covered.misses(&object, *day, last) {
                    missing
                        .entry(object.subject)
                        .or_default()
                        .insert(object.key, object.item);
                }
            }
        }
    }
    Ok(missing
        .into_iter()
        .map(|(subject, objects)| {
            // One counterparty may have debts on several accounts.
            let items: BTreeSet<Option<Id>> = objects.into_values().collect();
            Uncounted {
                subject,
                items: items.into_iter().collect(),
            }
        })
        .collect())
}

/// The subject for the accountant.
fn label(subject: CountSubject) -> &'static str {
    match subject {
        CountSubject::NonCurrentAssets => "необоротні активи",
        CountSubject::RealEstate => "нерухомість",
        CountSubject::Inventories => "запаси",
        CountSubject::WorkInProgress => "незавершене виробництво",
        CountSubject::Cash => "каса",
        CountSubject::BankMoney => "кошти в банку",
        CountSubject::Settlements => "розрахунки з контрагентами",
    }
}

/// The uncounted objects in words: «каса — Головна каса; розрахунки з контрагентами — ТОВ «Альфа»,
/// ТОВ «Бета», ТОВ «Гамма» і ще 2».
pub fn in_words(ctx: &dyn BoundedReads, missing: &[Uncounted]) -> String {
    let names = ctx.names();
    let subjects = missing.iter().map(|m| {
        let named: Vec<String> = m
            .items
            .iter()
            .flatten()
            .take(NAMED)
            .map(|id| names.get(&id.to_string()))
            .collect();
        if named.is_empty() {
            return label(m.subject).to_string();
        }
        let more = m.items.len().saturating_sub(NAMED);
        let rest = if more > 0 {
            format!(" і ще {more}")
        } else {
            String::new()
        };
        format!("{} — {}{rest}", label(m.subject), named.join(", "))
    });
    subjects.collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().expect("date")
    }

    /// Положення № 879 розд. I п. 10: «до дати балансу в період» of three and of two months.
    #[test]
    fn the_term_begins_with_the_first_day_of_the_months_before_the_balance_date() {
        let balance = d("2026-12-31");
        assert_eq!(window_start(balance, 3).expect("term"), d("2026-10-01"));
        assert_eq!(window_start(balance, 2).expect("term"), d("2026-11-01"));
        assert_eq!(window_start(balance, 36).expect("term"), d("2024-01-01"));
    }

    fn count(date: &str, covers: &[(CountSubject, &str)]) -> CountRecord {
        CountRecord {
            document: Id::new(),
            date: d(date),
            covers: covers
                .iter()
                .map(|(subject, key)| object(*subject, key))
                .collect(),
            shortage: None,
            surplus: None,
            findings: None,
        }
    }

    fn object(subject: CountSubject, key: &str) -> CountObject {
        CountObject {
            subject,
            key: CountKey::of("x", key),
            item: None,
        }
    }

    #[test]
    fn a_count_covers_its_objects_only_within_the_term_of_their_subject() {
        let balance = d("2026-12-31");
        let terms = Terms {
            ordinary: d("2026-10-01"),
            money: d("2026-11-01"),
            real_estate: d("2024-01-01"),
        };
        let covered = Covered::by(
            vec![
                count("2024-12-20", &[(CountSubject::RealEstate, "office")]),
                count(
                    "2026-10-15",
                    &[
                        (CountSubject::Inventories, "A"),
                        (CountSubject::Cash, "desk"),
                    ],
                ),
                count("2026-12-01", &[(CountSubject::Inventories, "B")]),
            ],
            &terms,
        );

        let day = d("2026-12-01");
        assert!(!covered.misses(&object(CountSubject::Inventories, "A"), day, balance));
        assert!(!covered.misses(&object(CountSubject::Inventories, "B"), day, balance));
        assert!(covered.misses(&object(CountSubject::Inventories, "C"), day, balance));
        // What appears after the latest count of the subject waits for the next year.
        assert!(!covered.misses(&object(CountSubject::Inventories, "D"), balance, balance));
        // A desk counted in October is counted too early.
        assert!(covered.misses(&object(CountSubject::Cash, "desk"), balance, balance));
        let office = object(CountSubject::RealEstate, "office");
        assert!(!covered.misses(&office, d("2024-12-20"), balance));
    }
}
