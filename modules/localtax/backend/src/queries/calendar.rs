//! Tax calendar of a legal entity's local taxes: the deadlines of the returns and payments of a year,
//! with the amounts accrued, paid and due.
//!
//! Deadlines come from the norms of the module and of the core, read on the date of the obligation:
//! * annual returns J0602008, J0302108, J0303604: 20 February of the year (п. 286.2, пп. 266.7.5,
//!   267.6.4 ПКУ; the norm `localtax.annual_declaration_deadline`); a deadline on a day off moves
//!   to the next working day (п. 49.20);
//! * a new plot or contract: the 20th day of the month after the month of the change (п. 286.4;
//!   `localtax.new_object_declaration_days`); a new object of real estate: 30 calendar days from
//!   the date the right of ownership arose (пп. 266.7.5 абз. 2;
//!   `localtax.new_property_declaration_days`); a car bought during the year: «протягом місяця з
//!   дня виникнення права власності» (пп. 267.6.4), that is the same day of the next month
//!   (unverified);
//! * the land payment: 30 calendar days after the last day of the month (п. 287.3;
//!   `localtax.land_payment_days`);
//! * the property tax and the transport tax: «до 30 числа» of the month after the quarter
//!   (пп. 266.10.1 «б», 267.8.1 «б»; `localtax.quarter_advance_day_before`), that is the 29th (ЗІР
//!   106.08 № 35784);
//! * the environmental tax and the water rent: the return within 40 days after the quarter
//!   (пп. 49.18.2, п. 250.2, 257.5), moved off a day off; the payment within 10 days after the
//!   filing deadline (п. 250.2, 257.5, п. 57.1), by the core's single rule
//!   [`module_sdk_ledger::calendar::NormCalendar::declaration_deadlines`], the same as in
//!   `fop.calendar.get` and the tax on withdrawn capital. By default the 10 days count from the
//!   unmoved 40th day, as in the official calendar of the DPS (I кв. 2026: 10.05 → 20.05.2026);
//!   with the policy option
//!   `tax.paymentDueFromMovedDeadline` they count from the moved day (21.05.2026).
//!
//! While абз. 13 п. 57.1 ПКУ is in force (from 23.05.2020; the core switch
//! `tax_payment_weekend_shift`), a payment deadline that falls on a day off moves to the next
//! operational day («Якщо граничний строк сплати податкового зобов'язання припадає на вихідний або
//! святковий день, останнім днем сплати … вважається операційний день, що настає за вихідним або
//! святковим днем»); `weekend` marks such a deadline.
//!
//! Paid amounts go to the obligations of the same tax (and community) in the order of their
//! deadlines: the oldest debt is paid first.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::calendar::{FilingPeriod, NormCalendar, PaymentCount};
use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::ReportPeriod;
use module_sdk_ledger::xml::filing;
use module_sdk_ledger::xml::filing::FilingKind;
use schemars::JsonSchema;
use serde::Serialize;

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::typed::{Kind, Ref};

use super::communities::Communities;
use super::{land, property, transport};
use crate::model::catalogs::{EmissionSource, TerritorialCommunity, WaterSource};
use crate::model::norms::{
    ANNUAL_DECLARATION_DEADLINE, LAND_PAYMENT_DAYS, NEW_OBJECT_DECLARATION_DAYS,
    NEW_PROPERTY_DECLARATION_DAYS, PROPERTY_TRANSPORT_DECLARATION_DEADLINE,
    QUARTER_ADVANCE_DAY_BEFORE,
};
use crate::model::objects::{self, LandKind};
use crate::model::taxes::LocalTax;
use crate::regforms::{j0302006, j0302108, j0303604, j0602008, j0800108};
use crate::registers::localtax_settlements::{self as settlements, LocalTaxSettlement};

/// Day `day` of the month `period`. `code` names the norm that gives the day, for the error about a
/// day the month does not have.
fn day_of(period: Period, day: u32, code: &str) -> Result<NaiveDate> {
    let first = period.first_day();
    NaiveDate::from_ymd_opt(first.year(), first.month(), day).ok_or_else(|| {
        Error::internal(format!(
            "норма «{code}»: числа {day} немає в місяці {}",
            period.label_ua()
        ))
    })
}

