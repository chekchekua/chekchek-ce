//! The balances of [`super::vacation_rights`] built year by year: the right and the days earned of
//! every kind, the opening balances and the compensations of the register, the days used (FIFO),
//! and the martial-law limit of the current working year.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::kernel::FractionalDays;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::vacation_rights::{
    BalanceKind, KindBalance, KindTotal, Rights, Subject, UsedPart, WorkYear, YearBalance,
    accrued_days, annual_days, children_ground, children_years, in_children_leave_scope,
    kind_accumulates, kind_by_calendar_year, kind_label, mixed_status, right_kind, round_days,
    unpaid_not_counted, vacation_days, whole, work_years, year_annual_days, year_divisor,
};
use crate::domain::count::Tally;
use crate::hr::model::calendar::{Calendar, calendar_days, days};
use crate::hr::model::catalogs::employee::{
    AlternativeRight, VACATION_RIGHTS, VacationRightKind, VacationRightRow, additional_year_days,
    several_grounds,
};
use crate::hr::model::catalogs::table_rows;
use crate::hr::model::norms;
use crate::hr::model::policy::{HrPolicy, VacationDaysRounding};

/// The rights and balances of the employee of `s` on `on`.
pub fn rights_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    s: &Subject<'_>,
    on: NaiveDate,
) -> Result<Rights> {
    let cal = Calendar::load(ctx)?;
    let policy = HrPolicy::for_org(ctx, org, on)?;
    let earning = Earning {
        ctx,
        org,
        s,
        on,
        rounding: policy.vacation_days_rounding,
        years: work_years(ctx, s, on)?,
        card: CardRights::load(ctx, &s.emp.id)?,
        cal: &cal,
    };

    let mut years = Years {
        working: earning.working_years()?,
        calendar: earning.calendar_years()?,
    };
    years.add_register(s);
    let parts = years.take_vacations(s, &cal, on);
    if policy.martial_annual_cap && cal.is_martial(on) {
        years.defer_above_martial_cap(ctx, s, on)?;
    }

    Ok(Rights {
        employee: s.emp.id,
        date: on,
        totals: years.totals(on),
        work_years: years.into_balances(),
        parts,
    })
}

/// A right row of the card, read once: a blank field counts as none (blank days as 0); a damaged
/// one is an error of its field.
struct RightRow {
    kind: Option<VacationRightKind>,
    /// The days a year.
    days: i64,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

impl RightRow {
    fn of(r: &Row) -> Result<Self> {
        let f = VacationRightRow::F;
        Ok(RightRow {
            kind: r.read(f.kind)?,
            // saturate: a right without days gives none
            days: r.read(f.days)?.map_or(0, Days::get),
            from: r.read(f.from)?,
            to: r.read(f.to)?,
        })
    }

    /// The balance kind of the row.
    fn balance(&self) -> BalanceKind {
        right_kind(self.kind)
    }

    /// Whether the right is in force on a day of the year `y`.
    fn overlaps(&self, y: &WorkYear) -> bool {
        self.from.is_none_or(|f| f <= y.to) && self.to.is_none_or(|t| t >= y.from)
    }

    /// The right as one of the alternative grounds, weighed by its days for the working year `y`:
    /// the grounds are compared by the days they give for it.
    fn alternative(&self, kind: VacationRightKind, y: &WorkYear) -> AlternativeRight {
        // saturate: a right without «з» is in force from the start of the year
        let first = self.from.map_or(y.from, |f| f.max(y.from));
        // saturate: a right without «по» is in force to the end of the year
        let last = self.to.map_or(y.to, |t| t.min(y.to));
        AlternativeRight {
            kind,
            days: self.days,
            weight: self.days * i64::from(calendar_days(first, last)),
        }
    }
}

/// The additional rights of the employee card.
struct CardRights {
    rows: Vec<RightRow>,
    /// With the card flag «*» (постанова КМУ № 1290 п. 1 абз. 4), ст. 7 and п. 1 ч. 1 ст. 8 add up.
    several: bool,
}

impl CardRights {
    fn load(ctx: &dyn module_sdk_ledger::BoundedReads, employee: &Id) -> Result<Self> {
        let Some(card) = ctx.catalog_item_opt(employee)? else {
            return Ok(CardRights {
                rows: Vec::new(),
                several: false,
            });
        };
        Ok(CardRights {
            rows: table_rows(&card.data, VACATION_RIGHTS)
                .map(RightRow::of)
                .collect::<Result<_>>()?,
            several: several_grounds(&card)?,
        })
    }

