//! The month of a lessor's operating lease: the income that the closing recognizes beside the acts
//! ([`crate::domain::lessor_income`]) and the VAT of the rent paid that the income closes on 643.
//!
//! The VAT is no income (НП(С)БО 15 п. 6 пп. 6.1), and the straight-line recognition is no first
//! event (п. 187.1 ПКУ). The payment has booked Дт 643 Кт 641 already, so with the services supplied
//! the step books Дт 377 Кт 713 and Дт 713 Кт 643 of that VAT. A month with neither a payment nor an
//! act has no liabilities, and the step says so: the act of the month is what brings them.

use chrono::NaiveDate;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::dates::prev_day;
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::fixed_through;
use module_sdk_ledger::typed::Kind;

use crate::domain::lessor_income::{self, RentThrough, TaxedReceipt};
use crate::domain::rent_month::paid_for_months;
use crate::domain::schedule::Row as SchedRow;
use crate::domain::straight_line::straight_line_through;
use crate::model::at::At;
use crate::model::changed_rules::OPERATING_LEASE_VAT;
use crate::model::contract::FinContract;
use crate::queries::lease_vat::LeaseVat;
use crate::queries::lessor_books::{Act, LessorBooks, Receipt};
use crate::queries::timeline::Timeline;
use crate::rules::notices::FinanceNotice;

/// What the step books for a month.
pub struct LessorMonth {
    /// The income without VAT, in the currency of the contract: negative when a late act recognizes
    /// what the step had accrued.
    pub income: Amount,
    /// The rent paid and supplied, with its VAT, hryvnias.
    pub earned: TaxedReceipt,
    pub notices: Vec<Notice>,
}

/// The rent of the contract by its schedule and term.
struct Rent<'a> {
    rows: &'a [SchedRow],
    term: (NaiveDate, NaiveDate),
    vat: Option<&'a LeaseVat>,
}

impl Rent<'_> {
    /// The rent of a payment of the schedule, with VAT or without it.
    fn of_row(&self, row: &SchedRow, with_vat: bool) -> Amount {
        match self.vat {
            Some(vat) if with_vat => vat.of_row(row).gross().amount(),
            Some(vat) => vat.of_row(row).net().amount(),
            None => row.principal,
        }
    }

    /// The rent through `to` counted from the end of `after`, with VAT or without it.
    fn through(&self, after: Option<NaiveDate>, to: NaiveDate, with_vat: bool) -> RentThrough {
        let rows: Vec<(NaiveDate, Amount)> = self
            .rows
            .iter()
            .map(|r| (r.date, self.of_row(r, with_vat)))
            .collect();
        let due = |day: NaiveDate| -> Amount {
            let due = rows.iter().filter(|(date, _)| *date <= day);
            due.map(|(_, amount)| *amount).sum()
        };
        let for_months = |day| paid_for_months(&rows, self.term, day);
        let total: Amount = rows.iter().map(|(_, amount)| *amount).sum();
        let straight = |day| straight_line_through(total, self.term.0, self.term.1, day);
        let before = match after {
            // The former rule recognized everything through this day.
            Some(day) if day >= to => return RentThrough::default(),
            Some(day) => RentThrough {
                straight: straight(day),
                scheduled: due(day),
                for_months: for_months(day),
            },
            None => RentThrough::default(),
        };
        RentThrough {
            straight: straight(to) - before.straight,
            scheduled: due(to) - before.scheduled,
            for_months: for_months(to) - before.for_months,
        }
    }
}

