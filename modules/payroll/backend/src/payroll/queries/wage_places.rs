//! Where the posted wages of an employee are, against where the card and the orders in force put
//! them. The expense account, the division and the expense item of the wages are terms with a date
//! (`crate::hr::Timeline`), but those of the card have none: they hold from the first day up to the
//! first transfer. So a change of the card moves the wages of every month already posted, and such
//! a month is no longer closed with the same entries. The card and the closing compare the two.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kinds::{self, Division, ExpenseItem, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind as _, Ref};

use crate::hr::{EXPENSE_ACCOUNTS, Employee, Timeline, WageDims};
use crate::payroll::closing::payroll_vacation_reserve::{RESERVE_ACCOUNT, STEP_CODE};
use crate::payroll::documents::posting::{SubValues, entry, seeded};

/// The settlements with the employees (66): the credit of every accrual.
const WAGES_PAYABLE: &str = module_sdk_ledger::acc::EMPLOYEE_PAYMENTS.code();

/// The contribution of the employer (65).
const CONTRIBUTIONS: &str = module_sdk_ledger::acc::INSURANCE_SETTLEMENTS.code();

/// The source of the entries of a document itself, not of a closing step.
const PRIMARY: &str = "primary";

/// The expense side of a wage entry: the account and its subconto slots. The analytics of the types
/// of R are not part of it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WageSide {
    pub(crate) account: String,
    subs: [Option<String>; 3],
}

impl WageSide {
    /// The side the posting writes for `place` (the division only where the account keeps it).
    fn of(chart: &Chart, place: &WageDims, salary: Id) -> Result<Self> {
        let e = entry(
            chart,
            &place.expense_account,
            &SubValues::wage(place, salary),
            module_sdk_ledger::acc::WAGES.code(),
            &SubValues::default(),
            Amount::ZERO,
            "",
        )?;
        Ok(WageSide {
            account: place.expense_account.clone(),
            subs: e.dr_sub,
        })
    }

    /// The expense side of a posted accrual; `None` when the accrual is no expense of the month
    /// (the reserve 471, the Fund 378, 949). Under the scheme «Класи 8 і 9» it is the function
    /// account the entry keeps.
    fn posted(e: &StoredGlEntry) -> Option<Self> {
        let (account, subs) = match &e.entry.origin {
            Some(o) => (o.account.code(), &o.sub),
            None => (e.entry.dr.code(), &e.entry.dr_sub),
        };
        EXPENSE_ACCOUNTS
            .iter()
            .any(|a| account.starts_with(a))
            .then(|| WageSide {
                account: account.to_string(),
                subs: subs.clone(),
            })
    }
}

impl WageSide {
    /// The account and the division: the side without its expense item. The items of the vacation
    /// reserve are those of its parts, the pay and the ESV, and not that of the wages.
    fn place(&self, chart: &Chart) -> Self {
        let mut subs = self.subs.clone();
        let item = chart
            .get(&self.account)
            .and_then(|a| a.subconto_index(ExpenseItem::CODE));
        if let Some(slot) = item.and_then(|i| subs.get_mut(i)) {
            *slot = None;
        }
        WageSide {
            account: self.account.clone(),
            subs,
        }
    }
}

/// [`WageSide::place`] of each side.
pub(crate) fn places_of(chart: &Chart, sides: &BTreeSet<WageSide>) -> BTreeSet<WageSide> {
    sides.iter().map(|s| s.place(chart)).collect()
}

/// The places of the entries that name no employee, by month: of all the employees together.
pub(crate) type PlacesByMonth = BTreeMap<Period, BTreeSet<WageSide>>;

/// The places the closings charged the vacation reserve to (Дт expenses Кт 471).
pub(crate) fn reserve_places(ctx: &dyn PostingReads, org: &Id) -> Result<PlacesByMonth> {
    unnamed_places(ctx, org, RESERVE_ACCOUNT, STEP_CODE)
}

