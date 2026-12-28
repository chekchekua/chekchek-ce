//! The part of the step `fop.lease_depreciation` for the payments to suppliers of an entrepreneur
//! on the general system: what the accountant should look at in the month (an advance that is no
//! expense yet, a payment of a debt for an asset and other things, a payment for services that
//! brought an asset), and the payments that a release before this one booked as an expense in full
//! in the months closed by then: for assets, and the advances nothing is received for.
//!
//! Such a payment is no expense (пп. 177.4.5 ПКУ), and the program does not change a closed month.
//! Within the year the correction is a new record of the first open month («Внесення виправлень
//! здійснюється шляхом створення нового запису», Порядок № 261 розд. I п. 3: the book is
//! cumulative within the year). An expense of a past year is corrected by a clarifying return
//! (п. 50.1 ПКУ) and never in the expenses of the current one, so there is only the warning with
//! the sum.

use std::collections::BTreeSet;

use chrono::Datelike;

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, RegisterRecord};

use super::fop_lease_depreciation::correcting;
use super::goods_payments::{self, PaidGoods};
use crate::calculators::supplier_expense::{
    former_rule_through, past_through, received_after_single,
};
use crate::domain::payment_matching::{Match, Purpose, Subject};
use crate::model::status::Timeline;
use crate::queries::goods_movements::Goods;
use crate::queries::supplier_deals::{DealKey, Money, SupplierDeal, deals};
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::rules::notices::FopNotice;

/// The month of the step and the payments of the former rule.
pub(super) struct Month<'a> {
    pub period: Period,
    pub timeline: &'a Timeline,
    /// The last day of the former rule: the payments through it are expenses in full.
    former: Option<Date>,
}

impl<'a> Month<'a> {
    pub fn of(ctx: &ReadCtx<'_>, org: &Id, timeline: &'a Timeline, period: Period) -> Result<Self> {
        Ok(Month {
            period,
            timeline,
            former: former_rule_through(ctx, org)?,
        })
    }

    /// The months of the year closed by the former rule, when this one is the first open month
    /// after them.
    pub fn closed_before(&self) -> Option<(Period, Period)> {
        let first_open = Period::of(dates::next_day(self.former?));
        let start = self.period.year_start();
        (self.period == first_open && start < self.period).then(|| (start, self.period.prev()))
    }

    /// The last day of the former rule, when this month is the first open one after it.
    pub fn first_after_former(&self) -> Option<Date> {
        self.former
            .filter(|last| Period::of(dates::next_day(*last)) == self.period)
    }

    fn general(&self, date: Date) -> bool {
        self.timeline.general_on(date)
    }

    /// Whether the former rule booked the payment dated `date` as an expense.
    fn former(&self, date: Date) -> bool {
        self.former.is_some_and(|last| date <= last) && self.general(date)
    }

    /// Whether the payment of the former rule dated `date` is in a year that was over by its end.
    fn past(&self, date: Date) -> bool {
        self.former.is_some_and(|last| date <= past_through(last))
    }

    /// Whether this month corrects the payment of the former rule dated `date`: it is the first open
    /// month, and the payment is an expense of its year.
    fn corrects(&self, date: Date) -> bool {
        self.first_after_former().is_some() && self.former(date) && !self.past(date)
    }

    /// Whether what the receipt of `date` says of a payment of the former rule is settled in this
    /// month: the month of the receipt, or the first open one for the receipts of the closed.
    fn settles(&self, date: Date) -> bool {
        let first_open = self.former.map(|last| Period::of(dates::next_day(last)));
        first_open.is_some_and(|first| Period::of(date).max(first) == self.period)
    }
}

