//! Closing step 14 `finance.lease_straight_line`: for operating leases, the payments of the term
//! are recognized evenly by months (НП(С)БО 14 розд. II, III: прямолінійний метод), incomplete
//! months by days: Дт 92/93/91/23 Кт 685 (lessee), Дт 377 Кт 713 (lessor). It runs before the cost
//! calculation (32) and the closing to 79 (70).
//!
//! The rent of a lessor that is a VAT payer is recognized without VAT ([`LeaseVat`]). The lessee's VAT
//! of the month goes to 644, where it waits for the tax invoice of the lessor. The lessor's income is
//! what the acts of the services leave, and it closes on 643 the VAT of the rent paid
//! ([`crate::queries::lessor_month`]).
//!
//! For a contract in a foreign currency, the month's share is in the currency of the contract. Its
//! hryvnias come first from the advance paid under the contract, at the rates of the advances in
//! their sequence (НП(С)БО 21 п. 6 абз. 1, for the lessor абз. 2, [`take_oldest`]); the rest is at
//! the NBU rate of the last day of the month, the date on which the expense (income) is recognized
//! (п. 5). The entry carries the amount in the currency on the settlement account (685 / 377 are
//! currency accounts, Інструкція № 291 вступ до класу 3). The remaining debt is a monetary item:
//! the step `fx_revaluation` revalues it at the balance date, and a payment settles it with its
//! exchange difference (п. 7 «а», п. 8). The advance is not revalued (п. 7 «б»). A contract in a
//! currency on a non-currency account, or without the rate of the day, is an error of the step:
//! dollars are never posted as hryvnias.

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::closing::{accounting_start, kept_by_month};
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::format;
use module_sdk_ledger::fx::fx_rate_on;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, FxRate, Valued};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Account;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::vat::balance_kind::{self, Kind643};

use crate::domain::advance::take_oldest;
use crate::domain::schedule::Row as SchedRow;
use crate::domain::straight_line::straight_line_through;
use crate::model::at::At;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;
use crate::queries::lease_settlement::{LeaseParty, advance_layers, position, sub_filter};
use crate::queries::lease_vat::LeaseVat;
use crate::queries::lessor_books::LessorBooks;
use crate::queries::lessor_month;
use crate::queries::timeline::Timeline;
use crate::rules::notices::FinanceNotice;

/// Code of the step.
pub const LEASE_STEP: &str = "finance.lease_straight_line";

pub struct LeaseStep;