/// The annual deadline of the norm `key` ([`ANNUAL_DECLARATION_DEADLINE`] of the land,
/// [`PROPERTY_TRANSPORT_DECLARATION_DEADLINE`] of the property and transport taxes) in force on
/// 1 January of `year` (`ММ-ДД` → the day of `year`).
fn annual_deadline(
    ctx: &ReadCtx<'_>,
    key: module_sdk_ledger::norms::Norm<String>,
    year: Year,
) -> Result<NaiveDate> {
    month_day_of(key.code(), &key.on(ctx, year.first_day())?, year)
}

/// The day `ММ-ДД` of the norm `code` in `year`.
fn month_day_of(code: &str, text: &str, year: Year) -> Result<NaiveDate> {
    text.trim()
        .split_once('-')
        .and_then(|(m, d)| NaiveDate::from_ymd_opt(year.get(), m.parse().ok()?, d.parse().ok()?))
        .ok_or_else(|| {
            Error::internal(format!(
                "норма «{code}» має значення «{text}» замість дня року ММ-ДД"
            ))
        })
}

/// The quarters of `year`: the number, the first and the last month.
pub(crate) fn quarters(year: Year) -> impl Iterator<Item = (u32, Period, Period)> {
    year.first_period()
        .through(year.last_period())
        .step_by(3)
        .map(|start| (start.quarter(), start, start.quarter_end()))
}

/// The nominal last day of the quarterly advance of the property and transport taxes for the
/// quarter ending with `end`: «до 30 числа місяця, що настає за звітним кварталом» (пп. 266.10.1
/// «б», 267.8.1 «б» ПКУ), that is the 29th (ЗІР 106.08 № 35784), before `NormCalendar::payment_due`
/// moves it off a day off. `None` if not in force (before 2015).
pub fn quarter_advance_nominal(ctx: &dyn PostingReads, end: Period) -> Result<Option<NaiveDate>> {
    let next = end.next();
    let Some(day) = QUARTER_ADVANCE_DAY_BEFORE.on(ctx, next.first_day())? else {
        return Ok(None);
    };
    let until = day_of(next, day, QUARTER_ADVANCE_DAY_BEFORE.code())?;
    // With «до 30 числа», the last day is the 29th.
    Ok(Some(dates::prev_day(until)))
}

/// The nominal last day of the land payment for the month `p` — «протягом 30 календарних днів,
/// що настають за останнім календарним днем податкового (звітного) місяця» (п. 287.3 ПКУ, the
/// norm `localtax.land_payment_days`), before it is moved off a day off
/// (`NormCalendar::payment_due`).
pub fn land_payment_nominal(ctx: &dyn PostingReads, p: Period) -> Result<NaiveDate> {
    let days = LAND_PAYMENT_DAYS.on(ctx, p.last_day())?;
    Ok(dates::add_days(p.last_day(), days.get()))
}

/// The last days of payment of the months January–December of `year` of the land payment
/// ([`land_payment_nominal`] moved off a day off, абз. 13 п. 57.1 ПКУ).
pub fn land_payment_dues(
    ctx: &dyn PostingReads,
    cal: &NormCalendar,
    year: Year,
) -> Result<[NaiveDate; 12]> {
    let mut dues = [year.first_day(); 12];
    for (due, p) in dues
        .iter_mut()
        .zip(year.first_period().through(year.last_period()))
    {
        *due = cal.payment_due(land_payment_nominal(ctx, p)?);
    }
    Ok(dues)
}

/// The payment deadlines of the quarterly advances I–IV of `year` of the property and transport
/// taxes: [`quarter_advance_nominal`] moved off a day off (абз. 13 п. 57.1 ПКУ). `None` if not in
/// force.
pub fn quarter_advance_dues(
    ctx: &dyn PostingReads,
    cal: &NormCalendar,
    year: Year,
) -> Result<[Option<NaiveDate>; 4]> {
    let mut dues = [None; 4];
    for (due, (_, _, end)) in dues.iter_mut().zip(quarters(year)) {
        *due = quarter_advance_nominal(ctx, end)?.map(|n| cal.payment_due(n));
    }
    Ok(dues)
}

/// The same day of the next month, or its last day if that month is shorter.
fn next_month_same_day(d: NaiveDate) -> NaiveDate {
    // The day cut to the end of a shorter month.
    dates::add_months(d, 1)
}

/// A breakdown of an obligation by community.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "LocalTaxCommunityPart")]
pub struct CommunityPart {
    pub community: Id,
    pub name: String,
    pub accrued: Amount,
    pub paid: Amount,
    pub balance: Amount,
}

/// The kind of a row of the calendar: `DECLARATION` (a declaration to file) or `PAYMENT` (a
/// payment of a tax).
#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "LocalTaxObligationKind")]
pub enum ObligationKind {
    Declaration,
    Payment,
}

