//! The check of the terms of the card that decide where the wages go («Рахунок витрат» with its
//! expense item and analytics, «Підрозділ») against the wages already posted.
//!
//! The card has no date: its terms hold from the first day up to the first «Кадрове переведення».
//! A new account would so hold for the closed months too, and their payroll, made again, would give
//! other entries: such a month cannot be closed again. The save refuses it. The change with a date
//! is the transfer (`hr.transfer`, «Рахунок витрат зарплати»). A change that brings the card back
//! to the accounts the months are posted on is allowed, or a base with a wrong card could not be
//! put right. For the open months it is a warning: their documents can be posted again.

use std::collections::BTreeSet;

use super::*;
use module_sdk_ledger::notice::Notice;

use crate::hr::rules::notices::HrCardNotice as C;
use crate::hr::{Timeline, WageDims};
use crate::payroll::{
    PostedWages, WageSide, accounts_text, contribution_places, places_of, posted_wages,
    reserve_places, same_accounts, sides_in_force,
};

/// The terms of a card with its timeline.
struct Version {
    emp: Employee,
    tl: Timeline,
}

impl Version {
    fn of(ctx: &dyn PostingReads, org: &Id, item: &CatalogItem) -> Result<Self> {
        let emp = Employee::from_item(item)?;
        let tl = Timeline::load(ctx, org, &emp)?;
        Ok(Version { emp, tl })
    }

    fn days(&self, m: Period) -> Vec<(WageDims, u32)> {
        self.tl.wage_days(&self.emp, m.first_day(), m.last_day())
    }

    fn sides(&self, ctx: &dyn PostingReads, m: Period) -> Result<BTreeSet<WageSide>> {
        sides_in_force(ctx, &self.tl, &self.emp, m)
    }
}

/// The months a card is at odds with: where their expenses are posted and where the terms put them.
#[derive(Default)]
struct Mismatch {
    months: Vec<Period>,
    on: BTreeSet<WageSide>,
    wanted: BTreeSet<WageSide>,
    /// Some of the months have expenses for the wages, not the reserve or the contribution alone.
    of_wages: bool,
}

impl Mismatch {
    fn add(&mut self, m: Period, on: &BTreeSet<WageSide>, wanted: &BTreeSet<WageSide>) {
        self.months.push(m);
        self.on.extend(on.iter().cloned());
        self.wanted.extend(wanted.iter().cloned());
    }

    /// «вересень 2026», «вересень 2026 – листопад 2026»; `None` without months.
    fn months_text(&self) -> Option<String> {
        let (first, last) = (self.months.first()?, self.months.last()?);
        Some(if first == last {
            first.label_ua()
        } else {
            format!("{} – {}", first.label_ua(), last.label_ua())
        })
    }
}

/// The error of a card whose new terms move the wages of a closed month (see the module).
pub(crate) fn closed_months_error(
    ctx: &dyn PostingReads,
    item: &CatalogItem,
) -> Result<Option<Notice>> {
    let Some((org, stored)) = saved_before(ctx, item)? else {
        return Ok(None);
    };
    let (old, new) = (
        Version::of(ctx, &org, &stored)?,
        Version::of(ctx, &org, item)?,
    );
    if PlaceTerms::of(&old.emp) == PlaceTerms::of(&new.emp) || new.emp.employment.is_contractor() {
        return Ok(None);
    }

    let moved = moved_closed_months(ctx, &org, &old, &new)?;
    let Some(label) = moved.months_text() else {
        return Ok(None);
    };

    let field = changed_field(&old.emp, &new.emp);
    let error = FieldError::new(format!("data.{field}"), closed_text(&moved, &label));
    Ok(Some(Notice::on(C::EmployeeWagePlaceClosed, error)))
}