/// The month `period` of the contract `c` with the schedule `rows` and the term `term`; `vat` is the
/// VAT of the rent, if it holds any.
pub fn of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    c: &FinContract,
    rows: &[SchedRow],
    term: (NaiveDate, NaiveDate),
    vat: Option<&LeaseVat>,
    period: Period,
) -> Result<LessorMonth> {
    let books = LessorBooks::of(ctx, c)?;
    let rent = Rent { rows, term, vat };
    let (last, before) = (period.last_day(), prev_day(period.first_day()));
    let after = books.counted_after()?;
    let mut notices = Vec::new();

    // A month that the former rule closed is closed again by the former rule.
    let acts = if after.is_some_and(|day| last <= day) {
        Vec::new()
    } else {
        books.acts(after, Some(last))?
    };
    let by_step = |day: NaiveDate| {
        let recognized: Amount = acts
            .iter()
            .filter(|a| a.date <= day)
            .map(|a| if vat.is_some() { a.net } else { a.gross })
            .sum();
        rent.through(after, day, false).by_step(recognized)
    };
    let income = if after.is_some_and(|day| last <= day) {
        rent.through(None, last, false).straight - rent.through(None, before, false).straight
    } else {
        by_step(last) - by_step(before)
    };

    let mut earned = TaxedReceipt {
        gross: Amount::ZERO,
        vat: Amount::ZERO,
    };
    if let Some(vat) = vat {
        let paid = VatMonth {
            c,
            vat,
            rent: &rent,
            acts: &acts,
            since: books.vat_counted_after()?,
            ahead: books.paid_ahead()?,
            receipts: books.receipts(None, Some(last), None)?,
        };
        earned = paid.earned(before, last);
        notices.extend(paid.missing_event(period));
        // The present rule acts on the last day of the month, so this is its first month.
        let fixed = fixed_through(ctx, &c.org, &OPERATING_LEASE_VAT)?;
        if let Some(day) = fixed.filter(|day| *day >= before) {
            notices.extend(closed_with_vat(&books, c, vat, day)?);
        }
    }
    if let Some(day) = after.filter(|day| *day >= before && *day < last) {
        notices.extend(recognized_twice(&books, c, vat, day)?);
    }
    Ok(LessorMonth {
        income,
        earned,
        notices,
    })
}

/// The books started inside the term, and the schedule names no rent for the months before them. The
/// income is the sum of the schedule in equal shares over the whole term, so a schedule of the rest
/// alone gives less than a month earns. One with free months at its start looks the same, so it is
/// named only in the first month of the books and in the month of a new schedule.
pub fn schedule_from_later(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    c: &FinContract,
    schedule: &Timeline,
    term: (NaiveDate, NaiveDate),
    period: Period,
) -> Result<Option<Notice>> {
    let books = LessorBooks::of(ctx, c)?;
    let Some(day) = books.before_books()?.filter(|day| *day >= term.0) else {
        return Ok(None);
    };
    let new = schedule
        .versions
        .iter()
        .any(|v| Period::of(v.date) == period);
    if !new && period != Period::of(day).next() {
        return Ok(None);
    }
    let rows: Vec<_> = schedule
        .rows
        .iter()
        .map(|r| (r.date, r.principal))
        .collect();
    if rows.is_empty() || !paid_for_months(&rows, term, day).is_zero() {
        return Ok(None);
    }
    Ok(Some(
        Notice::new(
            FinanceNotice::LeaseScheduleFromLater,
            format!(
                "Графік за договором {} починається пізніше за договір: платежів за місяці до початку обліку в ньому немає, тож дохід місяця розраховано не від усієї оренди. Внесіть графік повністю",
                c.title()
            ),
        )
        .cause("Дохід визнається рівними частками протягом строку оренди: сума всіх платежів графіка ділиться на весь строк договору. Якщо внести лише платежі, що лишилися, частка місяця занижена, і закриття зменшує дохід, який визнали акти")
        .link(Link::Catalog {
            catalog_type: Contract::CODE.to_string(),
            id: c.id,
        }),
    ))
}

/// The rent received after the day `since` ([`LessorBooks::vat_counted_after`]), with the advance it
/// left, that an act of `date` would charge again; zero if nothing stops the act. Of a VAT payer
/// (`taxed`) it is the rent that charged liabilities, whatever its date; an advance alone stops only
/// such an act.
fn rent_received(
    books: &LessorBooks<'_>,
    taxed: bool,
    since: Option<NaiveDate>,
    date: NaiveDate,
) -> Result<Amount> {
    let received = books.receipts(since, None, None)?;
    if taxed {
        // The rest of a payment paid the debt of the months before, which the rent supplied after that
        // day leaves out.
        let charged: Amount = received
            .iter()
            .filter_map(|r| r.taxed)
            .map(|part| part.gross)
            .sum();
        return Ok(charged + books.paid_ahead()?.charged().gross);
    }
    let paid: Amount = received
        .iter()
        .filter(|r| r.taxed.is_some() || r.date <= date)
        .map(|r| r.paid)
        .sum();
    if paid.is_zero() {
        return Ok(paid);
    }
    // A debt of the months before is paid first; an advance adds to the payments.
    Ok((paid - books.brought_forward()?).max_of(Amount::ZERO))
}