/// A calendar row's state: `DONE` (filed, that is the form has an exported or accepted package, or
/// paid in full), `DUE` (the deadline has not passed) or `OVERDUE`.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "LocalTaxObligationStatus")]
pub enum Status {
    Done,
    Due,
    Overdue,
}

/// A row of the calendar.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "LocalTaxObligation")]
pub struct Obligation {
    /// `declaration:<форма>:<період>[:<дата події>]` or `payment:<код податку>:<період>`.
    pub key: String,
    /// `DECLARATION` or `PAYMENT`.
    pub kind: ObligationKind,
    pub tax: String,
    pub tax_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    /// `2026`, `2026-Q1`, `2026-01`.
    pub period: String,
    pub label: String,
    /// The last day (moved off a day off).
    pub due: NaiveDate,
    /// The day by the norm before moving.
    pub due_nominal: NaiveDate,
    /// The deadline by the norm falls on a day off.
    pub weekend: bool,
    pub due_note: String,
    pub accrued: Amount,
    pub paid: Amount,
    pub balance: Amount,
    /// `DONE`, `DUE`, `OVERDUE`.
    pub status: Status,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub communities: Vec<CommunityPart>,
}

fn quarter_key(year: Year, q: u32) -> String {
    format!("{year}-Q{q}")
}

/// Accruals and payments of a tax for one budget (a community, or the payer for the
/// environmental tax and the water rent) by date.
#[derive(Default, Debug, Clone)]
struct Flow {
    accruals: Vec<(NaiveDate, Amount)>,
    payments: Vec<(NaiveDate, Amount)>,
}

/// The budget of a flow: the community of a local tax, none for the taxes paid by the payer.
type Budget = Option<Ref<TerritorialCommunity>>;

/// Money flows by (tax, community).
fn flows(ctx: &ReadCtx<'_>, org: &Id) -> Result<BTreeMap<(LocalTax, Budget), Flow>> {
    let mut out: BTreeMap<(LocalTax, Budget), Flow> = BTreeMap::new();
    let mut code_of: BTreeMap<String, LocalTax> = BTreeMap::new();
    for t in LocalTax::ALL {
        if let Some(item) = ctx.catalog_by_code(Tax::CODE, t.code())? {
            code_of.insert(item.id.to_string(), t);
        }
    }
    // Local taxes: the register of settlements by community.
    let f = LocalTaxSettlement::F;
    for m in ctx.movements(&MovementQuery::new(settlements::REGISTER, *org))? {
        let (Some(tax), Some(c)) = (m.row.dim(f.tax.name()), m.row.ref_id(f.community)?) else {
            continue;
        };
        let Some(code) = code_of.get(tax) else {
            continue;
        };
        let flow = out.entry((*code, Some(Ref::new(c)))).or_default();
        let a = m.row.amount(f.amount.name())?;
        if m.sign > 0 {
            flow.accruals.push((m.moment.date, a));
        } else {
            flow.payments.push((m.moment.date, a));
        }
    }
    // The environmental tax and the water rent are read from account 641 by the subconto «Податок».
    // The program reads the entries of each such tax by its subconto (indexes
    // `led_core_gl_entries__ix_dr_sub`, `led_core_gl_entries__ix_cr_sub`), not every entry of 641
    // (ПДФО, ВЗ, ПДВ: 27 тис. рядків на демо-базі виробництва). An entry of two of these taxes is
    // read once.
    let mut entries: BTreeMap<i64, StoredGlEntry> = BTreeMap::new();
    for (id, code) in &code_of {
        if code.local() {
            continue;
        }
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            account: Some(acc::TAXES.code().into()),
            sub_filter: [Some(id.clone()), None, None],
            ..Default::default()
        })? {
            entries.insert(e.id, e);
        }
    }
    for e in entries.into_values() {
        let g = &e.entry;
        let (credit, sub) = if acc::TAXES.is(&g.cr) {
            (true, g.cr_sub[0].clone())
        } else if acc::TAXES.is(&g.dr) {
            (false, g.dr_sub[0].clone())
        } else {
            continue;
        };
        let Some(code) = sub.and_then(|s| code_of.get(&s).copied()) else {
            continue;
        };
        // The local taxes are kept by community above; the rest are paid by the payer.
        if code.local() {
            continue;
        }
        let flow = out.entry((code, None)).or_default();
        if credit {
            flow.accruals.push((e.moment.date, g.amount));
        } else {
            flow.payments.push((e.moment.date, g.amount));
        }
    }
    Ok(out)
}