impl ClosingStep for LeaseStep {
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        LEASE_STEP
    }
    fn label(&self) -> &str {
        "Операційна оренда: рівномірне визнання витрат і доходів"
    }
    fn order(&self) -> u32 {
        14
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }
    fn posts_to(&self) -> &[&str] {
        const {
            &[
                acc::PRODUCTION.code(),
                acc::OVERHEADS.code(),
                acc::ADMINISTRATIVE_EXPENSES.code(),
                acc::SELLING_EXPENSES.code(),
                acc::OTHER_OPERATING_EXPENSES.code(),
                acc::TAX_LIABILITIES.code(),
                acc::TAX_CREDIT.code(),
                acc::OTHER_CREDITORS.code(),
                acc::OTHER_DEBTORS.code(),
                acc::OPERATING_LEASE_INCOME.code(),
            ]
        }
    }

    fn registers(&self) -> &[&str] {
        &[module_sdk_ledger::vat::VAT_EVENTS]
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let date = period.last_day();
        let at = At::end_of(date);
        let chart = read.chart()?;
        let mut out = StepOutcome::default();
        // The month before stays closed by a former calculation of the step.
        let keeps_former =
            period.month() > 1 && kept_by_month(&read, org, LEASE_STEP, period.prev())?.is_some();
        for c in contract::of_org(&read, org)? {
            if !c.kind.is_operating_lease() {
                continue;
            }
            let (Some(start), Some(end)) = (c.terms.start, c.terms.maturity) else {
                continue;
            };
            let Some(party) = LeaseParty::of(c.kind) else {
                continue;
            };
            // An act of the last months may come after the term: the lessor's income is squared then.
            if date < start || (party == LeaseParty::Lessee && period.first_day() > end) {
                continue;
            }
            let tl = Timeline::load(&read, &c, at)?;
            let vat = LeaseVat::of(&read, &c, date)?;
            let amount = match party {
                LeaseParty::Lessee => {
                    let rent = LesseeRent {
                        c: &c,
                        rows: &tl.rows,
                        term: (start, end),
                        vat,
                    };
                    if keeps_former {
                        let earlier = earlier_months(&read, &rent, period)?;
                        earlier_entry(&read, &chart, &c, (earlier, period), &mut out)?;
                    }
                    rent.month(&chart, period, &mut out)?
                }
                LeaseParty::Lessor => {
                    let later =
                        lessor_month::schedule_from_later(&read, &c, &tl, (start, end), period)?;
                    out.diagnostics.extend(later.map(Diagnostic::from));
                    lessor_month(&read, &c, &tl.rows, (start, end), vat, period, &mut out)?
                }
            };
            if amount.is_zero() {
                continue;
            }
            if !c.is_foreign() {
                out.movements.entry(lease_entry(
                    &read,
                    &chart,
                    &c,
                    &Part::hryvnias(amount),
                    date,
                )?);
                continue;
            }
            match foreign_parts(&read, &chart, &c, c.cur(amount), date)? {
                Ok(parts) => {
                    for part in &parts {
                        out.movements
                            .entry(lease_entry(&read, &chart, &c, part, date)?);
                    }
                }
                Err(d) => out.diagnostics.push(d),
            }
        }
        out.skipped = out.movements.is_empty() && out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The rent of a lessee by the schedule and the term of its contract.
struct LesseeRent<'a> {
    c: &'a FinContract,
    rows: &'a [SchedRow],
    term: (NaiveDate, NaiveDate),
    vat: Option<LeaseVat>,
}

impl LesseeRent<'_> {
    /// The expense through `day` in equal shares since the beginning of the contract, without VAT.
    fn through(&self, day: NaiveDate) -> Amount {
        let total: Amount = match &self.vat {
            Some(vat) => vat.net_total(self.rows),
            None => self.rows.iter().map(|r| r.principal).sum(),
        };
        straight_line_through(total, self.term.0, self.term.1, day)
    }

    /// The expense of the month `period`; the VAT of its services is written to `out`.
    fn month(&self, chart: &Chart, period: Period, out: &mut StepOutcome) -> Result<Amount> {
        if let Some(vat) = &self.vat {
            let services = vat.services_of(self.rows, self.term, period);
            if services.0.is_positive() {
                out.movements.entry(vat_entry(chart, self.c, services.1)?);
                out.movements.movement(vat.services(self.c, services));
            }
        }
        let before = if period.first_day() <= self.term.0 {
            Amount::ZERO
        } else {
            self.through(kernel::dates::prev_day(period.first_day()))
        };
        Ok(self.through(period.last_day()) - before)
    }
}

/// The income of a lessor's month that is still to be booked. A month that earns rent already paid is
/// written to `out` whole: the income with the VAT of that rent, and the VAT out of it.
fn lessor_month(
    read: &ReadCtx<'_>,
    c: &FinContract,
    rows: &[SchedRow],
    term: (NaiveDate, NaiveDate),
    vat: Option<LeaseVat>,
    period: Period,
    out: &mut StepOutcome,
) -> Result<Amount> {
    let month = lessor_month::of(read, c, rows, term, vat.as_ref(), period)?;
    out.diagnostics
        .extend(month.notices.into_iter().map(Diagnostic::from));
    let earned = month.earned;
    let Some(vat) = vat.filter(|_| earned.vat.is_positive()) else {
        return Ok(month.income);
    };
    let chart = &read.chart()?;
    let with_vat = Part::hryvnias(month.income + earned.vat);
    if !with_vat.value.uah().is_zero() {
        out.movements
            .entry(lease_entry(read, chart, c, &with_vat, period.last_day())?);
    }
    out.movements
        .entry(earned_vat_entry(read, chart, c, earned.vat)?);
    out.movements
        .movement(vat.services(c, (earned.gross, earned.vat)));
    Ok(Amount::ZERO)
}