/// The closed months whose entries the change of the card from `old` to `new` moves.
fn moved_closed_months(
    ctx: &dyn PostingReads,
    org: &Id,
    old: &Version,
    new: &Version,
) -> Result<Mismatch> {
    let posted = posted_wages(ctx, org, Ref::new(new.emp.id))?;
    let (reserve, contributions) = (reserve_places(ctx, org)?, contribution_places(ctx, org)?);
    let chart = ctx.chart()?;

    let mut moved = Mismatch::default();
    for m in module_sdk_ledger::closing::recorded_closed_months(ctx, org)? {
        if old.days(m) == new.days(m) {
            continue;
        }
        let (before, after) = (old.sides(ctx, m)?, new.sides(ctx, m)?);
        let analytics = before == after && old.emp.expense_dims != new.emp.expense_dims;

        if let Some(wages) = posted.get(&m).filter(|w| !w.sides.is_empty()) {
            if analytics || !allowed(&before, &after, wages) {
                moved.add(m, &wages.sides, &after);
                moved.of_wages = true;
            }
            continue;
        }

        // Without expenses for the wages in the month (a vacation at the cost of the reserve, a
        // maternity leave) the terms still place the vacation reserve of the employee and the
        // contribution on the payments. Those entries name no employee, so the new place is right
        // when some of them are there.
        let paid = contributions.get(&m).filter(|_| posted.contains_key(&m));
        for places in [reserve.get(&m), paid].into_iter().flatten() {
            if new.tl.employed_any(m.first_day(), m.last_day())
                && (analytics || !places_of(&chart, &after).is_subset(places))
            {
                moved.add(m, places, &after);
            }
        }
    }
    Ok(moved)
}

/// The field of the card the refusal is on.
fn changed_field(old: &Employee, new: &Employee) -> &'static str {
    if old.expense_account == new.expense_account && old.division != new.division {
        EmployeeData::F.division.name()
    } else {
        EmployeeTerms::F.expense.name()
    }
}

fn closed_text(moved: &Mismatch, label: &str) -> String {
    if same_accounts(&moved.on, &moved.wanted) {
        return format!(
            "Місяці закрито: {label}. Підрозділ, стаття чи аналітика витрат у картці не мають дати, тож нове значення діяло б і для них, і закрити їх повторно не вдалося б. Якщо воно змінилося з певної дати, проведіть «Кадрове переведення» з цієї дати. Якщо в картці була помилка, спершу відкрийте ці місяці"
        );
    }
    let what = if moved.of_wages {
        "зарплату"
    } else {
        "ЄСВ чи забезпечення відпусток"
    };
    format!(
        "Місяці закрито, а {what} проведено на рахунок {}: {label}. Рахунок витрат у картці не має дати, тож рахунок {} діяв би й для них, і закрити їх повторно не вдалося б. Якщо рахунок змінився з певної дати, проведіть «Кадрове переведення» з цієї дати й новим рахунком витрат зарплати. Якщо в картці була помилка, спершу відкрийте ці місяці",
        accounts_text(&moved.on),
        accounts_text(&moved.wanted)
    )
}

/// Whether the wages of a month stay where they are posted: every new side is posted, and no
/// posted side is given up. So a card can go back to the accounts of the posted documents, and a
/// change the accounts do not show (a division on 92) passes.
fn allowed(before: &BTreeSet<WageSide>, after: &BTreeSet<WageSide>, wages: &PostedWages) -> bool {
    after.difference(before).all(|s| wages.sides.contains(s))
        && !before.difference(after).any(|s| wages.sides.contains(s))
}

/// The warning of a card whose terms do not give the accounts the wages are posted on. It is about
/// the state of the books, not about the last change, so a base with a card changed earlier shows
/// it too.
pub(crate) fn posted_elsewhere_warning(
    ctx: &dyn PostingReads,
    item: &CatalogItem,
) -> Result<Option<Notice>> {
    let Some((org, _)) = saved_before(ctx, item)? else {
        return Ok(None);
    };
    let card = Version::of(ctx, &org, item)?;
    if card.emp.employment.is_contractor() {
        return Ok(None);
    }

    let elsewhere = months_posted_elsewhere(ctx, &org, &card)?;
    let Some(label) = elsewhere.months_text() else {
        return Ok(None);
    };

    let closed = module_sdk_ledger::closing::recorded_closed_months(ctx, &org)?;
    let has_closed = elsewhere.months.iter().any(|m| closed.contains(m));
    let error = FieldError::new(
        format!("data.{}", EmployeeTerms::F.expense.name()),
        elsewhere_text(&elsewhere, &label, has_closed),
    );
    Ok(Some(Notice::on(C::EmployeeWagePlacePosted, error)))
}

