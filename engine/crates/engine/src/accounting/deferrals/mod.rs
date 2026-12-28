//! «Розподіл у часі»: the object of a deferred expense or deferred income, the subconto of 39
//! «Витрати майбутніх періодів» and of 69 «Доходи майбутніх періодів».
//!
//! This module holds the part that belongs to the format of epoch 9: the subconto kind and its
//! catalog. An account with entries keeps its subconto kinds (`engine.chart_attributes_frozen`): a
//! kind added after the launch would not reach the databases where 39 and 69 already have entries.
//! So the kind is in the chart of e9, and every entry on these accounts can name its object from
//! the first day. The card ([`DeferralData`]) holds the schedule: the first share, the number of
//! months and the method (equal shares by months or by calendar days), and the account that takes
//! the shares. The closing step of the module of closing posts them; the amount is the balance of
//! the object, not a field of the card. The keys added after the freeze are optional: a card
//! without them reads as before, with equal shares by months and no account.
//!
//! The balance sheet reads the schedule: the part of 39 to be written off later than twelve months
//! after the balance date is a non-current asset, line 1090; the rest stays in the current assets,
//! line 1170 (1190 of form № 1-мс). No entry is made for it ([`WriteOffSchedule::non_current`]).
//!
//! Norms: НП(С)БО 16 п. 6, 7: an expense is recognized in the period of the income it serves, and
//! an expense paid ahead is kept as a deferred expense (unverified: the wording of п. 7); НП(С)БО
//! 15 п. 5, 6: income received ahead is deferred income (unverified); НП(С)БО 1 розд. I п. 3: a
//! current asset is to be used within the operating cycle or twelve months of the balance date,
//! every other asset is non-current; 69 is in line 1665.

use kernel::{Amount, Date, Exact, Period, Rounding, dates};

use crate::acc;
use crate::accounting::kinds::{Division, ExpenseItem, Item};
use crate::analytics::CostAddress;
use crate::app::CoreBuilder;
use crate::core_catalogs::data_error;
use crate::error::{FieldError, Result};
use crate::meta::{CatalogTypeMeta, ChoiceParam, FieldMeta};
use crate::platform::meta::sections::Visibility;
use crate::posting::PostingReads;
use crate::typed::{CardDraft, CatalogFields, CatalogInvariants, FieldEnum, FieldSet};

/// The code of the catalog of deferral objects (also the subconto kind of 39 and 69).
pub const DEFERRAL: &str = "deferral";

crate::catalog_kind!(
    /// «Об'єкт розподілу в часі»: a deferred expense (39) or a deferred income (69) with its
    /// schedule.
    pub Deferral = DEFERRAL
);

/// The longest schedule of a card, in months (50 years): a longer one is a slip of the keyboard.
const MAX_MONTHS: i64 = 600;

/// How the shares of a schedule are measured.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOffMethod {
    /// An equal share for every month, whatever day of the month the schedule starts on.
    #[value(code = "MONTHS", label = "Рівними частками за місяцями")]
    Months,
    /// By calendar days: the first and the last month take the days of the schedule in them.
    #[value(code = "DAYS", label = "За календарними днями")]
    Days,
}

/// The accounts that take the shares: the expenses for 39, the income for 69.
const RECOGNITION_ACCOUNTS: &[&str] = &[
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

/// «Рахунок списання» of a deferral object.
fn recognition_address(f: FieldMeta) -> FieldMeta {
    f.address_account(|a| {
        a.hint("Для витрат майбутніх періодів — 23, 91, 92, 93 або 94; для доходів — 70, 71, 73 або 74")
            .choice(
                ChoiceParam::values(crate::meta::ACCOUNT_PARAM, RECOGNITION_ACCOUNTS)
                    .message("Рахунок «{value}» не підходить: оберіть рахунок витрат (23, 91–94) або доходів (70, 71, 73, 74)"),
            )
            .choice(
                ChoiceParam::value(crate::meta::LEAF_PARAM, serde_json::json!(true))
                    .message("Рахунок {value} має субрахунки — оберіть субрахунок"),
            )
    })
    .address_part::<ExpenseItem>("Стаття витрат", |p| {
        p.hint("Якщо не заповнено — стаття, за якою витрату записано на рахунок 39")
            .choice(
                ChoiceParam::is_group(false)
                    .message("«{value}» — група статей витрат, оберіть статтю"),
            )
    })
    .address_part::<Division>("Підрозділ", |p| p.hint("Лише для рахунків 23 і 91"))
    .address_part::<Item>("Продукція", |p| p.hint("Лише для рахунку 23"))
}

/// The card of a deferral object (`deferral.data`): its schedule and the account of the shares.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct DeferralData {
    /// Any day of the month of the first share; the first day of the schedule by days.
    #[field(
        label = "Списання з",
        hint = "Місяць, за який списують (визнають) першу частку; за календарними днями — перший день строку",
        summary
    )]
    pub write_off_start: Option<Date>,
    #[field(
        label = "Строк списання, міс.",
        hint = "Кількість місяців, на які розподілено суму. За ним баланс відносить до необоротних активів частину, яку спишуть пізніше ніж через 12 місяців після дати балансу",
        summary
    )]
    pub write_off_months: Option<i64>,
    /// Blank: [`WriteOffMethod::Months`].
    #[field(
        label = "Спосіб розподілу",
        hint = "Не заповнено — рівними частками за місяцями"
    )]
    pub write_off_method: Option<WriteOffMethod>,
    /// The account that takes the shares; without it the closing step only warns.
    #[field(label = "Рахунок списання", meta = recognition_address)]
    pub recognition: Option<CostAddress>,
}
crate::typed_catalog!(Deferral => DeferralData);