/// What the closed months of the year before `period` lack of the rent of a lessee: the equal shares
/// less what this step recognized in them, in the currency of the contract. The income of a lessor
/// is not corrected here: its months closed with the VAT are named with the entry for the
/// accountant ([`crate::queries::lessor_month`]). The equal shares are counted since the beginning of the contract, so nothing
/// but this returns to a month that stays closed by a former calculation (Положення № 88 п. 4.6,
/// 4.11). A former year is not touched: its error is corrected through account 44 (НП(С)БО 6 п. 4).
fn earlier_months(ctx: &ReadCtx<'_>, rent: &LesseeRent<'_>, period: Period) -> Result<Amount> {
    let c = rent.c;
    let year = period.year_start().first_day();
    let from = match accounting_start(ctx, &c.org)? {
        Some(start) => start.max(year),
        None => year,
    };
    let to = kernel::dates::prev_day(period.first_day());
    let due = rent.through(to) - rent.through(kernel::dates::prev_day(from));
    let account = c.account();
    let chart = ctx.chart()?;
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(c.org),
        from: Some(from),
        to: Some(to),
        account: Some(account.clone()),
        sub_filter: sub_filter(c, &chart, &account),
        source: Some(LEASE_STEP.into()),
        ..EntryQuery::default()
    })?;
    let mut recognized = Amount::ZERO;
    for e in &entries {
        let g = &e.entry;
        // The VAT of the rent goes to the same account and is not an expense.
        if g.dr == acc::TAX_CREDIT.code() {
            continue;
        }
        let cur = if g.cr == account { g.cr_cur } else { g.dr_cur };
        recognized += match cur {
            Some(cur) => cur.amount(),
            None => g.amount,
        };
    }
    Ok(due - recognized)
}

/// The entry of the difference of the earlier months ([`earlier_months`]), separate from the share
/// of `period`. A contract in a currency: the hryvnias of the difference depend on the payments of
/// those months, so the accountant enters it by a bookkeeping note, and the step names the sum.
fn earlier_entry(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    c: &FinContract,
    (amount, period): (Amount, Period),
    out: &mut StepOutcome,
) -> Result<()> {
    if amount.is_zero() {
        return Ok(());
    }

    let months = format!("місяці {} року до {}", period.year(), period.label_ua());
    if c.is_foreign() {
        out.diagnostics.push(
            Notice::new(
                FinanceNotice::LeaseEarlierMonths,
                format!(
                    "За договором {} за {months} рівними частками належало визнати на {} інше, ніж є в обліку",
                    c.title(),
                    c.cur(amount).format_ua()
                ),
            )
            .cause("Після оновлення програми розрахунок рівних часток інший, а ті місяці лишилися закритими. Внесіть різницю бухгалтерською довідкою («Ручна операція») або перезакрийте місяці")
            .into(),
        );
        return Ok(());
    }
    let entry = lease_entry(ctx, chart, c, &Part::hryvnias(amount), period.last_day())?;
    out.movements.entry(entry.content(format!(
        "Виправлення оренди за договором {} за {months}: після оновлення програми розрахунок рівних часток інший, а ті місяці лишилися закритими",
        c.title()
    )));
    Ok(())
}

/// What the hryvnias of a part of the month are measured by.
#[derive(Debug, Clone, Copy)]
enum Basis {
    /// A hryvnia contract.
    Hryvnia,
    /// The advance paid under the contract, at the rates of the advances (НП(С)БО 21 п. 6).
    Advance,
    /// The NBU rate of the last day of the month (п. 5).
    Rate(FxRate),
}

/// Part of a month's straight-line amount with its hryvnias.
#[derive(Debug, Clone, Copy)]
struct Part {
    value: Valued,
    basis: Basis,
}

impl Part {
    fn hryvnias(amount: Amount) -> Part {
        Part {
            value: Valued::in_uah(amount),
            basis: Basis::Hryvnia,
        }
    }
}

