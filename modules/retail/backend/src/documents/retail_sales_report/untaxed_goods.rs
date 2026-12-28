//! The purchase cost of the goods that a store at sale prices sold without VAT (п. 198.5 «а», «б»
//! ПКУ): what the Z-report charges the compensating liabilities on.
//!
//! **Base.** «Виходячи з вартості їх придбання» (п. 189.1 ПКУ). The average markup percentage
//! (П(С)БО 9 п. 22) values the disposal; it is not a purchase cost, and the markup of the other
//! goods of the store would change it.
//!
//! **Goods.** Only those «придбані (виготовлені) з податком на додану вартість». A store at sale
//! prices keeps no batches, so its goods are the parts of its own stock ([`StoreParts`]): every sale
//! takes its proportion, and an untaxed one takes the goods bought for an untaxed use first. The
//! parts are those of the store that sold the goods, not of the organization (a provisional
//! decision).
//!
//! **Day.** The day of the checks (абз. 9 п. 198.5). For goods whose supplier's tax invoice is not
//! registered by that month, the option `vat.compensatingLiabilityTiming` decides, as for the goods
//! of a warehouse: the day of the registration (`CREDIT_RIGHT`) or that of the checks (`USE_DATE`).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{Contract, Item, Warehouse};
use module_sdk_ledger::ports::{CompensatingTiming, PurchaseCredit, PurchaseTaxInvoices};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::vat_parts::{Pool, Taken};
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::compensated::UntaxedSupply;

use super::lines::ZLine;
use crate::documents::store_parts::{Shift, StoreParts, is_untaxed};

/// The goods of one untaxed sale: the item and the rate of the checks of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct UntaxedKey {
    pub day: Date,
    pub item: Ref<Item>,
    pub rate: VatRate,
}

/// What an untaxed sale of an [`UntaxedKey`] is charged on.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct UntaxedCost {
    /// The rate of the liabilities: that of the card of the goods.
    pub vat_rate: VatRate,
    /// The purchase cost of the goods bought with VAT, by the day their liabilities are charged.
    pub charged: BTreeMap<Date, Amount>,
    /// The quantity of these goods.
    pub qty: Qty,
    /// Some of the goods wait for the tax invoice of the supplier (`CREDIT_RIGHT`).
    pub waits: bool,
    /// Some of the goods are charged on the day of the sale though their tax invoice is not
    /// registered in its period (`USE_DATE`): ДПС charges them in the period of the registration.
    pub before_credit: bool,
    /// The purchase cost of some of the goods is not known (sold before their receipt is entered).
    pub unknown: bool,
}

impl UntaxedCost {
    fn at(vat_rate: VatRate) -> UntaxedCost {
        UntaxedCost {
            vat_rate,
            charged: BTreeMap::new(),
            qty: Qty::ZERO,
            waits: false,
            before_credit: false,
            unknown: false,
        }
    }

    fn charge(&mut self, day: Date, qty: Qty, cost: Amount) {
        *self.charged.entry(day).or_default() += cost;
        self.qty += qty;
    }
}

/// The purchase cost of the goods sold without VAT by one Z-report ([`UntaxedGoods::costs`]).
pub(super) struct UntaxedGoods<'a> {
    ctx: &'a dyn PostingReads,
    store: Ref<Warehouse>,
    supply: UntaxedSupply,
    /// The contract of the sales, whose benefit may be excluded from п. 198.5 ПКУ.
    contract: Option<Ref<Contract>>,
    timing: CompensatingTiming,
    goods: StoreParts<'a>,
}