/// The places the documents charged the contribution of the employer to (Дт expenses Кт 65).
pub(crate) fn contribution_places(ctx: &dyn PostingReads, org: &Id) -> Result<PlacesByMonth> {
    unnamed_places(ctx, org, CONTRIBUTIONS, PRIMARY)
}

fn unnamed_places(
    ctx: &dyn PostingReads,
    org: &Id,
    credit: &str,
    source: &str,
) -> Result<PlacesByMonth> {
    let chart = ctx.chart()?;
    let mut out = PlacesByMonth::new();
    for e in ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        cr: Some(credit.to_string()),
        ..Default::default()
    })? {
        if e.source == source
            && let Some(side) = WageSide::posted(&e)
        {
            let month = Period::of(e.moment.date);
            out.entry(month).or_default().insert(side.place(&chart));
        }
    }
    Ok(out)
}

/// The wages posted to an employee in a month.
#[derive(Debug, Default)]
pub(crate) struct PostedWages {
    /// The expense sides with a total other than zero (a storno cancels its entry).
    pub(crate) sides: BTreeSet<WageSide>,
}

/// The accruals of `employee` among `entries`: a debit of any account to the settlements with the
/// employee.
fn sides_of<'e>(
    employee: &Id,
    entries: impl IntoIterator<Item = &'e StoredGlEntry>,
) -> PostedWages {
    let id = employee.to_string();
    let mut sums: BTreeMap<WageSide, Amount> = BTreeMap::new();
    for e in entries {
        if e.entry.cr_sub[0].as_deref() == Some(id.as_str())
            && let Some(side) = WageSide::posted(e)
        {
            *sums.entry(side).or_insert(Amount::ZERO) += e.entry.amount;
        }
    }
    sums.retain(|_, a| !a.is_zero());
    PostedWages {
        sides: sums.into_keys().collect(),
    }
}

/// The posted wages of `employee` by month; a month without an accrual is not in the map.
pub(crate) fn posted_wages(
    ctx: &dyn PostingReads,
    org: &Id,
    employee: Ref<kinds::Employee>,
) -> Result<BTreeMap<Period, PostedWages>> {
    let employee = &employee.id();
    let key = SubcontoKey::new(WAGES_PAYABLE, employee);
    let id = employee.to_string();
    let mut by_month: BTreeMap<Period, Vec<StoredGlEntry>> = BTreeMap::new();
    for e in ctx.key_entries(org, &key, None, None)? {
        let accrual = e.entry.cr.code().starts_with(WAGES_PAYABLE)
            && e.entry.cr_sub[0].as_deref() == Some(id.as_str())
            && !e.entry.dr.code().starts_with(WAGES_PAYABLE);
        if accrual && e.source == PRIMARY {
            by_month
                .entry(Period::of(e.moment.date))
                .or_default()
                .push(e);
        }
    }
    Ok(by_month
        .into_iter()
        .map(|(m, entries)| (m, sides_of(employee, &entries)))
        .collect())
}

/// The sides the terms in force give the wages on the days of month `m`.
pub(crate) fn sides_in_force(
    ctx: &dyn PostingReads,
    tl: &Timeline,
    emp: &Employee,
    m: Period,
) -> Result<BTreeSet<WageSide>> {
    let chart = ctx.chart()?;
    let salary = seeded(ctx, ExpenseItem::CODE, "salary")?;
    tl.wage_days(emp, m.first_day(), m.last_day())
        .iter()
        .map(|(place, _)| WageSide::of(&chart, place, salary))
        .collect()
}

/// An employee whose posted wages are not where the terms in force put them.
#[derive(Debug)]
pub(crate) struct Moved {
    pub(crate) employee: Id,
    pub(crate) name: String,
    pub(crate) posted: BTreeSet<WageSide>,
    pub(crate) in_force: BTreeSet<WageSide>,
}