/// The months whose wages are posted on none of the places the card and the orders give them.
fn months_posted_elsewhere(ctx: &dyn PostingReads, org: &Id, card: &Version) -> Result<Mismatch> {
    let mut out = Mismatch::default();
    // A recalculation of an earlier month stands on the place of that month.
    let mut in_force: BTreeSet<WageSide> = BTreeSet::new();
    for (m, wages) in posted_wages(ctx, org, Ref::new(card.emp.id))? {
        in_force.extend(card.sides(ctx, m)?);
        if !wages.sides.is_empty() && wages.sides.is_disjoint(&in_force) {
            out.add(m, &wages.sides, &in_force);
        }
    }
    Ok(out)
}

fn elsewhere_text(elsewhere: &Mismatch, label: &str, has_closed: bool) -> String {
    let place = if same_accounts(&elsewhere.on, &elsewhere.wanted) {
        "інший підрозділ чи статтю витрат, ніж тепер у картці чи в кадровому переведенні"
            .to_string()
    } else {
        format!(
            "рахунок {}, а за карткою й кадровими переведеннями її рахунок — {}",
            accounts_text(&elsewhere.on),
            accounts_text(&elsewhere.wanted)
        )
    };
    let advice = if has_closed {
        "Серед цих місяців є закриті: повторно вони не закриються. Поверніть у картці попереднє значення, а зміну з певної дати проведіть «Кадровим переведенням»"
    } else {
        "Якщо нове значення правильне для всіх цих місяців, проведіть документи зарплати повторно. Якщо воно змінилося з певної дати, поверніть у картці попереднє й проведіть «Кадрове переведення»"
    };
    format!("Зарплату ({label}) проведено на {place}. {advice}")
}

/// The organization and the saved version of a card; `None` for a new card and for a group. Also
/// `None` when either version names no person: the save checks a card without the values its
/// generic checks refuse, so a malformed «Фізична особа» is blank here, and the check of that field
/// reports it. The same for an account the chart does not have ([`unknown_account`]).
fn saved_before(ctx: &dyn PostingReads, item: &CatalogItem) -> Result<Option<(Id, CatalogItem)>> {
    if item.is_group || !names_person(item)? || unknown_account(ctx, item)?.is_some() {
        return Ok(None);
    }
    let Some(stored) = ctx
        .catalog_item_opt(&item.id)?
        .filter(|s| s.catalog_type == item.catalog_type && !s.is_group)
    else {
        return Ok(None);
    };
    if !names_person(&stored)? || unknown_account(ctx, &stored)?.is_some() {
        return Ok(None);
    }
    Ok(Employee::from_item(&stored)?.org.map(|org| (org, stored)))
}

fn names_person(card: &CatalogItem) -> Result<bool> {
    Ok(card.data.read(EmployeeData::F.person)?.is_some())
}

/// The terms of a card that decide the place of the wages.
#[derive(PartialEq)]
struct PlaceTerms<'a> {
    account: &'a str,
    item: Option<Id>,
    division: Option<Id>,
    analytics: &'a Analytics,
}

impl<'a> PlaceTerms<'a> {
    fn of(e: &'a Employee) -> Self {
        PlaceTerms {
            account: &e.expense_account,
            item: e.expense_item,
            division: e.division,
            analytics: &e.expense_dims,
        }
    }
}

/// «Рахунок витрат» of the card, when the chart has no such account. The choice of the field judges
/// only the accounts of the chart.
pub(crate) fn unknown_account(
    ctx: &dyn PostingReads,
    card: &CatalogItem,
) -> Result<Option<String>> {
    let Some(address) = card.data.read(EmployeeTerms::F.expense)? else {
        return Ok(None);
    };
    let account = address.account.code().trim();
    let is_known = account.is_empty() || ctx.chart()?.get(account).is_some();
    Ok((!is_known).then(|| account.to_string()))
}