/// The sums of the month by supplier.
#[derive(Default)]
struct Found {
    advances: Vec<(DealKey, Amount)>,
    mixed: Vec<(DealKey, Amount)>,
    services_for_assets: Vec<(DealKey, Amount)>,
    /// The payments of the former rule for assets, with their days.
    corrected: Vec<(DealKey, Money, Date)>,
    /// The advances of the former rule that nothing is received for, with their days.
    former_advances: Vec<(DealKey, Money, Date)>,
    past_years: Vec<(i32, DealKey, Money)>,
    /// Services received in the month for the money paid on the single tax.
    after_single: Vec<(DealKey, Amount)>,
    goods: PaidGoods,
}

/// Adds the corrections of the closed months and the warnings of the month.
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    out: &mut StepOutcome,
) -> Result<()> {
    let through = MomentBound::end_of_day(month.period.last_day());
    let mut found = Found::default();
    for key in deals(ctx, org, Some(through))? {
        let deal = SupplierDeal::load(ctx, org, key, Some(through))?;
        look(&deal, month, &mut found);
        look_at_former_advances(&deal, month, &mut found);
        let received = received_after_single(&deal, month.timeline);
        let of_month = received
            .iter()
            .filter(|r| Period::of(r.on) == month.period && !month.former(r.on));
        let net: Amount = of_month.map(|r| r.money.gross - r.money.vat).sum();
        if net.is_positive() {
            found.after_single.push((key, net));
        }
        look_at_goods(ctx, org, &deal, month, &mut found.goods)?;
    }
    for (key, money, day) in found.corrected.iter().chain(&found.former_advances) {
        let record = correcting(correction(*key, *money), *day, month.period);
        out.movements.movement(record);
    }
    for notice in found.notices(ctx, month.period)? {
        out.diagnostics.push(notice.into());
    }
    goods_payments::add(ctx, org, month, &found.goods, out)
}

/// What the payments for goods say in the month: what of them the former rule booked, and the
/// goods of the shops whose cost the program does not follow.
fn look_at_goods(
    ctx: &ReadCtx<'_>,
    org: &Id,
    deal: &SupplierDeal,
    month: &Month<'_>,
    found: &mut PaidGoods,
) -> Result<()> {
    let date = |step: usize| deal.steps[step].at.moment.date;
    let mut goods = Goods::of(ctx, org);
    for m in &deal.matching.matches {
        let expensed_when_paid = m.purpose == Some(Purpose::Services) && m.in_advance();
        if m.subject != Subject::Goods || expensed_when_paid {
            continue;
        }
        let (paid_on, on) = (date(m.payment), date(m.payment).max(date(m.receipt)));
        let money = deal.money(m.payment, m.amount, m.before);
        let net = money.gross - money.vat;
        if month.corrects(paid_on) {
            found.former += net;
            if paid_on < month.period.first_day() {
                found.former_before += net;
            }
        }
        if Period::of(on) == month.period
            && month.general(on)
            && goods
                .received(&deal.steps[m.receipt].at.recorder_id)?
                .is_empty()
        {
            found.of_shop += net;
        }
    }
    Ok(())
}

/// What the settlements of a contract say in the month.
fn look(deal: &SupplierDeal, month: &Month<'_>, found: &mut Found) {
    let date = |step: usize| deal.steps[step].at.moment.date;
    let paid_now = |payment: usize| {
        let paid_on = date(payment);
        Period::of(paid_on) == month.period && month.general(paid_on) && !month.former(paid_on)
    };
    let add = |list: &mut Vec<(DealKey, Amount)>, amount: Amount| {
        if amount.is_positive() {
            list.push((deal.key, amount));
        }
    };
    // Waiting for a receipt: whatever it is for, but the services (an expense already), the assets
    // and the upkeep (never one).
    let waiting = deal
        .matching
        .open
        .iter()
        .filter(|o| matches!(o.purpose, None | Some(Purpose::Goods)) && paid_now(o.payment))
        .map(|o| deal.gross(o.payment, o.amount))
        .sum();
    add(&mut found.advances, waiting);
    let mixed = deal
        .matching
        .mixed
        .iter()
        .filter(|p| paid_now(**p))
        .map(|p| deal.steps[*p].paid.gross)
        .sum();
    add(&mut found.mixed, mixed);
    let of_assets = |m: &&Match| m.subject == Subject::Asset;
    let services = deal
        .matching
        .matches
        .iter()
        .filter(of_assets)
        .filter(|m| {
            m.purpose == Some(Purpose::Services)
                && m.in_advance()
                && Period::of(date(m.receipt)) == month.period
                && month.general(date(m.payment))
        })
        .map(|m| deal.gross(m.payment, m.amount))
        .sum();
    add(&mut found.services_for_assets, services);

    for m in deal.matching.matches.iter().filter(of_assets) {
        let paid_on = date(m.payment);
        let money = deal.money(m.payment, m.amount, m.before);
        if month.corrects(paid_on) {
            found.corrected.push((deal.key, money, paid_on));
        } else if month.former(paid_on)
            && month.past(paid_on)
            && month.settles(date(m.receipt).max(paid_on))
        {
            found.past_years.push((paid_on.year(), deal.key, money));
        }
    }
}