/// An even schedule of a card. Its units are months or calendar days ([`WriteOffMethod`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOffSchedule {
    /// A share for every month from `first`, written off on its last day.
    Months { first: Period, months: i32 },
    /// A share for every day from `from` up to the day before `end`.
    Days { from: Date, end: Date },
}

impl WriteOffSchedule {
    /// The schedule of a card; `None` while the card does not give both its start and its length.
    pub fn of(card: &DeferralData) -> Option<Self> {
        // More months than an `i32` holds is no schedule: the card takes up to `MAX_MONTHS`.
        let Ok(months) = i32::try_from(card.write_off_months?) else {
            return None;
        };
        if months <= 0 {
            return None;
        }
        let start = card.write_off_start?;
        Some(match card.write_off_method {
            None | Some(WriteOffMethod::Months) => WriteOffSchedule::Months {
                first: Period::of(start),
                months,
            },
            Some(WriteOffMethod::Days) => WriteOffSchedule::Days {
                from: start,
                end: dates::add_months(start, months),
            },
        })
    }

    /// The length of the schedule in its units.
    pub fn whole(self) -> i64 {
        match self {
            WriteOffSchedule::Months { months, .. } => months.into(),
            WriteOffSchedule::Days { from, end } => (end - from).num_days(),
        }
    }

    /// The units of the schedule still ahead at the end of `date`: the months that end after it, or
    /// the days after it.
    pub fn left_after(self, date: Date) -> i64 {
        match self {
            WriteOffSchedule::Months { first, months } => {
                let of_date = Period::of(date);
                let next = if of_date.last_day() > date {
                    of_date
                } else {
                    of_date.next()
                };
                let passed = first.months_until(next).max(0);
                (months - passed).max(0).into()
            }
            WriteOffSchedule::Days { from, end } => {
                let next = dates::next_day(date).max(from);
                (end - next).num_days().max(0)
            }
        }
    }

    /// The part of `balance` to be written off later than twelve months after the balance date
    /// `date` (НП(С)БО 1 розд. I п. 3): the balance is spread evenly over the units still ahead. A
    /// schedule that is over leaves nothing to a later year.
    pub fn non_current(self, balance: Amount, date: Date) -> Amount {
        let ahead = self.left_after(date);
        // The last day of a month stays the last day of the month a year later (28.02 → 29.02).
        let year_later = dates::add_years(date, 1);
        let year_later = if Period::of(date).last_day() == date {
            Period::of(year_later).last_day()
        } else {
            year_later
        };
        let later = self.left_after(year_later);
        if later == 0 {
            return Amount::ZERO;
        }
        (Exact::from(balance) * Exact::new(later.into()))
            .checked_div(Exact::new(ahead.into()))
            // saturate: `ahead` is not less than `later`, which is positive here
            .unwrap_or(Exact::ZERO)
            .round(Rounding::Kopeck)
    }
}

/// The schedule of a card: both parts or none, a whole number of months.
impl CatalogInvariants for Deferral {
    type Reading = CardDraft<Deferral>;

    fn check(
        card: &Self::Reading,
        _ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = <DeferralData as FieldSet>::F;
        let d = &card.data;
        if d.write_off_months
            .is_some_and(|m| !(1..=MAX_MONTHS).contains(&m))
        {
            errors.push(data_error(
                f.write_off_months,
                format!("Строк списання — від 1 до {MAX_MONTHS} місяців"),
            ));
        }
        match (d.write_off_start, d.write_off_months) {
            (Some(_), None) => errors.push(data_error(
                f.write_off_months,
                "Вкажіть строк списання: без нього графіка немає",
            )),
            (None, Some(_)) => errors.push(data_error(
                f.write_off_start,
                "Вкажіть місяць, з якого починається списання",
            )),
            (Some(_), Some(_)) | (None, None) => {}
        }
        Ok(())
    }
}

