//! The part of the step `fop.lease_depreciation` for the paid taxes that are no expense of an
//! entrepreneur on the general system (пп. 177.4.3 ПКУ): a release before this one booked them in
//! the months closed by then. The program does not change a closed month: within the year the first
//! open month gets a new record («Внесення виправлень здійснюється шляхом створення нового запису»,
//! Порядок № 261 розд. I п. 3), and for a past year there is only the warning with the sum
//! (п. 50.1 ПКУ).

use std::collections::BTreeMap;

use chrono::Datelike;

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::{OnDate, dates};
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord};

use super::fop_lease_depreciation::correcting;
use crate::calculators::supplier_expense::past_through;
use crate::domain::classify::{CashFact, Class};
use crate::domain::tax_expense::Standing;
use crate::model::changed_rules::TAX_PAYMENTS;
use crate::model::status::{System, Timeline, org_kind};
use crate::queries::income::classified_movements;
use crate::queries::paid_taxes::{PaidTaxes, Verdict};
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::rules::notices::FopNotice;

/// The sums by tax, in the order of the payments.
type ByTax = Vec<(Ref<Tax>, Amount)>;

/// The payments of ПДВ of the days whose period is not known: no expense until it is named.
/// `closed`: the days are of the months closed before the update, whose expenses hold them.
fn of_unknown_month(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    days: (Date, Date),
    closed: bool,
) -> Result<Vec<Diagnostic>> {
    let mut taxes = PaidTaxes::default();
    let mut out = Vec::new();
    for (paid, system) in paid_taxes(ctx, org, timeline, days)? {
        let Some(tax) = taxes.of(ctx, &paid)? else {
            continue;
        };
        if system != System::General
            || taxes.verdict(ctx, timeline, &paid, tax)? != Verdict::VatOfUnknownMonth
        {
            continue;
        }
        out.push(
            Notice::new(
                FopNotice::VatPaymentMonthUnknown,
                format!(
                    "ПДВ {} грн, сплачений {}: реєстрація платником ПДВ змінювалася, а за який місяць сплачено, не вказано. {}",
                    format::amount(paid.amount),
                    super::date(paid.moment.date),
                    if closed {
                        "Програма вважає його податком платника ПДВ, тобто не витратою. Якщо це ПДВ за період без реєстрації, відкрийте місяць платежу і вкажіть «ПДВ за місяць»"
                    } else {
                        "До витрат його не включено"
                    },
                ),
            )
            .link(Link::Document { id: paid.recorder })
            .into(),
        );
    }
    Ok(out)
}

/// The warning that the book of an entrepreneur on the single tax holds the paid ПДВ of the months
/// closed before the update, in the first open month after them. The program does not change what
/// the book of a closed month says; the tax does not depend on it.
pub(super) fn of_closed_book(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Option<Notice>> {
    let Some(former) = module_sdk_ledger::rule_start::fixed_through(ctx, org, &TAX_PAYMENTS)?
    else {
        return Ok(None);
    };
    let Some(first) = first_day(timeline) else {
        return Ok(None);
    };
    if Period::of(dates::next_day(former)) != period || org_kind(ctx, org)? == OrgKind::Legal {
        return Ok(None);
    }

    let mut taxes = PaidTaxes::default();
    let mut years: BTreeMap<i32, Amount> = BTreeMap::new();
    for (paid, system) in paid_taxes(ctx, org, timeline, (first, former))? {
        let Some(tax) = taxes.of(ctx, &paid)? else {
            continue;
        };
        if system == System::Single && taxes.standing(ctx, tax)? == Standing::Vat {
            *years.entry(paid.moment.date.year()).or_default() += paid.amount;
        }
    }
    if years.is_empty() {
        return Ok(None);
    }
    let sums: Vec<String> = years
        .iter()
        .map(|(year, sum)| format!("{year} рік — {} грн", format::amount(*sum)))
        .collect();
    Ok(Some(Notice::new(
        FopNotice::VatPaymentInClosedBook,
        format!(
            "Графа 7 розділу II «Витрати» за закриті місяці містить сплачений до бюджету ПДВ: {}. Програма закритих місяців не змінила",
            sums.join(", ")
        ),
    )))
}

/// Adds the correction of the closed months of the year and the warnings, when `period` is the
/// first open month after them.
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    let former = module_sdk_ledger::rule_start::fixed_through(ctx, org, &TAX_PAYMENTS)?;
    let open_from = match former {
        Some(last) => period.first_day().max(dates::next_day(last)),
        None => period.first_day(),
    };
    let days = (open_from, period.last_day());
    if days.0 <= days.1 {
        out.diagnostics
            .extend(of_unknown_month(ctx, org, timeline, days, false)?);
    }
    let Some(former) = former else {
        return Ok(());
    };
    if Period::of(dates::next_day(former)) != period {
        return Ok(());
    }
    if let Some(first) = first_day(timeline) {
        let unknown = of_unknown_month(ctx, org, timeline, (first, former), true)?;
        out.diagnostics.extend(unknown);
    }

    let past = past_through(former);
    // The former rule may end inside the month (the date that forbids changes): what was paid in the
    // days of the month is a record of its own.
    let (mut of_year, mut of_month) = (ByTax::new(), ByTax::new());
    let mut past_years: BTreeMap<i32, ByTax> = BTreeMap::new();
    for (date, tax, amount) in booked(ctx, org, timeline, former)? {
        let sums = if date <= past {
            past_years.entry(date.year()).or_default()
        } else {
            &mut of_year
        };
        add_to(sums, tax, amount);
        if date >= period.first_day() {
            add_to(&mut of_month, tax, amount);
        }
    }

    let before = period.prev().last_day();
    for (tax, amount) in &of_year {
        let own: Amount = of_month
            .iter()
            .filter(|(t, _)| t == tax)
            .map(|(_, a)| *a)
            .sum();
        for (amount, day) in [(*amount - own, before), (own, period.first_day())] {
            if !amount.is_zero() {
                let record = correcting(correction(*tax, amount), day, period);
                out.movements.movement(record);
            }
        }
    }
    if !of_year.is_empty() {
        out.diagnostics.push(
            Notice::new(
                FopNotice::TaxPaymentCorrected,
                format!(
                    "{}: з витрат року вилучено сплачені податки, які не є витратами, {} — попередня версія програми включила їх до витрат закритих місяців. Авансові платежі ПДФО й військового збору за минулі квартали цього року могли бути занижені",
                    period.label_ua(),
                    named(ctx, &of_year)?
                ),
            )
            .into(),
        );
    }
    for (year, sums) in &past_years {
        out.diagnostics.push(
            Notice::new(
                FopNotice::TaxPaymentPastYear,
                format!(
                    "Витрати {year} року містять сплачені податки, які не є витратами, {}: програма їх не змінила",
                    named(ctx, sums)?
                ),
            )
            .into(),
        );
    }
    Ok(())
}