/// The advances of the year that the former rule booked and nothing is received for by the end of
/// the first open month: waiting, or returned by the supplier. What comes for them later is an
/// expense by the rule in force (`calculators::supplier_expense::taken_out`).
fn look_at_former_advances(deal: &SupplierDeal, month: &Month<'_>, found: &mut Found) {
    let booked = |payment: usize, purpose: Option<Purpose>| {
        // For services an advance is an expense, and for the upkeep the program does not know of
        // a mistake.
        matches!(purpose, None | Some(Purpose::Goods | Purpose::Assets))
            && month.corrects(deal.steps[payment].at.moment.date)
    };
    let mut add = |payment: usize, amount: Amount, before: Amount| {
        let money = deal.money(payment, amount, before);
        let paid_on = deal.steps[payment].at.moment.date;
        found.former_advances.push((deal.key, money, paid_on));
    };
    for r in &deal.matching.returned {
        if booked(r.payment, r.purpose) {
            add(r.payment, r.amount, r.before);
        }
    }
    for o in &deal.matching.open {
        if booked(o.payment, o.purpose) {
            add(o.payment, o.amount, o.before);
        }
    }
}

/// The record that takes a payment for an asset out of the expenses of the year.
fn correction(key: DealKey, money: Money) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Goods,
        counterparty: Some(key.supplier),
        employee: None,
        tax: None,
        amount: money.vat - money.gross,
        gross: -money.gross,
        vat: -money.vat,
        asset: None,
    }
    .receipt()
}

impl Found {
    fn notices(&self, ctx: &ReadCtx<'_>, period: Period) -> Result<Vec<Notice>> {
        let month = period.label_ua();
        let of = |rows: &[(DealKey, Money, Date)]| -> Vec<(DealKey, Money)> {
            rows.iter().map(|(key, money, _)| (*key, *money)).collect()
        };
        let corrected = net(&of(&self.corrected));
        let former_advances = net(&of(&self.former_advances));
        let of_month: [(&SumNotice, &[(DealKey, Amount)]); 6] = [
            (&ADVANCES, &self.advances),
            (&MIXED, &self.mixed),
            (&SERVICES_FOR_ASSETS, &self.services_for_assets),
            (&CORRECTED, &corrected),
            (&FORMER_ADVANCES, &former_advances),
            (&AFTER_SINGLE, &self.after_single),
        ];
        let mut out = Vec::new();
        for (of, rows) in of_month {
            if !rows.is_empty() {
                let sums = named(ctx, rows)?;
                out.push(Notice::new(
                    of.notice,
                    format!("{month}: {} {sums} {}", of.before, of.after),
                ));
            }
        }
        let years: BTreeSet<i32> = self.past_years.iter().map(|(y, _, _)| *y).collect();
        for year in years {
            out.push(self.past_year(ctx, year)?);
        }
        Ok(out)
    }

