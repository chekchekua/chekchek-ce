//! The part of the step `fop.lease_depreciation` for what a release before this one counted in the
//! expenses of the closed months by the former rule ([`SUPPLIER_PAYMENTS`]), besides the payments for
//! assets and goods ([`super::asset_payments`]):
//!
//! * the VAT in the price of a supplier, which it took out of the expense of an entrepreneur who is
//!   no VAT payer (п. 177.3 ПКУ). The first open month of the same year gets a record with it
//!   («Внесення виправлень здійснюється шляхом створення нового запису», Порядок № 261 розд. I п. 3);
//! * the expenses of the days of the single tax in the net income of the general system
//!   ([`crate::queries::general::ExpenseDays`]). The register holds them rightly, so there is no
//!   record: the advance payment of the next quarter takes the difference by itself. What of them is
//!   an expense of the general system, the services received there and the goods sold there, comes
//!   back with a record: the services here, the goods in [`super::goods_payments`].
//!
//! A year that is over gets only the warning with the sum (п. 50.1 ПКУ).
//!
//! [`SUPPLIER_PAYMENTS`]: crate::model::changed_rules::SUPPLIER_PAYMENTS

use std::collections::BTreeMap;

use chrono::Datelike;

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;

use super::asset_payments::{self, Month};
use super::fop_lease_depreciation::correcting;
use super::goods_payments;
use crate::calculators::goods_expense::Books;
use crate::calculators::supplier_expense::{
    ReceivedAfterSingle, past_through, received_after_single,
};
use crate::model::status::Timeline;
use crate::queries::general::{taxed_through, untaxed_by_single};
use crate::queries::supplier_deals::{DealKey, Money, SupplierDeal, deals};
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::rules::notices::FopNotice;

/// What the former rule did to the expenses of a year.
#[derive(Default)]
struct OfYear {
    /// The VAT it took out of the expenses of one who is no VAT payer.
    vat: Amount,
    /// The part of `vat` paid before the first open month.
    vat_before: Amount,
    /// The end of the last closed quarter for which the tax of the general system was counted.
    taxed: Option<Date>,
    /// The expenses of the days of the single tax in that tax that are none of the general system.
    on_single: Amount,
}

/// Adds the record and the warnings in the first open month after the former rule.
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    out: &mut StepOutcome,
) -> Result<()> {
    let Some(last) = month.first_after_former() else {
        return Ok(());
    };
    let past = past_through(last).year();
    let name = month.period.label_ua();
    let mut years = by_year(ctx, org, month, last)?;
    add_services(ctx, org, month, last, &mut years, out)?;
    leave_untaxed(ctx, org, month, past, &mut years)?;

    for (year, of_year) in years {
        let over = year <= past;
        if !of_year.vat.is_zero() {
            if !over {
                add_vat(month, &of_year, out);
            }
            out.diagnostics
                .push(vat_notice(&name, year, of_year.vat, over).into());
        }
        if of_year.on_single.is_positive() {
            out.diagnostics
                .push(single_notice(&name, year, of_year.on_single, over).into());
        }
    }
    Ok(())
}

/// Adds the services received on the general system for the money of the single tax to the expenses,
/// and takes them out of what is none of its expenses.
fn add_services(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    last: Date,
    years: &mut BTreeMap<i32, OfYear>,
    out: &mut StepOutcome,
) -> Result<()> {
    let past = past_through(last);
    let mut services = Vec::new();
    for (key, r) in services_of_single(ctx, org, month.timeline, last)? {
        let amount = r.money.gross - r.money.vat;
        let of_year = years.entry(r.paid_on.year()).or_default();
        if of_year.taxed.is_some_and(|taxed| r.on <= taxed) {
            of_year.on_single -= amount;
        }
        // A past year is corrected by a clarifying return only.
        if r.on > past {
            let record = correcting(services_record(key, r.money), r.on, month.period);
            out.movements.movement(record);
            services.push((key, amount));
        }
    }
    if !services.is_empty() {
        let sums = asset_payments::named(ctx, &services)?;
        let notice = services_notice(&month.period.label_ua(), &sums);
        out.diagnostics.push(notice.into());
    }
    Ok(())
}

/// Leaves in the expenses of the single tax only what made the tax of the closed quarters smaller.
/// `past`: the last year that is over.
fn leave_untaxed(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    past: i32,
    years: &mut BTreeMap<i32, OfYear>,
) -> Result<()> {
    let books = Books::of(ctx, org, month.timeline)?;
    for (year, of_year) in years {
        let Some(taxed) = of_year.taxed.filter(|_| of_year.on_single.is_positive()) else {
            continue;
        };
        let days = (Period::of(taxed).year_start().first_day(), taxed);
        let left = of_year.on_single - goods_payments::sold_of_single(ctx, &books, days)?;
        // The return of a past year is made by its book, which has these expenses.
        of_year.on_single = if *year <= past {
            left
        } else {
            untaxed_by_single(ctx, org, month.timeline, taxed, left)?
        };
    }
    Ok(())
}

