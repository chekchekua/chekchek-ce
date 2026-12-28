//! The money of returned goods: the deals of the returned supply on which it is owed
//! ([`ReturnedMoney`]) and the events that credit it to other supplies ([`credited_payments`]).

use kernel::{Amount, CurAmount, Id};

use super::{DealKey, Part, SettlementKey, amount_of, deal_of_event, dim_of, id_of, set_dim};
use crate::PostingReads;
use crate::accounting::registers::vat_events::{VatEventKind, VatEventRecord};
use crate::accounting::vat;
use crate::accounting::vat::cover;
use crate::accounting::vat::liability;
use crate::error::Result;
use crate::platform::document::Document;
use crate::platform::ledger::attrs;
use crate::registers::{RegMovement, ResValue};

/// Where the money of returned goods goes above the debt that the return settles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ReturnedMoney {
    /// The deal to which the return credits it ([`super::credited_to`]).
    pub(super) credit: Option<DealKey>,
    /// The goods returned (with VAT) by the deal their supply was recorded on.
    supply: Vec<(Option<Id>, Amount)>,
}

impl ReturnedMoney {
    /// Reads the deals of the returned supply from the returns of `deal` among the movements of the
    /// document `regs`, already split by the first event. A document without a first event names
    /// none, and its money stays with its own deal.
    pub(super) fn of(
        regs: &[RegMovement],
        deal: SettlementKey,
        credit: Option<DealKey>,
    ) -> Result<ReturnedMoney> {
        let e = VatEventRecord::F;
        let mut supply: Vec<(Option<Id>, Amount)> = Vec::new();
        for m in regs {
            let returned = dim_of(m, e.event.name()).and_then(VatEventKind::parse)
                == Some(VatEventKind::Return);
            if !returned || deal_of_event(m)? != Some(deal) {
                continue;
            }
            let gross = amount_of(m, e.amount_with_vat.name()).abs();
            let invoice = id_of(m, e.invoice.name())?;
            match supply.iter_mut().find(|(k, _)| *k == invoice) {
                Some((_, sum)) => *sum += gross,
                None => supply.push((invoice, gross)),
            }
        }
        Ok(ReturnedMoney { credit, supply })
    }

    /// Whether some of the returned supply was recorded on an invoice.
    pub(super) fn is_by_invoice(&self) -> bool {
        self.supply.iter().any(|(k, _)| k.is_some())
    }

    /// Splits `rest`, what the return of `whole` leaves above the debts it settles, by the deals of
    /// the returned supply. What they do not take stays on `own`; credited money goes there whole.
    pub(super) fn on_supply(
        &self,
        own: Option<Id>,
        whole: CurAmount,
        mut rest: Part,
    ) -> Result<Vec<(Option<Id>, Part)>> {
        let mut out = Vec::new();
        if self.credit.is_none() {
            let returned: Amount = self.supply.iter().map(|(_, gross)| *gross).sum();
            for (key, gross) in self.supply.iter().filter(|(k, _)| *k != own) {
                let left = rest.cur.amount();
                let part =
                    liability::share(whole.amount().abs(), *gross, returned).min_of(left.abs());
                if part.is_zero() {
                    continue;
                }
                let signed = if left.is_negative() { -part } else { part };
                let part = rest.share(CurAmount::new(signed, rest.cur.currency()));
                rest = Part {
                    uah: rest.uah - part.uah,
                    cur: rest.cur.checked_sub(part.cur)?,
                    vat: rest.vat - part.vat,
                };
                out.push((*key, part));
            }
        }
        if !rest.is_zero() {
            out.push((own, rest));
        }
        Ok(out)
    }
}

/// The events of the money of the returned goods that the return `m` moves to other deals: it leaves
/// the deals of `freed` as a refund and comes to those of `paid` as a payment, on the date and at
/// the rate of the return. Both are marked [`cover::CREDIT_AS_ADVANCE`], so that the readers of the
/// first event tell them from money on an account.
pub(super) fn credited_payments(
    reads: &dyn PostingReads,
    doc: &Document,
    m: &RegMovement,
    freed: &[(Option<Id>, Amount)],
    paid: &[(Option<Id>, Amount)],
) -> Result<Vec<RegMovement>> {
    let e = VatEventRecord::F;
    let (gross, vat) = (
        amount_of(m, e.amount_with_vat.name()).abs(),
        amount_of(m, e.vat_amount.name()).abs(),
    );
    let rate = attrs::register_attrs::<vat::attrs::VatEventAttrs>(m.attrs.as_ref())?.vat_rate;
    let rates = vat::VatRates::on(reads, doc.date)?;
    let vat_of = |part: Amount| -> Result<Amount> {
        match rate {
            _ if part == gross => Ok(vat),
            Some(rate) => vat::advance_lots::vat_in_gross(&rates, part, rate),
            None => Ok(liability::share(vat, part, gross)),
        }
    };
    let out = freed.iter().map(|(k, a)| (-1, *k, a.abs()));
    let back = paid.iter().map(|(k, a)| (1, *k, a.abs()));
    out.chain(back)
        .map(|(sign, invoice, part)| {
            let mut event = m.clone();
            event.sign = sign;
            for (name, v) in &mut event.dims {
                if name == e.event.name() {
                    *v = VatEventKind::Payment.code().to_string();
                }
            }
            let vat = vat_of(part)?;
            for (name, v) in &mut event.values {
                if name == e.amount_with_vat.name() {
                    *v = ResValue::Amount(part);
                } else if name == e.vat_amount.name() {
                    *v = ResValue::Amount(vat);
                }
            }
            set_dim(&mut event, invoice);
            Ok(event)
        })
        .collect()
}

/// Takes the mark [`cover::CREDIT_AS_ADVANCE`] off a return whose money its own events credit
/// ([`credited_payments`]).
pub(super) fn unmark_credit(m: &mut RegMovement) {
    if let Some(serde_json::Value::Object(map)) = &mut m.attrs {
        map.remove(cover::CREDIT_AS_ADVANCE);
    }
}

#[cfg(test)]
mod tests {
    use super::super::KeyedBalances;
    use super::*;
    use kernel::Currency;

    fn part(v: &str, vat: &str) -> Part {
        let uah: Amount = v.parse().unwrap();
        Part {
            uah,
            cur: CurAmount::uah(uah),
            vat: vat.parse().unwrap(),
        }
    }

    /// Paid 5 000,00 without an invoice, shipped 6 000,00 by invoice X (1 000,00 of it unpaid),
    /// returned 2 400,00: the return settles the debt of X, and the money is owed where it was paid.
    #[test]
    fn the_money_above_the_debt_is_owed_on_the_deal_of_its_payment() {
        let x = Id::new();
        let mut balances = KeyedBalances {
            currency: Currency::UAH,
            keys: vec![(Some(x), part("1000", "166.67"))],
        };
        let money = ReturnedMoney {
            credit: None,
            supply: vec![
                (Some(x), "1000".parse().unwrap()),
                (None, "1400".parse().unwrap()),
            ],
        };
        assert_eq!(
            balances
                .allocate_returned(DealKey::Invoice(x), &money, part("-2400", "-400"))
                .unwrap(),
            vec![
                (Some(x), part("-1000", "-166.67")),
                (None, part("-1400", "-233.33"))
            ]
        );
    }
}
