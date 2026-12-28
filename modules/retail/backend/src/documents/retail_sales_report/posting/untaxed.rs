//! The compensating liabilities of a store at sale prices (п. 198.5 «а», «б» ПКУ): goods bought
//! with VAT and sold at the rate «Звільнено» or «Не є об'єктом оподаткування», on their purchase
//! cost ([`UntaxedGoods`]). Of an own product, the base is the purchase cost of its materials.
//!
//! A store that keeps its goods by the sum does not know what it bought the goods sold for: the
//! report charges nothing and warns (`validate::untaxed_sales_warnings`).

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::ports::ProductMaterials;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::balance_kind::tax_invoice_scheme_kind;
use module_sdk_ledger::vat::conditional::{COMPENSATING_ITEM, ConditionalTarget, Use, event_of};
use module_sdk_ledger::vat::{VatRates, liability};

use super::Posting;
use crate::documents::retail_sales_report::lines::ZLine;
use crate::documents::retail_sales_report::untaxed_goods::{UntaxedCost, UntaxedGoods, UntaxedKey};

impl Posting<'_, '_> {
    /// The liabilities on the goods of the report sold without VAT: Dt 949 Ct 641 and the event of
    /// the consolidated tax invoice (type 09 or 08) on the day of the checks, or on that of the
    /// registration of the supplier's tax invoice. A return of goods sold on an earlier day takes
    /// nothing back.
    pub(super) fn untaxed_sales(&self, lines: &[ZLine], set: &mut MovementSet) -> Result<()> {
        if !self.store.item_accounting {
            return Ok(());
        }
        let contract = self.accounts.contract.map(Ref::new);
        let costs =
            UntaxedGoods::new(self.ctx, self.doc, self.store.warehouse, contract)?.costs(lines)?;

        for (key, cost) in costs {
            let Some(use_) = Use::of_supply_rate(Some(key.rate)) else {
                continue;
            };
            let own_product = lines
                .iter()
                .any(|line| line.item == Some(key.item) && line.own_product);
            for (day, bought) in &cost.charged {
                let base = if own_product {
                    self.materials_in(&key, &cost, *bought)?
                } else {
                    *bought
                };
                let rates = VatRates::on(self.ctx, *day)?;
                let Some(percent) = rates.percent(cost.vat_rate) else {
                    continue;
                };
                let vat = base.percent(percent, Rounding::Kopeck);
                if !vat.is_positive() {
                    continue;
                }
                let mut booked = MovementSet::new();
                booked.entry(self.compensating_entry(vat)?);
                booked.movement(event_of(
                    ConditionalTarget::Use(use_),
                    &rates,
                    cost.vat_rate,
                    base,
                    vat,
                    &self.doc.doc_type,
                ));
                set.extend(self.on_day(booked, *day));
            }
        }
        Ok(())
    }

    fn compensating_entry(&self, vat: Amount) -> Result<GlEntry> {
        let expense = self.other_expenses(COMPENSATING_ITEM)?;
        let kind = tax_invoice_scheme_kind(self.ctx)?;
        let entry = acc::entry(expense, acc::TAX_LIABILITIES.with((None, None, kind)), vat)
            .content(format!(
                "Податкові зобов'язання за п. 198.5 ПКУ: продаж без ПДВ товарів, придбаних з ПДВ, {}",
                self.title
            ));
        Ok(liability::direct(
            entry,
            liability::vat_tax_id(self.ctx)?.as_deref(),
        ))
    }

    /// The purchase cost of the materials in an own product sold, not above its cost (`cost`). A
    /// product without a planned cost has no known materials: its whole cost.
    fn materials_in(&self, key: &UntaxedKey, goods: &UntaxedCost, cost: Amount) -> Result<Amount> {
        let Some(port) = self.ctx.port::<dyn ProductMaterials>() else {
            return Ok(cost);
        };
        let materials =
            port.materials_cost(self.ctx, &self.doc.org, key.item, goods.qty, key.day)?;
        Ok(if materials.is_positive() {
            materials.min_of(cost)
        } else {
            cost
        })
    }
}