    /// The rows that give days of the balance `kind` in the year `y`.
    fn of_kind(&self, kind: BalanceKind, y: &WorkYear) -> impl Iterator<Item = &RightRow> {
        self.rows
            .iter()
            .filter(move |r| r.balance() == kind && r.overlaps(y) && r.days > 0)
    }
}

/// The balances of a year by kind.
struct Year {
    period: WorkYear,
    /// The days of the year counted by the date of the rights.
    counted: i64,
    kinds: BTreeMap<String, KindBalance>,
}

impl Year {
    fn new(period: &WorkYear, counted: i64) -> Self {
        Year {
            period: period.clone(),
            counted,
            kinds: BTreeMap::new(),
        }
    }

    /// The balance of `kind`, an empty one when the year has none yet.
    fn kind(&mut self, kind: &str) -> &mut KindBalance {
        self.kinds
            .entry(kind.to_string())
            .or_insert_with(|| KindBalance {
                kind: kind.to_string(),
                kind_label: kind_label(kind).to_string(),
                entitled: FractionalDays::ZERO,
                accrued: FractionalDays::ZERO,
                opening: FractionalDays::ZERO,
                used: FractionalDays::ZERO,
                compensated: FractionalDays::ZERO,
                balance: FractionalDays::ZERO,
                deferred_martial: FractionalDays::ZERO,
            })
    }

    fn earn(&mut self, kind: BalanceKind, entitled: i64, accrued: FractionalDays) {
        let k = self.kind(kind.code());
        k.entitled += whole(entitled);
        k.accrued += accrued;
    }
}

/// The part of a working year worked by the date of the rights.
struct WorkedPart {
    /// The last day: of the employment, of the year, or the date of the rights.
    until: NaiveDate,
    /// The days counted for the vacation (ст. 9), with the holidays among them.
    counted: i64,
    /// The counted days without the holidays.
    without_holidays: i64,
    /// The divisor of the year ([`year_divisor`]).
    divisor: i64,
    /// Whether the year is worked to its end.
    full: bool,
    rounding: VacationDaysRounding,
}

impl WorkedPart {
    /// The days earned of `entitled` for the year, rounded on their own.
    fn earned(&self, entitled: i64) -> FractionalDays {
        if self.full {
            whole(entitled)
        } else {
            accrued_days(entitled, self.without_holidays, self.divisor, self.rounding)
        }
    }
}

/// What an employee earns by the years.
struct Earning<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    org: &'a Id,
    s: &'a Subject<'a>,
    on: NaiveDate,
    rounding: VacationDaysRounding,
    years: Vec<WorkYear>,
    card: CardRights,
    cal: &'a Calendar,
}