fn add_to(sums: &mut ByTax, tax: Ref<Tax>, amount: Amount) {
    match sums.iter_mut().find(|(t, _)| *t == tax) {
        Some((_, sum)) => *sum += amount,
        None => sums.push((tax, amount)),
    }
}

/// The first day the entrepreneur has a status in the books.
fn first_day(timeline: &Timeline) -> Option<Date> {
    timeline.records.iter().map(|r| r.valid_from).min()
}

/// The payments to the budget of the days, with the system of the day of each.
fn paid_taxes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    (from, to): (Date, Date),
) -> Result<Vec<(CashFact, System)>> {
    let mut out = Vec::new();
    for (paid, class) in classified_movements(ctx, org, from, to)? {
        if class != Class::Expense(ExpenseKind::Taxes) {
            continue;
        }
        if let Some(status) = timeline.on(paid.moment.date).map(OnDate::into_value) {
            out.push((paid, status.system));
        }
    }
    Ok(out)
}

/// The taxes that the former rule booked as expenses and that are none, by the date of the payment.
fn booked(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    former: Date,
) -> Result<Vec<(Date, Ref<Tax>, Amount)>> {
    let Some(first) = first_day(timeline) else {
        return Ok(Vec::new());
    };
    let mut taxes = PaidTaxes::default();
    let mut out = Vec::new();
    for (paid, system) in paid_taxes(ctx, org, timeline, (first, former))? {
        let Some(tax) = taxes.of(ctx, &paid)? else {
            continue;
        };
        if system == System::General
            && taxes.verdict(ctx, timeline, &paid, tax)? != Verdict::Expense
        {
            out.push((paid.moment.date, tax, paid.amount));
        }
    }
    Ok(out)
}

/// The record that takes the payments of a tax out of the expenses of the year.
fn correction(tax: Ref<Tax>, amount: Amount) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Taxes,
        counterparty: None,
        employee: None,
        tax: Some(tax),
        amount: -amount,
        gross: -amount,
        vat: Amount::ZERO,
        asset: None,
    }
    .receipt()
}

/// «5 000,00 грн (ПДВ — 4 400,00, Акцизний податок — 600,00)».
fn named(ctx: &ReadCtx<'_>, sums: &ByTax) -> Result<String> {
    let total: Amount = sums.iter().map(|(_, a)| *a).sum();
    let mut names = Vec::with_capacity(sums.len());
    for (tax, amount) in sums {
        let name = ctx.catalog_item_of(Tax::CODE, &tax.id())?.name;
        names.push(format!("{name} — {}", format::amount(*amount)));
    }
    Ok(format!(
        "{} грн ({})",
        format::amount(total),
        names.join(", ")
    ))
}