/// Why the act of the month of `date` may not be entered; `None` if it may. The rent of the month
/// was received on the account of the contract already: the closing recognizes its income and its
/// VAT was charged on the payment, so the act on 361 would charge them again and leave two debts.
/// Rent that a VAT payer received without liabilities (an earlier version of the program charged none)
/// does not stop the act: the act charges them. The rent of the month may be paid later than the act
/// is dated: such a payment counts when it charged liabilities.
pub fn act_refusal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    c: &FinContract,
    date: NaiveDate,
) -> Result<Option<String>> {
    let (Some(start), Some(end)) = (c.terms.start, c.terms.maturity) else {
        return Ok(None);
    };
    let books = LessorBooks::of(ctx, c)?;
    let since = books.vat_counted_after()?;
    let vat = LeaseVat::of(ctx, c, date)?;
    let paid = rent_received(&books, vat.is_some(), since, date)?;
    if paid.is_zero() {
        return Ok(None);
    }
    let rows = Timeline::load(ctx, c, At::end_of(date))?.rows;
    let rent = Rent {
        rows: &rows,
        term: (start, end),
        vat: vat.as_ref(),
    };
    let before = prev_day(Period::of(date).first_day());
    let ahead = paid - rent.through(since, before, true).supplied();
    Ok(ahead.is_positive().then(|| {
        format!(
            "За договором {} орендну плату за цей місяць уже одержано операцією «Орендна плата від орендаря» ({}): дохід і ПДВ за нею відобразить закриття місяця, а акт відобразив би їх удруге. Якщо акт складено, змініть у надходженні вид операції на «Оплата від покупця», проведіть акт і перепроведіть надходження; якщо ні, акта за оренду не вводьте. Якщо оренду одержано до початку обліку в програмі, акта не вводьте або покажіть аванс у «Введенні залишків» на 681. Інші послуги орендареві введіть з іншим рахунком доходу в рядку, наприклад 703, або за окремим договором",
            c.title(),
            format::money(ahead)
        )
    }))
}

/// The VAT of the rent of a contract through a month.
struct VatMonth<'a> {
    c: &'a FinContract,
    vat: &'a LeaseVat,
    rent: &'a Rent<'a>,
    acts: &'a [Act],
    /// The day after which the VAT is counted ([`LessorBooks::vat_counted_after`]).
    since: Option<NaiveDate>,
    /// The rent paid ahead by that day ([`LessorBooks::paid_ahead`]): the first months are supplied
    /// against it.
    ahead: TaxedReceipt,
    receipts: Vec<Receipt>,
}

impl VatMonth<'_> {
    /// The taxed receipts through `day`.
    fn taxed(&self, day: NaiveDate) -> impl Iterator<Item = TaxedReceipt> + '_ {
        self.receipts
            .iter()
            .filter(move |r| r.date <= day)
            .filter_map(|r| r.taxed)
    }

    /// The rent paid that the services from the end of `before` through `last` earned.
    fn earned(&self, before: NaiveDate, last: NaiveDate) -> TaxedReceipt {
        let through = |day| {
            let supplied = self.rent.through(self.since, day, true).supplied();
            lessor_income::earned(std::iter::once(self.ahead).chain(self.taxed(day)), supplied)
        };
        let (was, now) = (through(before), through(last));
        TaxedReceipt {
            gross: now.gross - was.gross,
            vat: now.vat - was.vat,
        }
    }

    /// The month has rent that neither a payment nor an act has brought liabilities on.
    fn missing_event(&self, period: Period) -> Option<Notice> {
        let (first, last) = (period.first_day(), period.last_day());
        if first > self.rent.term.1 {
            return None;
        }
        let rent = self.rent.through(self.since, last, true);
        let taxed: Amount = self.taxed(last).map(|r| r.gross).sum();
        let acts: Amount = self
            .acts
            .iter()
            .filter(|a| self.since.is_none_or(|day| a.date > day))
            .map(|a| a.gross)
            .sum();
        let covered = taxed + acts + self.ahead.charged().gross;

        let quiet = !self.receipts.iter().any(|r| r.date >= first)
            && !self.acts.iter().any(|a| a.date >= first);
        let due = if quiet {
            rent.straight
        } else {
            rent.straight.min_of(rent.scheduled)
        };
        if covered >= due {
            return None;
        }

        let month = rent.straight
            - self
                .rent
                .through(self.since, prev_day(first), true)
                .straight;
        let gross = (rent.straight - covered).min_of(month);
        let vat = self.vat.in_money(gross);
        Some(
            Notice::new(
                FinanceNotice::LeaseVatEventMissing,
                format!(
                    "{}: за договором {} немає ні акта за оренду, ні оплати на {} — податкових зобов'язань з ПДВ {} не нараховано",
                    format::period_title(period),
                    self.c.title(),
                    format::money(gross),
                    format::money(vat),
                ),
            )
            .cause("Рівномірне визнання доходу — не перша подія. Зобов'язання виникають на дату оплати чи акта, що засвідчує надану послугу (п. 187.1 ПКУ). Безоплатний за договором місяць програма не оцінює: чи потрібні за нього зобов'язання, визначте самі")
            .link(Link::Catalog {
                catalog_type: Contract::CODE.to_string(),
                id: self.c.id,
            }),
        )
    }
}

