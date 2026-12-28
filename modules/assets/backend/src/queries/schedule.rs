//! `assets.depreciationSchedule.get`: the planned monthly depreciation of an asset over its useful
//! life, in accounting and tax terms. For an asset of the opening balances, the plan goes on after
//! the useful life while it still has an amount. The months already depreciated show what was
//! accrued (what the ledger and `assets.tax_depreciation` hold). The rest is projected from the
//! carrying amount reached, by the estimates in effect, so a change of the estimates applies
//! prospectively (НП(С)БО 6 п. 6–8). An asset not commissioned yet gets a plan on its capital
//! investments, starting from the next month.

use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use super::acceleration::{BreachAt, acceleration_of, breach_of};
use super::book::AssetBook;
use super::pending::Pending;
use super::plan_bases::{first_unaccrued_period, plan_bases};
use super::{card_org, load_card, state};
use crate::documents::OPENING;
use crate::domain::accrual::{Balances, monthly_amounts, months_between};
use crate::domain::method::{Method, YearBasis};
use crate::model::AssetCard;
use crate::model::policy::AssetsPolicy;
use crate::registers::{TaxOp, TaxRecord};

/// The schedule of an asset (`assets.depreciationSchedule.get`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AssetsSchedule")]
pub struct Schedule {
    pub asset: Id,
    #[serde(rename = "asset$")]
    pub asset_name: String,
    /// `true` if this is the plan of an asset not commissioned yet (on its capital investments).
    pub planned: bool,
    /// Accounting depreciation method (the codes of the field `method` of the card).
    #[schemars(extend("enum" = <Method as module_sdk_ledger::codes::CodeEnum>::CODES))]
    pub method: &'static str,
    #[serde(rename = "method$")]
    pub method_label: &'static str,
    /// Tax depreciation method (ПКУ пп. 138.3.1: the production method applies to depreciation that
    /// starts on 23.05.2020 or later).
    #[schemars(extend("enum" = <Method as module_sdk_ledger::codes::CodeEnum>::CODES))]
    pub tax_method: &'static str,
    #[serde(rename = "taxMethod$")]
    pub tax_method_label: &'static str,
    /// Initial cost the schedule starts from (capital investments for a plan).
    pub cost: Amount,
    pub tax_cost: Amount,
    /// Why the accounting columns are absent (the production method, a low-value asset).
    pub note: Option<&'static str>,
    pub rows: Vec<ScheduleRow>,
}

/// One month of the schedule. The accounting columns are absent for the production method and
/// a low-value asset (no time schedule in accounting).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "AssetsScheduleRow")]
pub struct ScheduleRow {
    pub period: Period,
    /// Month of the useful life (1-based).
    pub month: u32,
    /// Whether the month is already depreciated (absent in a plan of an asset not commissioned).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accrued: Option<bool>,
    pub tax: Amount,
    pub tax_accumulated: Amount,
    pub tax_book_value: Amount,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounting: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accounting_accumulated: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_value: Option<Amount>,
}

impl ScheduleRow {
    /// Leaves out the figures of accounting, which has no time schedule ([`without_accounting`]).
    fn leave_tax_only(&mut self) {
        self.accounting = None;
        self.accounting_accumulated = None;
        self.book_value = None;
    }
}

/// The planned monthly depreciation over the useful life (`assets.depreciationSchedule.get`). It is
/// an interactive read of the history of one asset, not of the books: the card, the movements of
/// the asset by its key, the balances of its accounts by the first subconto and the entries of the
/// asset by the subconto index.
pub fn schedule(
    read: &dyn module_sdk_ledger::InteractiveReads,
    asset: &Id,
    date: Option<Date>,
) -> Result<Schedule> {
    let card = load_card(read, asset)?;
    let org = card_org(&card)?;
    if card.fully_one_off() {
        return Err(Error::business(format!(
            "Для {} графік амортизації не складається: вартість амортизується при введенні в експлуатацію (100 % або 50 %) і при вибутті",
            card.title()
        )));
    }
    // The cost of natural resources is not an object of depreciation (НП(С)БО 7 п. 22).
    if crate::model::groups::not_depreciated(card.account.code()) {
        return Err(Error::business(format!(
            "Для {} графік амортизації не складається: вартість природних ресурсів (субрахунок 114) не амортизується (НП(С)БО 7 «Основні засоби», п. 22)",
            card.title()
        )));
    }
    let date = date.unwrap_or_else(|| read.today());
    let usage = state::usage(read, &org, card.id, MomentBound::end_of_day(date))?;
    let balances = state::balances(read, &org, &card, MomentBound::end_of_day(date))?;
    if let Some((on, _)) = usage.held_for_sale {
        return Err(Error::business(format!(
            "{} з {} утримується для продажу; амортизація таких об'єктів не нараховується (НП(С)БО 27)",
            card.title(),
            module_sdk_ledger::kernel::format_date_ua(on)
        )));
    }
    if let (false, Some((on, _))) = (usage.in_use, usage.disposed) {
        return Err(Error::business(format!(
            "{} вибув {}; графік амортизації складається лише для об'єктів в експлуатації",
            card.title(),
            module_sdk_ledger::kernel::format_date_ua(on)
        )));
    }

    let basis = AssetsPolicy::for_org(read, &org, date)?.year_basis;
    match usage.commissioned_on.filter(|_| usage.in_use) {
        Some(commissioned_on) => InUse {
            book: AssetBook::of(read, &org, &card)?,
            read,
            org,
            card,
            commissioned_on,
            basis,
        }
        .schedule(date, balances),
        None => {
            // now: an asset not in use yet is planned as if it were put into use on the date.
            let card = match acceleration_of(read, &card, date)? {
                Some(a) => a.of(card),
                None => card,
            };
            planned_schedule(&card, balances.capital, Period::of(date).next(), basis)
        }
    }
}