impl Earning<'_> {
    /// The working years: the annual main and additional vacations.
    fn working_years(&self) -> Result<Vec<Year>> {
        let mut out = Vec::new();
        for y in &self.years {
            let worked = self.worked_part(y)?;
            let mut year = Year::new(y, worked.counted);
            self.earn_annual(&mut year, y, &worked)?;
            self.earn_additional(&mut year, y, &worked);
            out.push(year);
        }
        Ok(out)
    }

    /// The last day of `y` that the rights count: an employment without an end runs to the end of
    /// the year or the date of the rights.
    fn last_day(&self, y: &WorkYear) -> NaiveDate {
        let end = self.on.min(y.to);
        self.s
            .tl
            .employment_end(y.from)
            // saturate: an employment without an end lasts through the year
            .map_or(end, |dismissed| dismissed.min(end))
    }

    fn worked_part(&self, y: &WorkYear) -> Result<WorkedPart> {
        let s = self.s;
        let until = self.last_day(y);
        let excluded = s
            .excluded_days
            .iter()
            .filter(|d| **d >= y.from && **d <= until)
            .tally()
            + unpaid_not_counted(self.ctx, &s.unpaid_days, y.from, until)?;
        let counted = (i64::from(calendar_days(y.from, until)) - excluded).max(0);
        // The holidays among the counted days leave the numerator as they leave the divisor (ст. 5
        // ч. 2 Закону «Про відпустки»; none under martial law).
        let holidays = days(y.from, until)
            .filter(|d| {
                self.cal.is_observed_holiday(*d)
                    && !s.excluded_days.contains(d)
                    && !s.unpaid_days.contains(d)
            })
            .tally();
        Ok(WorkedPart {
            until,
            counted,
            without_holidays: (counted - holidays).max(0),
            divisor: year_divisor(self.cal, y),
            full: until >= y.to,
            rounding: self.rounding,
        })
    }

    /// The annual main vacation. A year with several statuses takes the duration of each for its
    /// days and rounds once, on the sum.
    fn earn_annual(&self, year: &mut Year, y: &WorkYear, worked: &WorkedPart) -> Result<()> {
        let (annual, earned) = match mixed_status(self.ctx, self.s, y)? {
            Some((parts, counted)) => {
                let annual = year_annual_days(self.ctx, self.org, self.s, y)?;
                let earned = if worked.full {
                    whole(annual)
                } else {
                    let exact = FractionalDays::new(
                        Decimal::from(counted.weighted(self.cal, &parts, y.from, worked.until))
                            / Decimal::from(worked.divisor.max(1)),
                    );
                    round_days(exact, self.rounding).min_of(whole(annual))
                };
                (annual, earned)
            }
            None => {
                let (annual, _) = annual_days(self.ctx, self.s, y.from)?;
                (annual, worked.earned(annual))
            }
        };
        year.earn(BalanceKind::Annual, annual, earned);
        Ok(())
    }

    /// The additional vacations of the card, for the time worked. The rights of ст. 7, п. 1 і п. 2
    /// ч. 1 ст. 8 are alternatives (ч. 1 ст. 10): one right per working year. The collective
    /// agreement and the other rights add up, each rounded separately.
    fn earn_additional(&self, year: &mut Year, y: &WorkYear, worked: &WorkedPart) {
        let mut alternative = Vec::new();
        for r in self.card.of_kind(BalanceKind::Additional, y) {
            match r.kind.filter(|k| k.is_alternative_ground()) {
                Some(ground) => alternative.push(r.alternative(ground, y)),
                None => year.earn(BalanceKind::Additional, r.days, worked.earned(r.days)),
            }
        }
        let chosen = additional_year_days(&alternative, self.card.several);
        if chosen > 0 {
            year.earn(BalanceKind::Additional, chosen, worked.earned(chosen));
        }
    }

    /// The calendar years of the employment: the leave of ст. 19, the Chornobyl leave and the leave
    /// of ст. 16-2, each in full regardless of the time worked, if any day of the year counts.
    fn calendar_years(&self) -> Result<Vec<Year>> {
        let mut out = Vec::new();
        for y in &children_years(self.s, self.on) {
            let until = self.last_day(y);
            let counted = days(y.from, until)
                .filter(|d| !self.s.excluded_days.contains(d))
                .tally();
            let mut year = Year::new(y, counted);
            if counted > 0 {
                let children = self.children_days(y, until)?;
                if children > 0 {
                    year.earn(BalanceKind::Children, children, whole(children));
                }
                // The Chornobyl leave (a provisional decision) and the leave of ст. 16-2 take the
                // right of the card in force in the year; one leave a year whatever the grounds,
                // the longest.
                for balance in [BalanceKind::Chornobyl, BalanceKind::Veteran] {
                    if let Some(days) = self.card.of_kind(balance, y).map(|r| r.days).max() {
                        year.earn(balance, days, whole(days));
                    }
                }
            }
            out.push(year);
        }
        Ok(out)
    }

    /// The days of the leave of ст. 19 for the calendar year `y`: by the rights of the card, or by
    /// the children on the person card on the last day `until`.
    fn children_days(&self, y: &WorkYear, until: NaiveDate) -> Result<i64> {
        let by_card: i64 = self
            .card
            .of_kind(BalanceKind::Children, y)
            .map(|r| r.days)
            .sum();
        if by_card > 0 {
            return Ok(by_card);
        }
        let person = &self.s.person;
        if children_ground(self.ctx, person, until)?
            && in_children_leave_scope(self.ctx, person, until)?
        {
            return Ok(norms::keys::CHILDREN_LEAVE_DAYS.on(self.ctx, y.from)?.get());
        }
        Ok(0)
    }
}

/// The years of the employment, each kind of a balance in its own row of years.
struct Years {
    /// The working years (ст. 6–9).
    working: Vec<Year>,
    /// The calendar years of ст. 19, of the Chornobyl leave and of the leave of ст. 16-2.
    calendar: Vec<Year>,
}

impl Years {
    /// The years that the days of `kind` belong to.
    fn of_kind(&mut self, kind: &str) -> &mut Vec<Year> {
        if kind_by_calendar_year(kind) && !self.calendar.is_empty() {
            &mut self.calendar
        } else {
            &mut self.working
        }
    }

    /// Adds the opening balances and the compensated days of the register to the year that contains
    /// their date (a calendar year for ст. 19 and ЧАЕС), and strikes the balances.
    fn add_register(&mut self, s: &Subject<'_>) {
        for ((kind, work_year), moved) in &s.register {
            let years = self.of_kind(kind);
            let i = years
                .iter()
                .position(|y| y.period.from <= *work_year && *work_year <= y.period.to)
                // saturate: the days of a year outside the employment stay in the balance, in its
                // first year
                .unwrap_or(0);
            if let Some(year) = years.get_mut(i) {
                let k = year.kind(kind);
                k.opening += moved.opening;
                k.compensated += moved.compensated;
            }
        }
        for year in self.working.iter_mut().chain(self.calendar.iter_mut()) {
            for k in year.kinds.values_mut() {
                k.balance = k.accrued + k.opening - k.compensated;
            }
        }
    }