/// The parts of a currency contract's share `month`: the advance first, at its rates, then the rest
/// at the rate of `date`. `Err` holds the diagnostic that stops the closing instead (the account is
/// not a currency one, or there is no rate).
fn foreign_parts(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    c: &FinContract,
    month: CurAmount,
    date: NaiveDate,
) -> Result<std::result::Result<Vec<Part>, Diagnostic>> {
    let currency = c.currency();
    let account = c.account();
    let party = LeaseParty::of(c.kind)
        .ok_or_else(|| Error::internal(format!("{} — не операційна оренда", c.title())))?;
    if !chart.get(&account).is_some_and(|a| a.currency) {
        let fix = match party {
            LeaseParty::Lessee => {
                "Оберіть у договорі рахунок розрахунків 685 (у плані рахунків програми він валютний) або 632. Якщо 685 у цій базі не валютний, бо вже має проводки, створіть нову базу (екран входу → «Керування базами…» → «Створити базу…») і введіть залишки документом «Введення залишків»"
            }
            LeaseParty::Lessor => {
                "Оберіть у договорі рахунок розрахунків 377 (у плані рахунків програми він валютний) або 362. Якщо 377 у цій базі не валютний, бо вже має проводки, створіть нову базу (екран входу → «Керування базами…» → «Створити базу…») і введіть залишки документом «Введення залишків»"
            }
        };
        return Ok(Err(Notice::new(
            FinanceNotice::LeaseAccountNotCurrency,
            format!(
                "За договором {} у {currency} рахунок розрахунків {account} у плані рахунків бази не валютний — орендну плату в іноземній валюті не можна визнати в гривні за курсом",
                c.title()
            ),
        )
        .cause(format!(
            "Розрахунки в іноземній валюті ведуться на рахунку з валютним обліком — у гривні й одночасно у валюті розрахунків (Інструкція № 291, вступ до класу 3; НП(С)БО 21 п. 5, 6). Рахунок {account} у цій базі такої ознаки не має. {fix}"
        ))
        .into()));
    }
    let Some(rate) = fx_rate_on(ctx, currency, date)? else {
        return Ok(Err(Notice::new(
            FinanceNotice::FxRateMissing,
            format!(
                "Немає курсу {currency} на {}: орендну плату за договором {} не визнано",
                format::date(date),
                c.title()
            ),
        )
        .cause(format!(
            "Витрати (дохід) оренди в іноземній валюті визнаються в гривні за курсом НБУ на дату визнання — останній день місяця (НП(С)БО 21 п. 5); для {currency} не встановлено жодного курсу"
        ))
        .into()));
    };
    let mut parts = Vec::new();
    let mut rest = month;
    if month.is_positive() {
        let pos = position(ctx, c, party, At::end_of(date).bound)?;
        if pos.advance.owed().is_positive() {
            let take = month.min_of(pos.advance.owed())?;
            let layers = advance_layers(ctx, c, party, date)?;
            let uah = take_oldest(pos.advance.owed(), pos.advance.book(), &layers, take)?;
            let value = Valued::new(take, uah).ok_or_else(|| {
                Error::internal(format!(
                    "аванс у гривні за валютним договором {}",
                    c.title()
                ))
            })?;
            parts.push(Part {
                value,
                basis: Basis::Advance,
            });
            rest = month.checked_sub(take)?;
        }
    }
    if !rest.is_zero() {
        parts.push(Part {
            value: Valued::at(rest, &rate)?,
            basis: Basis::Rate(rate),
        });
    }
    Ok(Ok(parts))
}

/// The wording of the entry content that says how the hryvnias of a part were measured.
fn measured(part: &Part, date: NaiveDate) -> String {
    let cur = part.value.cur().format_ua();
    match part.basis {
        Basis::Hryvnia => String::new(),
        Basis::Advance => format!(": {cur} за курсом сплаченого авансу"),
        Basis::Rate(rate) => format!(
            ": {cur} за курсом НБУ {} на {}",
            format::rate(rate.rate()),
            format::date(date)
        ),
    }
}