/// The values of the types of R on the expense sides of the accruals of `employee` in `entries`.
fn posted_analytics(
    ctx: &ReadCtx<'_>,
    employee: &Id,
    entries: &[StoredGlEntry],
) -> Result<BTreeSet<(String, Id)>> {
    let id = employee.to_string();
    let mut out = BTreeSet::new();
    for e in entries {
        if e.entry.cr_sub[0].as_deref() != Some(id.as_str()) || WageSide::posted(e).is_none() {
            continue;
        }
        let sides = ctx.entry_sides(&e.entry)?;
        let side = if e.entry.origin.is_some() {
            sides.origin
        } else {
            sides.dr
        };
        out.extend(side.analytics.iter().map(|(c, v)| (c.to_string(), *v)));
    }
    Ok(out)
}

/// The values of the types of R that the terms in force give the wages of month `m`. The posting
/// gives the division to the account too, and an organization may keep it there as a type of R: it
/// is compared when the entries have it.
fn analytics_in_force(
    tl: &Timeline,
    emp: &Employee,
    m: Period,
    posted: &BTreeSet<(String, Id)>,
) -> BTreeSet<(String, Id)> {
    let by_division = posted.iter().any(|(c, _)| c == Division::CODE);
    let mut out = BTreeSet::new();
    for (place, _) in tl.wage_days(emp, m.first_day(), m.last_day()) {
        out.extend(place.dims.iter().map(|(c, v)| (c.to_string(), *v)));
        if by_division && let Some(d) = place.division {
            out.insert((Division::CODE.to_string(), d));
        }
    }
    out
}

/// The employees of the posted payroll `doc` of month `m` whose expense sides or values of R are not
/// those of the terms in force. Read it only for a payroll whose repost gives other entries.
///
/// An employee without expenses for the wages in it (a maternity leave) still has the contribution
/// of the employer at the place of the terms. Its entries name no employee: the employee has moved
/// when none of them is at that place.
pub(crate) fn moved_wages(
    ctx: &ReadCtx<'_>,
    org: Ref<Organization>,
    doc: &Id,
    m: Period,
) -> Result<Vec<Moved>> {
    let org = &org.id();
    let (entries, others): (Vec<StoredGlEntry>, Vec<StoredGlEntry>) = ctx
        .recorder_entries(doc)?
        .into_iter()
        .filter(|e| e.source == PRIMARY)
        .partition(|e| e.entry.cr.code().starts_with(WAGES_PAYABLE));
    let chart = ctx.chart()?;
    let contributions: BTreeSet<WageSide> = others
        .iter()
        .filter(|e| e.entry.cr.code().starts_with(CONTRIBUTIONS))
        .filter_map(WageSide::posted)
        .map(|s| s.place(&chart))
        .collect();
    let people: BTreeSet<Id> = entries
        .iter()
        .filter_map(|e| e.entry.cr_sub[0].as_deref())
        .map(str::parse::<Id>)
        .collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::new();
    for employee in people {
        let emp = Employee::load(ctx, &employee)?;
        let tl = Timeline::load(ctx, org, &emp)?;
        let posted = sides_of(&employee, &entries).sides;
        let in_force = sides_in_force(ctx, &tl, &emp, m)?;
        if posted.is_empty() {
            if !contributions.is_empty() && !places_of(&chart, &in_force).is_subset(&contributions)
            {
                out.push(Moved {
                    employee,
                    name: emp.name,
                    posted: contributions.clone(),
                    in_force,
                });
            }
            continue;
        }
        let analytics = posted_analytics(ctx, &employee, &entries)?;
        if posted != in_force || analytics != analytics_in_force(&tl, &emp, m, &analytics) {
            out.push(Moved {
                employee,
                name: emp.name,
                posted,
                in_force,
            });
        }
    }
    Ok(out)
}

/// The accounts of `sides` as a text: «92», «23, 92».
pub(crate) fn accounts_text(sides: &BTreeSet<WageSide>) -> String {
    let accounts: BTreeSet<&str> = sides.iter().map(|s| s.account.as_str()).collect();
    accounts.into_iter().collect::<Vec<_>>().join(", ")
}

/// Whether the two sets are on the same accounts, so only the division or the item differs.
pub(crate) fn same_accounts(a: &BTreeSet<WageSide>, b: &BTreeSet<WageSide>) -> bool {
    accounts_text(a) == accounts_text(b)
}