    /// Takes the vacations started by `on` out of the balances: FIFO over the years of the kind. A
    /// leave that is not carried over (the Chornobyl leave) is taken only from the year of its
    /// start. The days above the balances are an advance of the year of the start.
    fn take_vacations(&mut self, s: &Subject<'_>, cal: &Calendar, on: NaiveDate) -> Vec<UsedPart> {
        let employed_from = self.working.first().map(|y| y.period.from);
        let mut vacations: Vec<_> = s.vacations.iter().collect();
        vacations.sort_by_key(|v| v.from);

        let mut parts = Vec::new();
        for v in vacations {
            if v.from > on
                || BalanceKind::parse(&v.kind).is_none()
                || s.tl.employment_start(v.from) != employed_from
            {
                continue;
            }
            let years = self.of_kind(&v.kind);
            let Some(last) = years.iter().rposition(|y| y.period.from <= v.from) else {
                continue;
            };
            let first = if kind_accumulates(&v.kind) { 0 } else { last };
            let mut left = whole(vacation_days(cal, v.from, v.to));
            for (i, year) in years.iter_mut().enumerate().take(last + 1).skip(first) {
                if !left.is_positive() {
                    break;
                }
                let k = year.kind(&v.kind);
                let take = if i == last {
                    left
                } else {
                    left.min_of(k.balance.positive_part())
                };
                if !take.is_positive() {
                    continue;
                }
                k.used += take;
                k.balance -= take;
                left -= take;
                parts.push(UsedPart {
                    vacation: v.doc,
                    kind: v.kind.clone(),
                    year_from: year.period.from,
                    year_to: year.period.to,
                    days: take,
                });
            }
        }
        parts
    }

    /// The martial-law limit of the current working year (ч. 1 ст. 12 Закону № 2136-IX): the days
    /// of its balance above the limit are granted after martial law ends. The longer duration of a
    /// minor or a person with a disability has no limit; the status is the one on the date.
    fn defer_above_martial_cap(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        s: &Subject<'_>,
        on: NaiveDate,
    ) -> Result<()> {
        let Some(cap) = norms::keys::MARTIAL_ANNUAL_CAP_DAYS.on(ctx, on)? else {
            return Ok(());
        };
        let Some(year) = self.working.last_mut() else {
            return Ok(());
        };
        let (_, special) = annual_days(ctx, s, on.min(year.period.to).max(year.period.from))?;
        if !special && let Some(k) = year.kinds.get_mut(BalanceKind::Annual.code()) {
            let available_now = (whole(cap.get()) - k.used).positive_part();
            k.deferred_martial = (k.balance - available_now).positive_part();
        }
        Ok(())
    }

    /// The totals by kind, in the order of the kinds (an unknown one last). The balance of a kind
    /// that is not carried over counts only in the year of the date.
    fn totals(&self, on: NaiveDate) -> Vec<KindTotal> {
        let mut by_kind: BTreeMap<&str, KindTotal> = BTreeMap::new();
        for year in self.working.iter().chain(&self.calendar) {
            let current = year.period.from <= on && on <= year.period.to;
            for k in year.kinds.values() {
                if !kind_accumulates(&k.kind) && !current {
                    continue;
                }
                let t = by_kind.entry(&k.kind).or_insert_with(|| KindTotal {
                    kind: k.kind.clone(),
                    kind_label: k.kind_label.clone(),
                    balance: FractionalDays::ZERO,
                    deferred_martial: FractionalDays::ZERO,
                    advance: FractionalDays::ZERO,
                });
                t.balance += k.balance;
                t.deferred_martial += k.deferred_martial;
            }
        }

        let mut totals: Vec<KindTotal> = by_kind.into_values().collect();
        for t in &mut totals {
            if t.balance.is_negative() {
                t.advance = -t.balance;
            }
        }
        totals.sort_by_key(|t| {
            let kind = BalanceKind::parse(&t.kind);
            (kind.is_none(), kind)
        });
        totals
    }

    /// The years by the start date, a working year before a calendar year that starts with it; a
    /// calendar year without a leave is left out.
    fn into_balances(self) -> Vec<YearBalance> {
        let balance = |year: Year, calendar: bool| YearBalance {
            from: year.period.from,
            to: year.period.to,
            excluded: year.period.excluded,
            counted: year.counted,
            kinds: year.kinds.into_values().collect(),
            calendar,
        };
        let mut out: Vec<YearBalance> = self
            .working
            .into_iter()
            .map(|y| balance(y, false))
            .chain(
                self.calendar
                    .into_iter()
                    .filter(|y| !y.kinds.is_empty())
                    .map(|y| balance(y, true)),
            )
            .collect();
        out.sort_by_key(|y| (y.from, y.calendar));
        out
    }
}