    fn past_year(&self, ctx: &ReadCtx<'_>, year: i32) -> Result<Notice> {
        let of_year: Vec<(DealKey, Money)> = self
            .past_years
            .iter()
            .filter(|(y, _, _)| *y == year)
            .map(|(_, key, money)| (*key, *money))
            .collect();
        Ok(Notice::new(
            FopNotice::AssetPaymentPastYear,
            format!(
                "Витрати {year} року містять оплату основних засобів {}: програма їх не змінила",
                named(ctx, &net(&of_year))?
            ),
        ))
    }
}

/// A notice of the month about sums: the text before and after them.
struct SumNotice {
    notice: FopNotice,
    before: &'static str,
    after: &'static str,
}

const ADVANCES: SumNotice = SumNotice {
    notice: FopNotice::AdvanceNotExpense,
    before: "аванси постачальникам",
    after: "не включено до витрат: надходження ще немає",
};
const MIXED: SumNotice = SumNotice {
    notice: FopNotice::MixedDebtPayment,
    before: "оплата",
    after: "частково закрила борг і за основні засоби, і за товари чи послуги. Програма віднесла її до найдавнішого боргу, а з надходжень одного дня — спершу до основного засобу",
};
const SERVICES_FOR_ASSETS: SumNotice = SumNotice {
    notice: FopNotice::ServicesPaymentForAsset,
    before: "за оплатою з призначенням «Послуги, роботи, оренда»",
    after: "надійшов основний засіб. Оплата лишилася у витратах місяця, у якому її здійснено, а витратою вона не є (пп. 177.4.5 ПКУ)",
};
const CORRECTED: SumNotice = SumNotice {
    notice: FopNotice::AssetPaymentCorrected,
    before: "з витрат року вилучено оплату основних засобів",
    after: "— попередня версія програми включила її до витрат закритих місяців. Авансові платежі ПДФО й військового збору за минулі квартали цього року могли бути занижені",
};

const FORMER_ADVANCES: SumNotice = SumNotice {
    notice: FopNotice::GoodsPaymentCorrected,
    before: "з витрат року вилучено аванси постачальникам",
    after: "— попередня версія програми включила їх до витрат закритих місяців, а надходження за ними немає. Авансові платежі ПДФО й військового збору за минулі квартали цього року могли бути занижені",
};

const AFTER_SINGLE: SumNotice = SumNotice {
    notice: FopNotice::ServicesAfterSingleTax,
    before: "до витрат включено послуги",
    after: "отримані на загальній системі, а оплачені ще на єдиному податку. Податковий кодекс прямо не каже, чи є вони витратою",
};

/// The sums without VAT, as the expenses hold them.
fn net(rows: &[(DealKey, Money)]) -> Vec<(DealKey, Amount)> {
    rows.iter().map(|(k, m)| (*k, m.gross - m.vat)).collect()
}

/// «150 000,00 грн (ТОВ «А» — 100 000,00, ФОП Б — 50 000,00)»: the sum and its suppliers.
pub(super) fn named(ctx: &ReadCtx<'_>, rows: &[(DealKey, Amount)]) -> Result<String> {
    let mut by_supplier: Vec<(module_sdk_ledger::typed::Ref<Counterparty>, Amount)> = Vec::new();
    for (key, amount) in rows {
        match by_supplier.iter_mut().find(|(s, _)| *s == key.supplier) {
            Some((_, sum)) => *sum += *amount,
            None => by_supplier.push((key.supplier, *amount)),
        }
    }
    let total: Amount = by_supplier.iter().map(|(_, a)| *a).sum();
    let mut names = Vec::with_capacity(by_supplier.len());
    for (supplier, amount) in by_supplier {
        names.push(format!(
            "{} — {}",
            ctx.catalog_item_of(Counterparty::CODE, &supplier.id())?
                .name,
            format::amount(amount)
        ));
    }
    Ok(format!(
        "{} грн ({})",
        format::amount(total),
        names.join(", ")
    ))
}