impl<'a> UntaxedGoods<'a> {
    pub(super) fn new(
        ctx: &'a dyn PostingReads,
        doc: &'a Document,
        store: Ref<Warehouse>,
        contract: Option<Ref<Contract>>,
    ) -> Result<UntaxedGoods<'a>> {
        let timing = match ctx.port::<dyn PurchaseTaxInvoices>() {
            Some(port) => port.compensating_timing(ctx, &doc.org, doc.date)?,
            None => CompensatingTiming::UseDate,
        };
        Ok(UntaxedGoods {
            ctx,
            store,
            supply: UntaxedSupply::new(ctx)?,
            contract,
            timing,
            goods: StoreParts::new(ctx, doc),
        })
    }

    /// The purchase cost of the goods of `lines` sold without VAT. A line without an item names no
    /// goods and is not here. The history of an item is read only when its sale charges the
    /// liabilities: most goods sold without VAT are exempt on their card.
    pub(super) fn costs(&mut self, lines: &[ZLine]) -> Result<BTreeMap<UntaxedKey, UntaxedCost>> {
        let mut charged: BTreeMap<Ref<Item>, BTreeMap<UntaxedKey, VatRate>> = BTreeMap::new();
        for line in lines.iter().filter(|line| is_untaxed(line)) {
            let Some(item) = line.item else {
                continue;
            };
            let (day, rate) = (line.day, line.rate);
            let key = UntaxedKey { day, item, rate };
            if let Some(vat_rate) = self.charged_rate(&key)? {
                charged.entry(item).or_default().insert(key, vat_rate);
            }
        }

        let mut out = BTreeMap::new();
        for (item, rates) in charged {
            for (key, taken) in self.sold_untaxed(item, lines)? {
                if let Some(vat_rate) = rates.get(&key) {
                    out.insert(key, self.cost_of(*vat_rate, key.day, &taken)?);
                }
            }
        }
        Ok(out)
    }

    /// The rate at which an untaxed sale charges the liabilities: that of the card. `None` when it
    /// charges none: a card without VAT, or a benefit excluded from п. 198.5 ПКУ.
    pub(super) fn charged_rate(&self, key: &UntaxedKey) -> Result<Option<VatRate>> {
        let (goods, rate) = (key.item, Some(key.rate));
        let mark = self
            .supply
            .mark(self.ctx, key.day, rate, self.contract, goods, goods)?;
        Ok(mark.map(|mark| mark.rate()).filter(|rate| rate.is_taxed()))
    }

    /// Replays the movements of `item` in the stores and the report itself; returns what its
    /// untaxed sales took.
    fn sold_untaxed(
        &mut self,
        item: Ref<Item>,
        lines: &[ZLine],
    ) -> Result<BTreeMap<UntaxedKey, Taken>> {
        let days = lines
            .iter()
            .filter(|line| line.item == Some(item))
            .map(|line| line.day)
            .collect();
        let store = self.store;
        let mut out = BTreeMap::new();
        self.goods.replay(item, &days, &mut |day, shelves| {
            let shift = Shift::of(lines, item, day);
            let taken = shelves.entry(store).or_default().sell_shift(&shift);
            for (rate, taken) in taken {
                out.insert(UntaxedKey { day, item, rate }, taken);
            }
        })?;
        Ok(out)
    }

    /// What of the goods `taken` on `day` charges the liabilities, and when.
    fn cost_of(&self, vat_rate: VatRate, day: Date, taken: &Taken) -> Result<UntaxedCost> {
        let mut out = UntaxedCost::at(vat_rate);
        out.unknown = taken.short.is_positive();
        for goods in &taken.pools {
            match goods.pool {
                // Nothing to compensate, or compensated at the purchase (абз. 8 п. 198.5 ПКУ).
                Pool::NoVat | Pool::Untaxed => {}
                Pool::Credited => out.charge(day, goods.qty, goods.cost),
                Pool::Mixed(_, taxable_share) => {
                    let left = goods.cost.exact() * Exact::new(taxable_share.fraction());
                    out.charge(day, goods.qty, left.round(Rounding::Kopeck));
                }
                Pool::Pending(purchase) => {
                    let credit_day = self.credit_day(purchase, day)?;
                    match (self.timing, credit_day) {
                        (CompensatingTiming::UseDate, _) => {
                            out.before_credit |= credit_day != Some(day);
                            out.charge(day, goods.qty, goods.cost);
                        }
                        (CompensatingTiming::CreditRight, Some(on)) => {
                            out.charge(on, goods.qty, goods.cost)
                        }
                        (CompensatingTiming::CreditRight, None) => out.waits = true,
                    }
                }
            }
        }
        Ok(out)
    }

    /// The day on which the goods of `purchase` sold without VAT on `day` have the right to the tax
    /// credit; `None` while there is no tax invoice of the supplier.
    fn credit_day(&self, purchase: Id, day: Date) -> Result<Option<Date>> {
        let Some(port) = self.ctx.port::<dyn PurchaseTaxInvoices>() else {
            return Ok(Some(day));
        };
        Ok(match port.purchase_credit(self.ctx, &purchase)? {
            PurchaseCredit::Registered { registered }
                if Period::of(registered) > Period::of(day) =>
            {
                Some(registered)
            }
            PurchaseCredit::Registered { .. } => Some(day),
            PurchaseCredit::None => None,
            // The pool of such a purchase is not `Pending`.
            PurchaseCredit::Compensated | PurchaseCredit::Mixed { .. } => Some(day),
        })
    }
}