/// The rent that both the acts and the step recognized through `day`, in the prices of the contract:
/// the former step took them as they are, with the VAT or without it.
fn twice_through(
    books: &LessorBooks<'_>,
    vat: Option<&LeaseVat>,
    day: NaiveDate,
) -> Result<Amount> {
    let by_step: Amount = books
        .recognized_by_step(day)?
        .iter()
        .map(|(_, amount)| *amount)
        .sum();
    let net = vat.is_some_and(LeaseVat::on_top);
    let by_acts: Amount = books
        .acts(None, Some(day))?
        .iter()
        .map(|a| if net { a.net } else { a.gross })
        .sum();
    Ok(by_step.min_of(by_acts).max_of(Amount::ZERO))
}

/// The months closed by the former rule recognized the rent with its VAT: named once, in the first
/// month of the present rule. Prices without VAT held none, and what the acts recognized too is
/// taken back whole ([`recognized_twice`]).
fn closed_with_vat(
    books: &LessorBooks<'_>,
    c: &FinContract,
    vat: &LeaseVat,
    day: NaiveDate,
) -> Result<Option<Notice>> {
    if vat.on_top() {
        return Ok(None);
    }
    let closed = books.recognized_by_step(day)?;
    let recognized: Amount = closed.iter().map(|(_, amount)| *amount).sum();
    let gross = recognized - twice_through(books, Some(vat), day)?;
    let (Some((from, _)), Some((to, _)), true) =
        (closed.first(), closed.last(), gross.is_positive())
    else {
        return Ok(None);
    };
    let held = vat.in_money(gross);
    Ok(Some(
        Notice::new(
            FinanceNotice::LeaseIncomeWithVat,
            format!(
                "За договором {} закриття до оновлення визнало дохід від оренди разом з ПДВ: {} за {}, з них ПДВ {}. Закриті місяці програма не змінила",
                c.title(),
                format::money(gross),
                months(*from, *to),
                format::money(held),
            ),
        )
        .cause(format!(
            "Сума ПДВ доходом не визнається (НП(С)БО 15 п. 6 пп. 6.1). З цього місяця закриття визнає дохід без ПДВ. Якщо ПДВ за ці місяці ви не вилучали з доходу, введіть у цьому місяці ручну операцію на {}: Дт 713 Кт 643 з орендарем і договором, коли зобов'язання вже нараховано (Дт 643 Кт 641), або Дт 713 Кт 641 «ПДВ», коли їх не нараховано, — тоді складіть податкові накладні й подайте уточнюючий розрахунок. Для місяців минулого року замість 713 — рахунок 441 (442)",
            format::money(held)
        )),
    ))
}

/// The months closed by the former rule recognized the rent twice, by the acts and by the step.
fn recognized_twice(
    books: &LessorBooks<'_>,
    c: &FinContract,
    vat: Option<&LeaseVat>,
    day: NaiveDate,
) -> Result<Option<Notice>> {
    let twice = twice_through(books, vat, day)?;
    if !twice.is_positive() {
        return Ok(None);
    }
    Ok(Some(
        Notice::new(
            FinanceNotice::LeaseIncomeTwice,
            format!(
                "За договором {} до оновлення дохід від оренди {} визнано двічі: актами і закриттям (Дт {} Кт {}). Закриті місяці програма не змінила",
                c.title(),
                format::money(twice),
                c.account(),
                LessorBooks::income_account(c),
            ),
        )
        .cause(format!(
            "Дохід визнається один раз, у періоді, коли надано послугу (НП(С)БО 15 п. 5, 8). З цього місяця закриття визнає лише те, чого не визнали акти. Введіть у цьому місяці ручну операцію сторно зайвого доходу закриття: Дт {} Кт {} на {} з мінусом, з орендарем і договором. Для місяців минулого року замість рахунку доходу — 441 (442)",
            c.account(),
            LessorBooks::income_account(c),
            format::money(twice),
        )),
    ))
}

/// «жовтень 2026» or «жовтень 2026 – листопад 2026».
fn months(from: NaiveDate, to: NaiveDate) -> String {
    let (from, to) = (Period::of(from), Period::of(to));
    let title = |p| format::period_title(p).to_lowercase();
    if from == to {
        title(from)
    } else {
        format!("{} – {}", title(from), title(to))
    }
}