/// A payment obligation before the allocation of the payments.
struct Pay {
    tax: LocalTax,
    period: String,
    label: String,
    from: NaiveDate,
    to: NaiveDate,
    nominal: NaiveDate,
    note: &'static str,
}

/// The organization's calendar of `year`: everything that is due in it, i.e. the obligations of the
/// year and those of the previous year whose deadline is in this one (the advances and the quarterly
/// returns of the 4th quarter, the land payment for December). The rows of the previous year are the
/// same as in its own calendar.
pub fn calendar(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Vec<Obligation>> {
    let own = obligations_of(ctx, org, year)?;
    // A year before the books was the business of the previous accounting.
    let start = accounting_start(ctx, org)?;
    let Some(prev) = year
        .prev()
        .filter(|prev| start.is_none_or(|start| start <= prev.last_day()))
    else {
        return Ok(own);
    };

    let mut rows = obligations_of(ctx, org, prev)?;
    rows.retain(|o| o.due.year() >= year.get());
    rows.extend(own);
    rows.sort_by(|a, b| a.due.cmp(&b.due).then(a.key.cmp(&b.key)));
    Ok(rows)
}

/// The obligations of the organization for `year`, whatever the year of their deadline.
fn obligations_of(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Vec<Obligation>> {
    let mut plan = Plan::new(ctx, org, year)?;
    let mut communities = Communities::default();
    plan.land(&mut communities)?;
    let property = plan.property(&mut communities)?;
    let transport = plan.transport()?;
    plan.quarter_advances(property.into_iter().chain(transport))?;
    plan.quarter_returns()?;

    let payments = plan.payment_rows()?;
    let mut rows = plan.filed_returns()?;
    rows.extend(payments);
    rows.sort_by(|a, b| a.due.cmp(&b.due).then(a.key.cmp(&b.key)));
    Ok(rows)
}

/// The obligations of the year as they are collected tax by tax.
struct Plan<'a, 'r> {
    ctx: &'a ReadCtx<'r>,
    org: &'a Id,
    year: Year,
    cal: NormCalendar,
    /// The last day of the annual land return.
    land_day: NaiveDate,
    /// The last day of the annual returns of the property and transport taxes. They are «не діє»
    /// before 01.01.2015: the program computes neither tax then, so there is no return.
    property_transport_day: Option<NaiveDate>,
    returns: Vec<Return>,
    pays: Vec<Pay>,
}

/// A return to file.
struct Return {
    row: Obligation,
    /// The form and the period in the submission journal.
    form: &'static str,
    period: module_sdk_ledger::xml::ReportPeriod,
    /// The day the right to a new object arose: such a return is another filing than the annual
    /// one.
    event: Option<NaiveDate>,
}

/// What a return row says besides its form and period.
struct ReturnText<'t> {
    tax: LocalTax,
    label: &'t str,
    nominal: NaiveDate,
    note: &'t str,
}

impl<'a, 'r> Plan<'a, 'r> {
    fn new(ctx: &'a ReadCtx<'r>, org: &'a Id, year: Year) -> Result<Self> {
        let cal = NormCalendar::load(ctx)?;
        let land_day = annual_deadline(ctx, ANNUAL_DECLARATION_DEADLINE, year)?;
        let property_transport_day =
            match PROPERTY_TRANSPORT_DECLARATION_DEADLINE.on(ctx, year.first_day())? {
                Some(text) => Some(month_day_of(
                    PROPERTY_TRANSPORT_DECLARATION_DEADLINE.code(),
                    &text,
                    year,
                )?),
                None => None,
            };
        Ok(Plan {
            ctx,
            org,
            year,
            cal,
            land_day,
            property_transport_day,
            returns: Vec::new(),
            pays: Vec::new(),
        })
    }

    /// The land payment: the return of every new plot, the annual return and the twelve payments of
    /// each kind.
    fn land(&mut self, communities: &mut Communities) -> Result<()> {
        let single = land::single_tax_months(self.ctx, self.org, self.year)?;
        let mut kinds: Vec<LandKind> = Vec::new();
        for plot in &objects::plots(self.ctx, self.org)? {
            let community = communities.get(self.ctx, plot.community)?.clone();
            let held = land::plot_year(self.ctx, &single, plot, &community, self.year)?;
            let Ok(Some(held)) = held else {
                continue;
            };
            if !kinds.contains(&held.kind) {
                kinds.push(held.kind);
            }
            if self.arose_in_year(plot.right_date) {
                let next = Period::of(plot.right_date).next();
                let days = NEW_OBJECT_DECLARATION_DAYS.on(self.ctx, plot.right_date)?;
                let nominal = day_of(next, days, NEW_OBJECT_DECLARATION_DAYS.code())?;
                self.new_object_return(
                    j0602008::FORM,
                    plot.right_date,
                    ReturnText {
                        tax: held.kind.tax(),
                        label: &format!("Декларація з плати за землю: нова ділянка «{}»", plot.name),
                        nominal,
                        note: "п. 286.4 ПКУ: протягом 20 календарних днів місяця, що настає за місяцем, у якому виникло право",
                    },
                );
            }
        }

        let Some(first) = kinds.first() else {
            return Ok(());
        };
        let nominal = self.land_day;
        self.annual_return(
            j0602008::FORM,
            ReturnText {
                tax: first.tax(),
                label: "Декларація з плати за землю на рік",
                nominal,
                note: &format!(
                    "п. 286.2 ПКУ: щороку не пізніше {}; п. 49.20 — перенесення з вихідного",
                    module_sdk_ledger::kernel::format_date_ua(nominal)
                ),
            },
        );
        for kind in kinds {
            self.land_payments(kind.tax())?;
        }
        Ok(())
    }

    fn land_payments(&mut self, tax: LocalTax) -> Result<()> {
        let year = self.year;
        for month in year.first_period().through(year.last_period()) {
            let nominal = land_payment_nominal(self.ctx, month)?;
            self.pays.push(Pay {
                tax,
                period: format!("{year}-{:02}", month.month()),
                label: format!("{} за {}", tax.label(), month.label_ua()),
                from: month.first_day(),
                to: month.last_day(),
                nominal,
                note: "п. 287.3 ПКУ: протягом 30 календарних днів, що настають за останнім днем місяця",
            });
        }
        Ok(())
    }

    /// The returns of the property tax. Returns its taxes that have quarterly advances.
    fn property(&mut self, communities: &mut Communities) -> Result<Vec<LocalTax>> {
        let mut taxes: Vec<LocalTax> = Vec::new();
        for estate in &objects::estates(self.ctx, self.org)? {
            let community = communities.get(self.ctx, estate.community)?.clone();
            let Ok(Some(_)) = property::estate_year(self.ctx, estate, &community, self.year)?
            else {
                continue;
            };
            if !taxes.contains(&estate.tax()) {
                taxes.push(estate.tax());
            }
            if self.arose_in_year(estate.owned_from)
                // «не діє» before 01.01.2015: no event of an object of those years
                && let Some(days) = NEW_PROPERTY_DECLARATION_DAYS.on(self.ctx, estate.owned_from)?
            {
                self.new_object_return(
                    j0302108::FORM,
                    estate.owned_from,
                    ReturnText {
                        tax: estate.tax(),
                        label: &format!(
                            "Декларація з податку на нерухоме майно: новий об'єкт «{}»",
                            estate.name
                        ),
                        nominal: dates::add_days(estate.owned_from, days.get()),
                        note: "пп. 266.7.5 ПКУ: протягом 30 календарних днів з дня виникнення права власності",
                    },
                );
            }
        }

        if !taxes.is_empty()
            && let Some(nominal) = self.property_transport_day
        {
            self.annual_return(
                j0302108::FORM,
                ReturnText {
                    tax: LocalTax::PropertyNonResidential,
                    label: "Декларація з податку на нерухоме майно на рік",
                    nominal,
                    note: &format!(
                        "пп. 266.7.5 ПКУ: останній день подання — {}; п. 49.20 — перенесення з вихідного",
                        module_sdk_ledger::kernel::format_date_ua(nominal)
                    ),
                },
            );
        }
        Ok(taxes)
    }

    /// The returns of the transport tax. Returns the tax if some car is taxed in the year.
    fn transport(&mut self) -> Result<Option<LocalTax>> {
        let mut taxed = None;
        for car in objects::cars(self.ctx, self.org)? {
            if transport::car_year(self.ctx, &car, self.year)?.is_none() {
                continue;
            }
            taxed = Some(LocalTax::Transport);
            if self.arose_in_year(car.registered_on) {
                self.new_object_return(
                    j0303604::FORM,
                    car.registered_on,
                    ReturnText {
                        tax: LocalTax::Transport,
                        label: &format!(
                            "Декларація з транспортного податку: автомобіль «{}»",
                            car.name
                        ),
                        nominal: next_month_same_day(car.registered_on),
                        note: "пп. 267.6.4 ПКУ: протягом місяця з дня виникнення права власності (тлумачення ще звіряємо)",
                    },
                );
            }
        }

        if taxed.is_some()
            && let Some(nominal) = self.property_transport_day
        {
            self.annual_return(
                j0303604::FORM,
                ReturnText {
                    tax: LocalTax::Transport,
                    label: "Декларація з транспортного податку на рік",
                    nominal,
                    note: &format!(
                        "пп. 267.6.4 ПКУ: останній день подання — {}; п. 49.20 — перенесення з вихідного",
                        module_sdk_ledger::kernel::format_date_ua(nominal)
                    ),
                },
            );
        }
        Ok(taxed)
    }

    /// The quarterly advance payments of the property and transport taxes.
    fn quarter_advances(&mut self, taxes: impl Iterator<Item = LocalTax>) -> Result<()> {
        let year = self.year;
        for tax in taxes {
            for (q, start, end) in quarters(year) {
                // «не діє» before 01.01.2015: no advance of a quarter of those years
                let Some(nominal) = quarter_advance_nominal(self.ctx, end)? else {
                    continue;
                };
                self.pays.push(Pay {
                    tax,
                    period: quarter_key(year, q),
                    label: format!("{} за {q} квартал {year} р.", tax.label()),
                    from: start.first_day(),
                    to: end.last_day(),
                    nominal,
                    note: "пп. 266.10.1 «б», 267.8.1 «б» ПКУ: до 30 числа місяця, що настає за кварталом — останній день 29-те (ЗІР 106.08 № 35784)",
                });
            }
        }
        Ok(())
    }

    /// The environmental tax and the water rent: a return and a payment for every quarter, if the
    /// organization has a source of emissions or of water.
    fn quarter_returns(&mut self) -> Result<()> {
        let policy = self.ctx.policy(self.org, self.year.last_day())?;
        let count = PaymentCount::of_policy(&policy)?;
        for source in [QuarterForm::ECO, QuarterForm::WATER] {
            if self
                .ctx
                .catalog_items(source.catalog, Some(self.org))?
                .is_empty()
            {
                continue;
            }
            for quarter in quarters(self.year) {
                self.quarter_return(&source, quarter, count)?;
            }
        }
        Ok(())
    }

    fn quarter_return(
        &mut self,
        form: &QuarterForm,
        (q, start, end): (u32, Period, Period),
        count: PaymentCount,
    ) -> Result<()> {
        let year = self.year;
        let nominal = self
            .cal
            .filing_deadline(FilingPeriod::Quarter, end.last_day())?;
        let deadlines = self.cal.filing_deadlines(nominal, count)?;
        let period = quarter_key(year, q);
        let row = self.return_row(
            form.form,
            &period,
            &ReturnText {
                tax: form.tax,
                label: &format!("{} за {q} квартал {year} р.", form.title),
                nominal,
                note: &format!(
                    "пп. 49.18.2, {}: протягом 40 календарних днів після кварталу; п. 49.20 — перенесення з вихідного",
                    form.filing_norm
                ),
            },
        );
        self.returns.push(Return {
            row,
            form: form.form,
            // The key of the period is the module's own (`quarter_key`).
            period: ReportPeriod::parse(&period).map_err(|e| {
                Error::internal(format!(
                    "календар місцевих податків: період «{period}»: {e}"
                ))
            })?,
            event: None,
        });
        self.pays.push(Pay {
            tax: form.tax,
            period,
            label: format!("{} за {q} квартал {year} р.", form.tax.label()),
            from: start.first_day(),
            to: end.last_day(),
            nominal: deadlines.pay_nominal,
            note: match count {
                PaymentCount::FromUnmoved => form.pay_note_unmoved,
                PaymentCount::FromMoved => form.pay_note_moved,
            },
        });
        Ok(())
    }

    /// The right to the object arose in the year, after its first day.
    fn arose_in_year(&self, on: NaiveDate) -> bool {
        self.year.contains(on) && on > self.year.first_day()
    }

    fn annual_return(&mut self, form: &'static str, text: ReturnText<'_>) {
        let row = self.return_row(form, &self.year.to_string(), &text);
        self.returns.push(Return {
            row,
            form,
            period: ReportPeriod::year(self.year),
            event: None,
        });
    }

    fn new_object_return(&mut self, form: &'static str, arose: NaiveDate, text: ReturnText<'_>) {
        let year = self.year;
        let mut row = self.return_row(form, &year.to_string(), &text);
        row.key = format!("declaration:{form}:{year}:{arose}");
        self.returns.push(Return {
            row,
            form,
            period: ReportPeriod::year(year),
            event: Some(arose),
        });
    }

    fn return_row(&self, form: &str, period: &str, text: &ReturnText<'_>) -> Obligation {
        let due = self.cal.next_working_day(text.nominal);
        Obligation {
            key: format!("declaration:{form}:{period}"),
            kind: ObligationKind::Declaration,
            tax: text.tax.code().to_string(),
            tax_label: text.tax.label().to_string(),
            form: Some(form.to_string()),
            period: period.to_string(),
            label: text.label.to_string(),
            due,
            due_nominal: text.nominal,
            weekend: due != text.nominal,
            due_note: text.note.to_string(),
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            balance: Amount::ZERO,
            status: Status::Due,
            communities: Vec::new(),
        }
    }

    /// The payments of the year with what was accrued and paid.
    fn payment_rows(&self) -> Result<Vec<Obligation>> {
        let mut rows: Vec<Obligation> = self.pays.iter().map(|p| self.payment_row(p)).collect();
        let mut names: BTreeMap<Id, String> = BTreeMap::new();
        for ((tax, community), flow) in &flows(self.ctx, self.org)? {
            for share in self.shares(payment_tax(*tax), flow) {
                let Some(row) = rows.get_mut(share.pay) else {
                    continue;
                };
                row.accrued += share.accrued;
                row.paid += share.paid;
                let Some(community) = community else {
                    continue;
                };
                if share.accrued.is_zero() && share.paid.is_zero() {
                    continue;
                }
                row.communities.push(CommunityPart {
                    community: community.id(),
                    name: self.name_of(community.id(), &mut names)?,
                    accrued: share.accrued,
                    paid: share.paid,
                    balance: share.accrued - share.paid,
                });
            }
        }

        let today = self.ctx.today();
        for row in &mut rows {
            row.balance = row.accrued - row.paid;
            row.status = if row.accrued.is_positive() && !row.balance.is_positive() {
                Status::Done
            } else if today > row.due && row.balance.is_positive() {
                Status::Overdue
            } else {
                Status::Due
            };
        }
        Ok(rows)
    }

    fn payment_row(&self, pay: &Pay) -> Obligation {
        let due = self.cal.payment_due(pay.nominal);
        Obligation {
            key: format!("payment:{}:{}", pay.tax.code(), pay.period),
            kind: ObligationKind::Payment,
            tax: pay.tax.code().to_string(),
            tax_label: pay.tax.label().to_string(),
            form: None,
            period: pay.period.clone(),
            label: pay.label.clone(),
            due,
            due_nominal: pay.nominal,
            weekend: due != pay.nominal,
            due_note: format!(
                "{}; п. 57.1 ПКУ — строк сплати, що припадає на вихідний, переноситься на наступний операційний день",
                pay.note
            ),
            accrued: Amount::ZERO,
            paid: Amount::ZERO,
            balance: Amount::ZERO,
            status: Status::Due,
            communities: Vec::new(),
        }
    }

    /// What `flow` accrued for each payment of `tax` and what its payments cover. The oldest debt
    /// goes first: the year's payments cover the debt of previous years, then fill the obligations
    /// in the order of deadlines.
    fn shares(&self, tax: LocalTax, flow: &Flow) -> Vec<Share> {
        let jan1 = self.year.first_day();
        let sum = |moves: &[(NaiveDate, Amount)], takes: &dyn Fn(NaiveDate) -> bool| {
            moves
                .iter()
                .filter(|(day, _)| takes(*day))
                .fold(Amount::ZERO, |total, (_, amount)| total + *amount)
        };
        let before = |day: NaiveDate| day < jan1;
        let since = |day: NaiveDate| day >= jan1;
        let opening =
            (sum(&flow.accruals, &before) - sum(&flow.payments, &before)).max_of(Amount::ZERO);
        let mut pool = (sum(&flow.payments, &since) - opening).max_of(Amount::ZERO);

        let mut shares = Vec::new();
        for (index, pay) in self.pays.iter().enumerate() {
            if pay.tax != tax {
                continue;
            }
            let accrued = sum(&flow.accruals, &|day| day >= pay.from && day <= pay.to);
            let paid = accrued.min_of(pool).max_of(Amount::ZERO);
            pool -= paid;
            shares.push(Share {
                pay: index,
                accrued,
                paid,
            });
        }
        shares
    }

    fn name_of(&self, community: Id, names: &mut BTreeMap<Id, String>) -> Result<String> {
        if let Some(name) = names.get(&community) {
            return Ok(name.clone());
        }
        let name = match self.ctx.catalog_item_opt(&community)? {
            Some(card) => card.name,
            // The amounts count in the row even when the community has no card to name it.
            None => String::new(),
        };
        names.insert(community, name.clone());
        Ok(name)
    }

    /// The returns with their state. A return is given to the DPS once the submission journal has
    /// it exported or filed, by its filing state (`module_sdk_ledger::xml::filing`: a receipt, or
    /// the accountant's mark in the reporting calendar or the grid, counts too).
    fn filed_returns(self) -> Result<Vec<Obligation>> {
        let book = filing::book(self.ctx, self.org)?;
        let today = self.ctx.today();
        let mut rows = Vec::with_capacity(self.returns.len());
        for mut item in self.returns {
            let filing = book.state(item.form, &item.period, None);
            // A declaration of an object of the middle of the year is another filing than the
            // annual one: only a file or a mark since the day of the right can hold it.
            let since_event = |day: Option<NaiveDate>| {
                item.event
                    .is_none_or(|event| day.is_some_and(|d| d >= event))
            };
            let done = match filing.state() {
                FilingKind::Filed => since_event(filing.filed_on().max(filing.exported_on())),
                FilingKind::Exported => since_event(filing.exported_on()),
                FilingKind::NotFiled | FilingKind::BeforeStart | FilingKind::Rejected => false,
            };
            item.row.status = if done {
                Status::Done
            } else if today > item.row.due {
                Status::Overdue
            } else {
                Status::Due
            };
            rows.push(item.row);
        }
        Ok(rows)
    }
}

/// The part of a money flow that belongs to one payment.
struct Share {
    /// The index of the payment in [`Plan::pays`].
    pay: usize,
    accrued: Amount,
    paid: Amount,
}

/// The tax whose payments hold the accruals of `tax`: the environmental tax on CO₂, the
/// discharges, the waste and the radioactive waste go with the environmental tax of the quarter
/// (one declaration J0302006).
fn payment_tax(tax: LocalTax) -> LocalTax {
    match tax {
        LocalTax::EcoCo2
        | LocalTax::EcoDischarge
        | LocalTax::EcoWaste
        | LocalTax::EcoRadioactive => LocalTax::Eco,
        LocalTax::LandTax
        | LocalTax::LandRent
        | LocalTax::PropertyResidential
        | LocalTax::PropertyNonResidential
        | LocalTax::Transport
        | LocalTax::Eco
        | LocalTax::WaterRent => tax,
    }
}

/// A quarterly return with its payment: what the calendar says of it.
struct QuarterForm {
    /// The catalog of the sources; without a card there is no return.
    catalog: &'static str,
    form: &'static str,
    tax: LocalTax,
    title: &'static str,
    filing_norm: &'static str,
    /// The note of the payment deadline counted from the unmoved 40th day.
    pay_note_unmoved: &'static str,
    /// The note of the payment deadline counted from the day moved off a day off.
    pay_note_moved: &'static str,
}

impl QuarterForm {
    const ECO: QuarterForm = QuarterForm {
        catalog: EmissionSource::CODE,
        form: j0302006::FORM,
        tax: LocalTax::Eco,
        title: "Декларація екологічного податку",
        filing_norm: "п. 250.2 ПКУ",
        pay_note_unmoved: "п. 250.2, п. 57.1 ПКУ: протягом 10 календарних днів після граничного строку подання декларації — від 40-го дня, як у податковому календарі ДПС",
        pay_note_moved: "п. 250.2, п. 57.1 ПКУ: протягом 10 календарних днів після граничного строку подання декларації — від перенесеного з вихідного дня (п. 49.20; облікова політика)",
    };

    const WATER: QuarterForm = QuarterForm {
        catalog: WaterSource::CODE,
        form: j0800108::FORM,
        tax: LocalTax::WaterRent,
        title: "Декларація з рентної плати",
        filing_norm: "п. 257.5 ПКУ",
        pay_note_unmoved: "п. 257.5, п. 57.1 ПКУ: протягом 10 календарних днів після граничного строку подання декларації — від 40-го дня, як у податковому календарі ДПС",
        pay_note_moved: "п. 257.5, п. 57.1 ПКУ: протягом 10 календарних днів після граничного строку подання декларації — від перенесеного з вихідного дня (п. 49.20; облікова політика)",
    };
}
