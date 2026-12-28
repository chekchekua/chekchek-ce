//! The first events of VAT of «Неплатник» (п. 187.1 ПКУ): the shipment and the payment together, by
//! the day of the checks (the tax invoice of the daily totals of each day), the rate and, for a
//! return of goods sold earlier, the day of the sale that it adjusts.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates};

use super::Posting;
use crate::documents::retail_sales_report::lines::{LineKind, ZLine};
use crate::documents::retail_sales_report::{RETAIL_SALES_REPORT, adjustment_expired};

/// The sales of one day at one rate, less the returns of the same day.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct DaySales {
    day: Date,
    rate: VatRate,
}

/// The returns of one day of goods sold on `sold_on`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct EarlierReturns {
    day: Date,
    rate: VatRate,
    sold_on: Date,
}

/// The sum of a supply with VAT and the VAT in it.
#[derive(Clone, Copy, Default)]
struct Taxed {
    gross: Amount,
    vat: Amount,
}

/// What the lines of a report supplied and took back.
#[derive(Default)]
struct Supplies {
    sales: BTreeMap<DaySales, Taxed>,
    earlier_returns: BTreeMap<EarlierReturns, Taxed>,
}

/// One event of VAT.
struct Event {
    code: &'static str,
    sign: i8,
    rate: VatRate,
    taxed: Taxed,
    /// The day of the checks, on which the event is booked.
    day: Date,
    /// The day of the sale, whose tax invoice the event belongs to.
    sold_on: Date,
}

impl Posting<'_, '_> {
    /// The events of the sales of every day and rate, then those of the earlier returns.
    pub(super) fn vat_events(&self, lines: &[ZLine], set: &mut MovementSet) -> Result<()> {
        let supplies = self.supplies(lines)?;
        let rates = VatRates::on(self.ctx, self.doc.date)?;

        for (DaySales { day, rate }, Taxed { gross, vat }) in supplies.sales {
            if gross.is_zero() && vat.is_zero() {
                continue;
            }
            let sign = if gross.is_negative() { -1 } else { 1 };
            for (code, vat) in [("SHIPMENT", vat.abs()), ("PAYMENT", Amount::ZERO)] {
                let event = Event {
                    code,
                    sign,
                    rate,
                    taxed: Taxed {
                        gross: gross.abs(),
                        vat,
                    },
                    day,
                    sold_on: day,
                };
                set.movement(self.vat_event(event, &rates));
            }
        }
        for (EarlierReturns { day, rate, sold_on }, Taxed { gross, vat }) in
            supplies.earlier_returns
        {
            for (code, sign, vat) in [("RETURN", 1, vat), ("PAYMENT", -1, Amount::ZERO)] {
                let event = Event {
                    code,
                    sign,
                    rate,
                    taxed: Taxed { gross, vat },
                    day,
                    sold_on,
                };
                set.movement(self.vat_event(event, &rates));
            }
        }
        Ok(())
    }

    fn supplies(&self, lines: &[ZLine]) -> Result<Supplies> {
        let mut supplies = Supplies::default();
        for line in lines {
            // The supply without the retail excise (п. 188.1 ПКУ).
            let (day, rate, gross) = (line.day, line.rate, line.taxable().amount());
            match line.kind {
                LineKind::Sale => {
                    let sales = supplies.sales.entry(DaySales { day, rate }).or_default();
                    sales.gross += gross;
                    sales.vat += line.vat;
                }
                LineKind::SameDayReturn => {
                    let sales = supplies.sales.entry(DaySales { day, rate }).or_default();
                    sales.gross -= gross;
                    sales.vat -= line.vat;
                }
                LineKind::EarlierReturn => {
                    // saturate: a return without the sale date is valued as of its own day
                    let sold_on = line.sale_date.unwrap_or(day);
                    // No adjustment past the term of п. 192.1 абз. 2 ПКУ.
                    if adjustment_expired(self.ctx, sold_on, self.doc.date)? {
                        continue;
                    }
                    let returns = supplies
                        .earlier_returns
                        .entry(EarlierReturns { day, rate, sold_on })
                        .or_default();
                    returns.gross += gross;
                    returns.vat += line.vat;
                }
            }
        }
        Ok(supplies)
    }

    fn vat_event(&self, event: Event, rates: &VatRates) -> RegMovement {
        // Read by the daily tax invoices of the VAT module.
        let attrs = VatEventAttrs {
            vat_rate: Some(event.rate),
            doc_type: Some(RETAIL_SALES_REPORT.to_string()),
            store: Some(self.store.id.id()),
            sale_date: Some(event.sold_on),
            ..VatEventAttrs::default()
        };
        let mut movement = VatEvent::out(event.code)
            .sign(event.sign)
            .party(self.accounts.nonpayer, self.accounts.contract)
            .amounts(event.taxed.gross, event.taxed.vat)
            .rate(rates, event.rate.code())
            .attrs(attrs)
            .movement();
        movement.moment = self.moment_of(event.day);
        movement
    }
}