/// The VAT in the rent of a month, which waits for the tax invoice of the lessor.
fn vat_entry(chart: &Chart, c: &FinContract, vat: Amount) -> Result<GlEntry> {
    let account = c.account();
    let credit = acc::TAX_CREDIT.code();
    Ok(GlEntry::between(
        Account::parse(credit, chart)?,
        Account::parse(&account, chart)?,
        vat,
    )
    .dr_subs(c.subs(chart, credit))
    .cr_subs(c.subs(chart, &account))
    .content(format!(
        "ПДВ в орендній платі за договором {} (до реєстрації податкової накладної)",
        c.title()
    )))
}

/// The VAT of the rent paid and supplied, out of the income of the lessor: Дт 713 Кт 643.
fn earned_vat_entry(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    c: &FinContract,
    vat: Amount,
) -> Result<GlEntry> {
    let income = LessorBooks::income_account(c);
    Ok(GlEntry::between(
        Account::parse(income, chart)?,
        acc::TAX_LIABILITIES.account(),
        vat,
    )
    .dr_subs(income_subs(ctx, chart, income)?)
    .cr_subs(balance_kind::subs(
        c.counterparty,
        c.id,
        &balance_kind::kind_id(ctx, Kind643::Advance)?,
    ))
    .content(format!(
        "ПДВ в оплаченій орендній платі за договором {}",
        c.title()
    )))
}

/// The subconto of the income account of a lessor: «Інші доходи».
fn income_subs(ctx: &ReadCtx<'_>, chart: &Chart, income: &str) -> Result<Vec<String>> {
    let item = ctx
        .catalog_by_code(IncomeItem::CODE, "other")?
        .map(|i| i.id);
    Ok(
        resolve::slots_of(chart, income, &[(IncomeItem::CODE, item)])
            .map(Option::unwrap_or_default)
            .to_vec(),
    )
}

/// The straight-line entry of a month (of a part of it, for a currency contract).
fn lease_entry(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    c: &FinContract,
    part: &Part,
    date: NaiveDate,
) -> Result<GlEntry> {
    let account = c.account();
    let amount = part.value.uah();
    let foreign = c.is_foreign();
    Ok(match c.kind {
        FinKind::LeaseInOperating => {
            // The contract's cost address of the month, or 92 if it has none; a blank item is
            // «Оренда».
            let (expense, mut analytics) = match c.expense_in(Period::of(date)) {
                Some(a) => (a.account.code().to_string(), a.analytics.clone()),
                None => (
                    acc::ADMINISTRATIVE_EXPENSES.code().to_string(),
                    Analytics::default(),
                ),
            };
            if analytics.get(ExpenseItem::CODE).is_none()
                && let Some(rent) = ctx.catalog_by_code(ExpenseItem::CODE, "rent")?
            {
                analytics = Analytics::of([(ExpenseItem::CODE, rent.id)])?.over(&analytics);
            }
            let mut e = GlEntry::between(
                Account::parse(&expense, chart)?,
                Account::parse(&account, chart)?,
                amount,
            )
            .dr_analytics(chart, &analytics)
            .cr_subs(c.subs(chart, &account));
            if foreign {
                e = e.cr_cur(part.value.cur());
            }
            e.content(format!(
                "Витрати на операційну оренду за договором {} (прямолінійний метод){}",
                c.title(),
                measured(part, date)
            ))
        }
        // The lessor (the step takes only operating leases); the other kinds never reach this
        // branch.
        FinKind::LeaseOutOperating
        | FinKind::LoanReceived
        | FinKind::AidReceived
        | FinKind::LoanIssued
        | FinKind::AidIssued
        | FinKind::Deposit
        | FinKind::LeaseInFinance => {
            let income = LessorBooks::income_account(c);
            let mut e = GlEntry::between(
                Account::parse(&account, chart)?,
                Account::parse(income, chart)?,
                amount,
            )
            .dr_subs(c.subs(chart, &account))
            .cr_subs(income_subs(ctx, chart, income)?);
            if foreign {
                e = e.dr_cur(part.value.cur());
            }
            e.content(format!(
                "Дохід від операційної оренди за договором {} (прямолінійний метод){}",
                c.title(),
                measured(part, date)
            ))
        }
    })
}