/// Registers the catalog and the subconto kind (after the subconto kinds of the core catalogs,
/// `catalogs::register`).
pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.catalog(
        CatalogTypeMeta::of(
            DEFERRAL,
            "Об'єкт розподілу в часі",
            "Об'єкти розподілу в часі",
        )
        // An object in the books of one organization, like a non-current asset: the schedule writes
        // the entries of that organization.
        .org_scoped()
        .data_of::<DeferralData>()
        // 39 and 69 are articles of the balance sheet of a legal entity (НП(С)БО 1)
        .applies(Visibility::legal_entity()),
    )
    .typed::<Deferral>()
    .invariants();
    // A balance per object: the amount not yet written off or recognized. The mirror «balance of 39
    // / 69 per object = amount − the shares of the schedule» (Т1) is checked against it.
    app.subconto_kind(
        DEFERRAL,
        "Об'єкти розподілу в часі",
        Some(DEFERRAL),
        crate::app::SubcontoMode::BalanceAndTurnover,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounting::chart::subconto::Analytics;
    use crate::accounting::chart::{ChartAccount, acc};

    fn card(start: Date, months: i64, method: Option<WriteOffMethod>) -> DeferralData {
        DeferralData {
            write_off_start: Some(start),
            write_off_months: Some(months),
            write_off_method: method,
            recognition: None,
        }
    }

    /// 15.12.2026 – 14.12.2027 is 365 days: 17 of them in December, 14 in the last month.
    #[test]
    fn a_schedule_by_days_counts_the_days_of_every_month() {
        let s = WriteOffSchedule::of(&card(
            kernel::date!(2026, 12, 15),
            12,
            Some(WriteOffMethod::Days),
        ))
        .unwrap();
        assert_eq!(s.whole(), 365);
        assert_eq!(s.left_after(kernel::date!(2026, 11, 30)), 365);
        assert_eq!(s.left_after(kernel::date!(2026, 12, 31)), 365 - 17);
        assert_eq!(s.left_after(kernel::date!(2027, 11, 30)), 14);
        assert_eq!(s.left_after(kernel::date!(2027, 12, 31)), 0);
    }

    /// НП(С)БО 1 розд. I п. 3: 36 000 for 36 months from December 2026 leave 35 000 on 31.12.2026;
    /// 12 of the 35 months ahead end by 31.12.2027, the other 23 are non-current.
    #[test]
    fn the_part_beyond_twelve_months_is_non_current() {
        let uah = |v: i64| Amount::from_int(v);
        let s = WriteOffSchedule::of(&card(kernel::date!(2026, 12, 1), 36, None)).unwrap();
        let at = |balance, date| s.non_current(balance, date);
        assert_eq!(at(uah(35_000), kernel::date!(2026, 12, 31)), uah(23_000));
        // A balance date inside a month: December 2026 is still ahead, 12 months of 36 end by
        // 15.12.2027.
        assert_eq!(at(uah(36_000), kernel::date!(2026, 12, 15)), uah(24_000));
        assert_eq!(at(uah(23_000), kernel::date!(2027, 12, 31)), uah(11_000));
        // 11 months ahead: all of the balance is current
        assert_eq!(at(uah(11_000), kernel::date!(2028, 12, 31)), Amount::ZERO);
        // the schedule is over
        assert_eq!(at(uah(500), kernel::date!(2030, 1, 31)), Amount::ZERO);
        // Before the start of the schedule: March 2027 – February 2029, 10 months of 24 by
        // 31.12.2027.
        let later = WriteOffSchedule::Months {
            first: kernel::period!(2027, 3),
            months: 24,
        };
        assert_eq!(
            later.non_current(uah(24_000), kernel::date!(2026, 12, 31)),
            uah(14_000)
        );
        // The last day of February of a common year and of a leap year.
        let leap = WriteOffSchedule::Months {
            first: kernel::period!(2027, 3),
            months: 13,
        };
        assert_eq!(
            leap.non_current(uah(13_000), kernel::date!(2027, 2, 28)),
            uah(1_000)
        );
    }

    /// The kind is on 39 after its expense item and alone on 69, optional on both: entries in older
    /// databases name no object, and a kind can only be appended to an account with entries
    /// (`engine.chart_attributes_frozen`).
    #[test]
    fn the_deferral_is_the_subconto_of_39_and_69() {
        fn kinds<A: Analytics>(_: &ChartAccount<A>) -> &'static [&'static str] {
            A::KINDS
        }
        assert_eq!(kinds(&acc::PREPAID_EXPENSES), ["expense_item", DEFERRAL]);
        assert_eq!(kinds(&acc::DEFERRED_INCOME), [DEFERRAL]);
    }
}