fn nothing_to_depreciate(card: &AssetCard) -> Error {
    Error::business(format!(
        "Для {} немає вартості, з якої можна скласти графік амортизації",
        card.title()
    ))
}

/// Whether accounting has no time schedule: the production method and a low-value asset.
fn without_accounting(card: &AssetCard) -> bool {
    card.method == Method::Production || card.accounting_one_off()
}

/// The schedule of an asset not commissioned yet: a plan from the month `start` on its capital
/// investments `cost`.
fn planned_schedule(
    card: &AssetCard,
    cost: Amount,
    start: Period,
    basis: YearBasis,
) -> Result<Schedule> {
    if !cost.is_positive() {
        return Err(nothing_to_depreciate(card));
    }
    let accounting_plan = card.accounting_plan(cost).with_year_basis(basis, start);
    let tax_plan = card.tax_plan(cost).with_year_basis(basis, start);
    let accounting_of = |month| accounting_plan.planned_after_months(month);
    let tax_of = |month| {
        if card.tax_one_off() {
            Amount::ZERO
        } else {
            tax_plan.planned_after_months(month)
        }
    };

    let mut rows = Vec::new();
    let mut period = start;
    let mut before = (Amount::ZERO, Amount::ZERO);
    for month in 1..=card.life.max(card.tax_life).get() {
        let (accounting, tax) = (accounting_of(month), tax_of(month));
        rows.push(
            MonthFigures {
                accounting: accounting - before.0,
                tax: tax - before.1,
                accumulated: accounting,
                tax_accumulated: tax,
                cost,
                tax_cost: cost,
            }
            .row(period, month, None),
        );
        before = (accounting, tax);
        period = period.next();
    }
    Ok(schedule_of(
        card,
        Made::Planned,
        cost,
        cost,
        without_accounting(card),
        rows,
    ))
}

/// An asset in use: its months already depreciated and the projection of the rest.
struct InUse<'a> {
    read: &'a dyn module_sdk_ledger::InteractiveReads,
    org: Id,
    card: AssetCard,
    book: AssetBook,
    commissioned_on: Date,
    basis: YearBasis,
}

impl InUse<'_> {
    /// The months already depreciated (before the first month without accruals) show what was
    /// accrued. The rest is projected by the estimates in effect from the carrying amount reached
    /// (a change of the estimates applies prospectively, НП(С)БО 6 п. 6–8). `now` holds the
    /// balances on the `date` of the schedule.
    fn schedule(&self, date: Date, now: Balances) -> Result<Schedule> {
        let (read, org, card) = (self.read, &self.org, &self.card);
        if !now.cost.is_positive() {
            return Err(nothing_to_depreciate(card));
        }
        let start = Period::of(self.commissioned_on).next();
        let first_projected = first_unaccrued_period(read, org, card)?.map(|(p, _)| p);
        // saturate: nothing accrued yet: the schedule starts at the start of the use
        let accrued_until = first_projected.unwrap_or(start);
        let actual = actual_accruals(read, org, card)?;
        let reached = match first_projected {
            Some(p) => self.book.balances(MomentBound::start_of_day(p.first_day())),
            None => now,
        };
        let mut projection = Projection {
            asset: self,
            output: self.book.output(state::far_future())?,
            balances: reached,
            month_by_month: first_projected.is_some(),
            projected: Pending::NONE,
        };

        let latest = card.for_period(Period::of(date).max(accrued_until));
        let life = latest.life.max(latest.tax_life).get();
        let months = life.max(months_between(start, accrued_until));
        // If the opening balances entered less than planned, the plan goes on after the useful life
        // with the same monthly amount until the asset is depreciated; the schedule shows those
        // months too, as long as they have an amount.
        let limit = months.saturating_add(life);

        // By the method of the card, not of the estimates in effect: the months already accrued may
        // have been accrued by another one.
        let without_accounting = without_accounting(card);
        let mut rows = Vec::new();
        let mut period = start;
        for month in 1..=limit {
            let accrued = period < accrued_until;
            let figures = if accrued {
                actual.at(period)
            } else {
                projection.accrue(period)?
            };
            if !accrued && month > months && figures.is_nothing() {
                break;
            }
            rows.push(figures.row(period, month, Some(accrued)));
            period = period.next();
        }
        let (cost, tax_cost) = (now.cost, now.tax_cost);
        Ok(schedule_of(
            &latest,
            Made::Actual,
            cost,
            tax_cost,
            without_accounting,
            rows,
        ))
    }
}