/// Adds the VAT of the closed days: the former rule may end inside the month (the date that forbids
/// changes), and the days of the month have a record of their own.
fn add_vat(month: &Month<'_>, of_year: &OfYear, out: &mut StepOutcome) {
    let start = month.period.first_day();
    let of_month = of_year.vat - of_year.vat_before;
    for (vat, day) in [
        (of_year.vat_before, dates::prev_day(start)),
        (of_month, start),
    ] {
        if !vat.is_zero() {
            let record = correcting(vat_record(vat), day, month.period);
            out.movements.movement(record);
        }
    }
}

/// The rows of the expenses through the day `last` by year.
fn by_year(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    last: Date,
) -> Result<BTreeMap<i32, OfYear>> {
    let timeline = month.timeline;
    let mut out: BTreeMap<i32, OfYear> = BTreeMap::new();
    let q = MovementQuery::new(EXPENSE, *org).through(MomentBound::end_of_day(last));
    for m in ctx.movements(&q)? {
        let day = m.moment.date;
        let r = ExpenseRecord::from_movement(&m)?;
        let of_year = out.entry(day.year()).or_insert_with(|| OfYear {
            taxed: taxed_through(timeline, last.min(end_of_year(day))),
            ..OfYear::default()
        });
        if timeline.taxed_single_on(day) {
            // A quarter of the single tax itself has no tax of the general system to correct.
            if of_year.taxed.is_some_and(|taxed| day <= taxed) {
                of_year.on_single += r.amount;
            }
        } else if timeline.general_on(day) && !timeline.vat_payer_on(day) {
            of_year.vat += r.vat;
            if day < month.period.first_day() {
                of_year.vat_before += r.vat;
            }
        }
    }
    Ok(out)
}

fn end_of_year(day: Date) -> Date {
    Year::of(day).last_day()
}

/// The services that the closed months received on the general system for the money of the days of
/// the single tax.
fn services_of_single(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    last: Date,
) -> Result<Vec<(DealKey, ReceivedAfterSingle)>> {
    let through = MomentBound::end_of_day(last);
    let mut out = Vec::new();
    for key in deals(ctx, org, Some(through))? {
        let deal = SupplierDeal::load(ctx, org, key, Some(through))?;
        let received = received_after_single(&deal, timeline).into_iter();
        out.extend(received.filter(|r| r.on <= last).map(|r| (key, r)));
    }
    Ok(out)
}

/// The record that puts the VAT in the prices of the suppliers into the expenses of the year.
fn vat_record(vat: Amount) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Goods,
        counterparty: None,
        employee: None,
        tax: None,
        amount: vat,
        gross: Amount::ZERO,
        vat: -vat,
        asset: None,
    }
    .receipt()
}

/// The record that puts the services received for the money of the single tax into the expenses.
fn services_record(key: DealKey, money: Money) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Goods,
        counterparty: Some(key.supplier),
        employee: None,
        tax: None,
        amount: money.gross - money.vat,
        gross: money.gross,
        vat: money.vat,
        asset: None,
    }
    .receipt()
}

fn services_notice(month: &str, sums: &str) -> Notice {
    Notice::new(
        FopNotice::ServicesAfterSingleTax,
        format!(
            "{month}: до витрат року додано {sums} — послуги, отримані в закритих місяцях на загальній системі, а оплачені ще на єдиному податку. Попередня версія програми врахувала їх датою оплати. Податковий кодекс прямо не каже, чи є вони витратою"
        ),
    )
}

fn vat_notice(month: &str, year: i32, vat: Amount, over: bool) -> Notice {
    let vat = format::amount(vat);
    if over {
        return Notice::new(
            FopNotice::SupplierVatPastYear,
            format!(
                "Витрати {year} року менші на {vat} грн: попередня версія програми відняла від оплат постачальникам ПДВ, хоча підприємець не був платником ПДВ. Програма їх не змінила"
            ),
        );
    }
    Notice::new(
        FopNotice::SupplierVatAdded,
        format!(
            "{month}: до витрат року додано {vat} грн — ПДВ у ціні постачальників. Попередня версія програми відняла його від оплат закритих місяців, хоча підприємець не платник ПДВ. ПДФО, військовий збір і ЄСВ за закриті місяці цього року могли бути завищені"
        ),
    )
}

fn single_notice(month: &str, year: i32, expenses: Amount, over: bool) -> Notice {
    let expenses = format::amount(expenses);
    if over {
        return Notice::new(
            FopNotice::SingleTaxExpensesPastYear,
            format!(
                "У розрахунок ПДФО й військового збору за {year} рік увійшли витрати днів єдиного податку, {expenses} грн. Програма розрахунку не змінила"
            ),
        );
    }
    Notice::new(
        FopNotice::SingleTaxExpensesLeftOut,
        format!(
            "{month}: витрати днів єдиного податку, {expenses} грн, більше не зменшують ПДФО й військовий збір. Попередня версія програми врахувала їх у закритих кварталах цього року, тож авансові платежі за них могли бути занижені. Різницю програма нарахує наприкінці кварталу"
        ),
    )
}
