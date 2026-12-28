//! The money of a Z-report by the days of its checks: the rounding of the cash over the checks,
//! the cash handed to the store's cash desk and the card money in transit, each with its nature.
//!
//! The cash from checks is sales money. It is in the ПРРО (308); the shift hands it to the desk with
//! the cash book, or the desk issues what the refunds lacked ([`Handover`]). The register `cash`
//! keeps the desk with its ПРРО together, so the handover moves nothing in it. Card sales wait on 333 and are not a `cash` movement, yet
//! the fiscal check is the source of the income on its date (ЗІР 107.01.03 № 44181: the whole sale,
//! including the acquirer's commission). The Z-report names no buyer, so there is no counterparty
//! (the first subconto of the revenue is the item). The other form of payment is the payment form
//! set on the store's card: it is not recorded separately here.

use std::collections::BTreeMap;

use module_sdk_ledger::cash::{CashMove, HolderKind, MoneyNature};
use module_sdk_ledger::kernel::{Currency, Rounding, Valued};
use module_sdk_ledger::prelude::*;

use super::Posting;
use super::accounts::entry;
use crate::documents::retail_sales_report::cash_order::Handover;
use crate::documents::retail_sales_report::lines::{LineKind, Payments, ZLine, day_payments};
use crate::documents::retail_sales_report::meta::Pay;

/// The sales less the returns of one day of checks.
#[derive(Clone, Copy, Default)]
struct DayTurnover {
    gross: Amount,
    vat: Amount,
}

/// The money of one day of checks: the sales less the returns, by the forms of payment.
struct DayMoney {
    cash: Amount,
    card: Amount,
    other: Amount,
    turnover: DayTurnover,
}

impl Posting<'_, '_> {
    /// The entries of the rounding and the movements of the money of every day.
    pub(super) fn money(&self, lines: &[ZLine], set: &mut MovementSet) -> Result<()> {
        let turnovers = turnover_by_day(lines);
        for (day, payments) in day_payments(self.doc)? {
            let mut booked = MovementSet::new();
            self.rounded_up(&payments, &mut booked)?;
            self.handover(&payments, &mut booked)?;

            let money = DayMoney {
                cash: payments.net_cash(),
                card: payments.sales_card - payments.returns_card,
                other: payments.sales_other - payments.returns_other,
                // saturate: a day of payments without lines has no VAT
                turnover: turnovers.get(&day).copied().unwrap_or_default(),
            };
            self.day_money(&money, &mut booked)?;
            set.extend(self.on_day(booked, day));
        }
        Ok(())
    }

    /// The cash rounded up in the checks: received over the revenue is other operating income, paid
    /// out over the returns is other operating expenses.
    fn rounded_up(&self, payments: &Payments, set: &mut MovementSet) -> Result<()> {
        let title = &self.title;
        let (received, paid_out) = payments.rounded_up();
        if !received.is_zero() {
            set.entry(
                entry(self.money_side(Pay::Cash)?, self.rounding_gain()?, received)
                    .content(format!("Заокруглення готівки в чеках, {title}")),
            );
        }
        if !paid_out.is_zero() {
            set.entry(
                entry(self.rounding_loss()?, self.money_side(Pay::Cash)?, paid_out)
                    .content(format!("Заокруглення готівки в чеках повернення, {title}")),
            );
        }
        Ok(())
    }

    /// The cash that passed between the ПРРО and the cash desk.
    fn handover(&self, payments: &Payments, set: &mut MovementSet) -> Result<()> {
        let (Some(handover), Some(desk)) = (Handover::of(payments), self.desk_side()?) else {
            return Ok(());
        };
        let (prro, title) = (self.money_side(Pay::Cash)?, &self.title);
        set.entry(match handover {
            Handover::HandedIn(amount) => {
                entry(desk, prro, amount).content(format!("Готівку здано в касу, {title}"))
            }
            Handover::Issued(amount) => entry(prro, desk, amount)
                .content(format!("Готівку видано з каси на повернення, {title}")),
        });
        Ok(())
    }

    /// The cash of the cash desk and the card money in transit of one day.
    fn day_money(&self, money: &DayMoney, set: &mut MovementSet) -> Result<()> {
        if !money.cash.is_zero() {
            let movements = CashMove::of(
                HolderKind::Cash,
                Some(self.accounts.desk.into()),
                Currency::UAH,
                MoneyNature::Sale.facts().vat(money.vat_in(money.cash)),
            )
            .sign(sign_of(money.cash))
            .valued(Valued::in_uah(money.cash.abs()))?
            .movements();
            set.regs.extend(movements);
        }
        if !money.card.is_zero() {
            set.movement(
                MoneyNature::CardSale
                    .facts()
                    .vat(money.vat_in(money.card))
                    .in_transit(sign_of(money.card), money.card.abs()),
            );
        }
        Ok(())
    }
}

impl DayMoney {
    /// The VAT contained in `part` of the money of the day: the VAT of the day's lines, shared out
    /// among the forms of payment.
    fn vat_in(&self, part: Amount) -> Amount {
        // The VAT of the lines is that of the payments (a check without lines has none).
        if self.turnover.gross.is_zero() {
            return Amount::ZERO;
        }
        (self.turnover.vat.exact() * part.exact())
            .checked_div((self.cash + self.card + self.other).exact())
            // saturate: when the returns of a day equal its sales, no money is left to hold VAT
            .map_or(Amount::ZERO, |vat| vat.round(Rounding::Kopeck))
            .abs()
    }
}

/// What the lines of every day of checks sold, less what they returned.
fn turnover_by_day(lines: &[ZLine]) -> BTreeMap<Date, DayTurnover> {
    let mut days: BTreeMap<Date, DayTurnover> = BTreeMap::new();
    for line in lines {
        let day = days.entry(line.day).or_default();
        let gross = line.amount.amount();
        match line.kind {
            LineKind::Sale => {
                day.gross += gross;
                day.vat += line.vat;
            }
            LineKind::SameDayReturn | LineKind::EarlierReturn => {
                day.gross -= gross;
                day.vat -= line.vat;
            }
        }
    }
    days
}

/// The sign of a movement of money: a day that returned more than it sold is an expense.
fn sign_of(amount: Amount) -> i8 {
    if amount.is_negative() { -1 } else { 1 }
}