/// The projection of the months not depreciated yet, one after another.
struct Projection<'a> {
    asset: &'a InUse<'a>,
    output: Qty,
    /// The balances at the start of the next month, with the projected depreciation in them.
    balances: Balances,
    /// Whether [`Projection::balances`] began at the start of the first projected month, not with
    /// the balances of now (an asset with nothing accrued yet).
    month_by_month: bool,
    /// The depreciation of the projected months, which the ledger does not have yet: the base
    /// points of the plans (1 January of a projected year, НП(С)БО 7 п. 26 пп. 2, 3) hold it.
    projected: Pending,
}

impl Projection<'_> {
    fn accrue(&mut self, period: Period) -> Result<MonthFigures> {
        let InUse {
            read,
            org: _,
            card,
            book,
            commissioned_on,
            basis,
        } = self.asset;
        let b = &mut self.balances;
        let now = state::far_future();
        let bases = plan_bases(
            *read,
            book,
            card,
            *commissioned_on,
            period,
            now,
            &self.projected,
        )?;
        if self.month_by_month {
            // The balances of the start of the month get its improvements and changes of the value.
            b.cost += bases.improvements.0 + bases.changed.cost;
            b.accumulated += bases.changed.accumulated;
            b.tax_cost += bases.improvements.1;
        }

        let (_, accounting, tax) = monthly_amounts(
            card,
            *commissioned_on,
            period,
            b,
            self.output,
            *basis,
            &bases,
        );
        b.accumulated += accounting;
        b.tax_accumulated += tax;
        self.projected.add(period, accounting, tax);
        if card.acceleration_broken_in() == Some(period) {
            let leaving = BreachAt {
                book,
                card,
                commissioned_on: *commissioned_on,
                period,
                at: now,
            };
            if let Some(breach) = breach_of(*read, leaving, (period, b.tax_accumulated))? {
                b.tax_accumulated += breach.change();
                self.projected.add(period, Amount::ZERO, breach.change());
            }
        }
        Ok(MonthFigures {
            accounting,
            tax,
            accumulated: b.accumulated,
            tax_accumulated: b.tax_accumulated,
            cost: b.cost,
            tax_cost: b.tax_cost,
        })
    }
}

/// Whether the schedule is planned from the card or built from the accruals made.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Made {
    Planned,
    Actual,
}

fn schedule_of(
    card: &AssetCard,
    made: Made,
    cost: Amount,
    tax_cost: Amount,
    without_accounting: bool,
    mut rows: Vec<ScheduleRow>,
) -> Schedule {
    if without_accounting {
        for row in &mut rows {
            row.leave_tax_only();
        }
    }

    Schedule {
        asset: card.id.id(),
        asset_name: card.name.clone(),
        planned: made == Made::Planned,
        method: card.method.code(),
        method_label: card.method.label(),
        tax_method: card.tax_method.code(),
        tax_method_label: card.tax_method.label(),
        cost,
        tax_cost,
        note: match (without_accounting, card.tax_method == Method::Production) {
            (true, true) => Some(
                "Амортизація виробничим методом (бухгалтерська й податкова) залежить від фактичного виробітку і в графік не включається",
            ),
            (true, false) => Some(
                "Бухгалтерська амортизація виробничим методом залежить від фактичного виробітку і в графік не включається",
            ),
            (false, true) => Some(
                "Податкова амортизація виробничим методом залежить від фактичного виробітку і в графік не включається",
            ),
            (false, false) => None,
        },
        rows,
    }
}

/// Accrued depreciation of an asset by months: what the ledger and the tax register hold.
#[derive(Debug, Default)]
struct Actual {
    /// (period, accrual of the month, change of the accumulated amount) — accounting.
    accounting: Vec<(Period, Amount, Amount)>,
    tax: Vec<(Period, Amount, Amount)>,
    /// (period, change of the initial cost) — accounting and tax.
    cost: Vec<(Period, Amount)>,
    tax_cost: Vec<(Period, Amount)>,
}

/// The figures of one month: its depreciation, and the accumulated depreciation and the cost after
/// it.
struct MonthFigures {
    accounting: Amount,
    tax: Amount,
    accumulated: Amount,
    tax_accumulated: Amount,
    cost: Amount,
    tax_cost: Amount,
}

impl MonthFigures {
    fn is_nothing(&self) -> bool {
        self.accounting.is_zero() && self.tax.is_zero()
    }

    fn row(self, period: Period, month: u32, accrued: Option<bool>) -> ScheduleRow {
        ScheduleRow {
            period,
            month,
            accrued,
            tax: self.tax,
            tax_accumulated: self.tax_accumulated,
            tax_book_value: self.tax_cost - self.tax_accumulated,
            accounting: Some(self.accounting),
            accounting_accumulated: Some(self.accumulated),
            book_value: Some(self.cost - self.accumulated),
        }
    }
}

impl Actual {
    fn at(&self, p: Period) -> MonthFigures {
        let month = |v: &[(Period, Amount, Amount)]| -> (Amount, Amount) {
            let accrual = v.iter().filter(|e| e.0 == p).map(|e| e.1).sum();
            let total = v.iter().filter(|e| e.0 <= p).map(|e| e.2).sum();
            (accrual, total)
        };
        let upto = |v: &[(Period, Amount)]| v.iter().filter(|e| e.0 <= p).map(|e| e.1).sum();
        let (accounting, accumulated) = month(&self.accounting);
        let (tax, tax_accumulated) = month(&self.tax);
        MonthFigures {
            accounting,
            tax,
            accumulated,
            tax_accumulated,
            cost: upto(&self.cost),
            tax_cost: upto(&self.tax_cost),
        }
    }
}

fn actual_accruals(ctx: &dyn BoundedReads, org: &Id, card: &AssetCard) -> Result<Actual> {
    let asset = card.id.to_string();
    let mut out = Actual::default();
    // The entries of this object only: the first subconto of both accounts is the object, a bounded
    // read of its key (the index of the subconto).
    let side =
        |account: &str| ctx.key_entries(org, &SubcontoKey::new(account, card.id.id()), None, None);
    let depreciation = card.class.depreciation_account.code().to_string();
    for e in side(&depreciation)? {
        let p = Period::of(e.moment.date);
        let a = e.entry.amount;
        if e.entry.cr == depreciation && e.entry.cr_sub[0].as_deref() == Some(asset.as_str()) {
            let opening = ctx
                .document_opt(&e.recorder_id)?
                .is_some_and(|d| d.doc_type == OPENING);
            out.accounting
                .push((p, if opening { Amount::ZERO } else { a }, a));
        } else if e.entry.dr == depreciation && e.entry.dr_sub[0].as_deref() == Some(asset.as_str())
        {
            out.accounting.push((p, Amount::ZERO, -a));
        }
    }
    for e in side(card.account.code())? {
        let p = Period::of(e.moment.date);
        let account = card.account.code();
        if e.entry.dr == account && e.entry.dr_sub[0].as_deref() == Some(asset.as_str()) {
            out.cost.push((p, e.entry.amount));
        } else if e.entry.cr == account && e.entry.cr_sub[0].as_deref() == Some(asset.as_str()) {
            out.cost.push((p, -e.entry.amount));
        }
    }
    let f = TaxRecord::F;
    for m in ctx.key_movements(TaxRecord::CODE, org, &RegKey::of(card.id.id()), None, None)? {
        let p = Period::of(m.moment.date);
        let sign = |a: Amount| if m.sign < 0 { -a } else { a };
        let amount = sign(m.row.amount(f.amount.name())?);
        let accrual = match TaxRecord::of(&m)?.operation {
            TaxOp::Accrual | TaxOp::Commissioning => true,
            TaxOp::Opening
            | TaxOp::Disposal
            | TaxOp::HeldForSale
            | TaxOp::Improvement
            | TaxOp::AcquisitionTax
            | TaxOp::AccelerationBreach => false,
        };
        out.tax
            .push((p, if accrual { amount } else { Amount::ZERO }, amount));
        out.tax_cost.push((p, sign(m.row.amount(f.cost.name())?)));
    }
    Ok(out)
}
