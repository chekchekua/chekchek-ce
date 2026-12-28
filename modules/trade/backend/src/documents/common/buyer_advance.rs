//! The VAT of the buyer's advance that a supply closes: a sale (`trade.sales_invoice`) and an
//! increase of the price of goods or services already supplied (`trade.sales_adjustment`) follow
//! one rule. The liability on the advance arose on the date of the payment (п. 187.1 «а» ПКУ), so
//! the supply that takes the advance closes its VAT on 643 (Дт 70х Кт 643, Інструкція № 291,
//! субрахунок 643) and books on 641 only the VAT of the rest. An increase that booked the whole VAT
//! on 641 would charge the VAT of a payment received before it twice. An increase leaves the VAT of
//! the money received before its day on 643 until the buyer registers the decreasing adjustment of
//! the tax invoice on that money.

use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kernel::{CurAmount, MomentBound, Valued};
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::settlements::DealKey;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::vat::advance_lots::IncreaseParts;
use module_sdk_ledger::vat::{Kind643, VatRates, advance_lots, balance_kind};
use module_sdk_ledger::vat::{
    liability,
    liability::{AdvanceVat, AdvanceVatBalance},
};

use super::{Deal, DocumentValuation, Line, Side, advance_offset_in};

/// What a supply closes on 643 «ПДВ авансу» ([`close_buyer_advance`]).
pub(crate) struct BuyerAdvance {
    /// The VAT of every line of the supply closed on 643 ([`Self::covered_at`]); the rest of the
    /// line's VAT is the liability of the supply (641).
    covered: Vec<Amount>,
    /// The analytics of 643 for the advance of the contract.
    pub subs: [String; 3],
}

impl BuyerAdvance {
    /// The VAT of line `n` of the supply (in the order the lines were given in) closed on 643.
    pub fn covered_at(&self, n: usize) -> Result<Amount> {
        self.covered.get(n).copied().ok_or_else(|| {
            Error::internal(format!(
                "the advance covers {} lines of the supply, line {n} is asked for",
                self.covered.len()
            ))
        })
    }
}

/// A supply as [`close_buyer_advance`] takes it.
pub(crate) struct TaxedSupply<'a> {
    pub rates: &'a VatRates,
    pub valuation: &'a DocumentValuation,
    /// `(rate code, amount with VAT in hryvnias, VAT)` of every line.
    pub lines: &'a [(&'a str, Amount, Amount)],
    /// Whether the seller is a VAT payer on the date.
    pub payer: bool,
    /// The supply whose price it increases. The money received after that supply and before the day
    /// of the increase closes nothing on 643: its VAT waits there for the decreasing adjustment
    /// ([`advance_lots::PRICE_INCREASE_TWO_ADJUSTMENTS`]).
    pub increases: Option<Id>,
}

/// The VAT of the buyer's advance closed by the supply `doc`. Adds to `set` the entries that go with it: the VAT of
/// an advance at another rate moved to «Зменшення, що чекає реєстрації РК», and the kopecks of
/// rounding. The entries of the lines themselves are the caller's
/// (`module_sdk_ledger::vat::liability::supply` with [`BuyerAdvance::covered_at`]).
pub(crate) fn close_buyer_advance(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: &Deal,
    of: &TaxedSupply<'_>,
    set: &mut MovementSet,
) -> Result<BuyerAdvance> {
    let (vat_rates, v, lines) = (of.rates, of.valuation, of.lines);
    // The part closed on 643 is «ПДВ авансу».
    let subs = subs_643(ctx, deal, Kind643::Advance)?;

    // The sale closes on 643 the whole VAT of the advance if it takes the whole advance, otherwise
    // its share. The kopecks from rounding the tax invoices of the advances and of the rest go to
    // other expenses / income. A supply offset against an advance follows one rule: the covered VAT
    // of the advance, and the rest at the hryvnias of the valuation `v`. (a provisional decision)
    let taken = AdvanceTaken::of(ctx, doc, deal, of)?;
    let rate_change = advance_lots::rate_change_vat(vat_rates, &taken.parts.offset)?;
    let closing = AdvanceVat::close_from(
        &taken.closable,
        vat_rates,
        lines,
        v,
        CurAmount::new(taken.offset, v.total.currency()),
        rate_change,
    )?;

    if of.payer {
        if let Some(e) = pending_adjustment(ctx, doc, deal, closing.rate_change)? {
            set.entry(e);
        }
        if let Some(e) = pending_surcharge(ctx, doc, deal, taken.parts.before_vat())? {
            set.entry(e);
        }
        for e in rounding_entries(ctx, doc, &closing, &subs)? {
            set.entry(e);
        }
    }

    Ok(BuyerAdvance {
        covered: closing.covered,
        subs,
    })
}

/// What a supply takes of the buyer's advance.
struct AdvanceTaken {
    parts: IncreaseParts,
    /// The part of the advance the supply closes on 643, in the currency of the contract.
    offset: Amount,
    /// The balance of the advance [`Self::offset`] is taken from.
    closable: AdvanceVatBalance,
}

impl AdvanceTaken {
    /// Money paid for returned goods and not credited as an advance is the seller's debt, which the
    /// settlements show as an advance (681) without a liability on 643. A shipment settled with it
    /// is the first event of its whole amount (п. 187.1 «б», 192.1 ПКУ); only an advance that was a
    /// first event closes VAT on 643 (`module_sdk_ledger::vat::cover`). The offset through 681 is
    /// limited by the balance of 681, while the VAT of the advance follows the money received (the
    /// register): an overpayment on the credit of 361 that bore VAT is closed on 643 as well.
    fn of(
        ctx: &dyn PostingReads,
        doc: &Document,
        deal: &Deal,
        of: &TaxedSupply<'_>,
    ) -> Result<Self> {
        let v = of.valuation;
        let supply = SupplyOnAdvance::of(
            ctx,
            doc,
            Ref::new(deal.counterparty),
            Ref::new(deal.contract),
            v.total,
        )?;
        let (first_event, balance) = supply.first_event_cover(ctx)?;
        if !first_event.is_positive() {
            return Ok(AdvanceTaken {
                parts: IncreaseParts::default(),
                offset: first_event,
                closable: balance,
            });
        }

        // A contract in a foreign currency (п. 187.1, 188.1 ПКУ; П(С)БО 21 п. 6): the lots of the
        // advance are in the hryvnias of its payments (`vat_events`), so the covered part is taken
        // in the hryvnias of the advance the sale offsets, not in the currency.
        let covered = if supply.foreign() {
            covered_in_uah(v.offset, first_event)
        } else {
            first_event
        };
        let parts = supply.advance_parts(ctx, of, covered)?;
        let before = parts.before_gross();
        Ok(AdvanceTaken {
            offset: first_event - liability::share(first_event, before, covered),
            closable: balance.without(parts.before_vat(), before),
            parts,
        })
    }
}

/// The VAT of the money received before the day of the increase `doc` of the price: its liabilities
/// fall only when the buyer registers the decreasing adjustment.
pub(crate) fn surcharge_vat(
    ctx: &dyn PostingReads,
    doc: &Document,
    deal: &Deal,
    of: &TaxedSupply<'_>,
) -> Result<Amount> {
    Ok(AdvanceTaken::of(ctx, doc, deal, of)?.parts.before_vat())
}

/// The analytics of 643 for the balance `kind` of the contract of `deal`.
pub(crate) fn subs_643(ctx: &PostingCtx<'_>, deal: &Deal, kind: Kind643) -> Result<[String; 3]> {
    Ok(balance_kind::subs(
        deal.counterparty,
        deal.contract,
        &balance_kind::kind_id(ctx, kind)?,
    ))
}

/// The entry that moves the VAT of an advance at another rate than that of the goods shipped
/// (`rate_change`) to «Зменшення, що чекає реєстрації РК».
fn pending_adjustment(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: &Deal,
    rate_change: Amount,
) -> Result<Option<GlEntry>> {
    balance_kind::transition(
        ctx,
        deal.parties().map(|id| Some(id.to_string())),
        Kind643::Advance,
        Kind643::PendingAdjustment,
        rate_change,
        format!(
            "ПДВ авансу за іншою ставкою, ніж відвантажений товар, — до реєстрації розрахунку коригування з кодом 104, {}",
            doc.number
        ),
    )
}

/// The entry that moves the VAT `vat` of the money received before an increase of the price to
/// «Зменшення, що чекає реєстрації РК»: the liabilities fall when the buyer registers the
/// decreasing adjustment of the tax invoice on that money (пп. 192.1.1 ПКУ).
fn pending_surcharge(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: &Deal,
    vat: Amount,
) -> Result<Option<GlEntry>> {
    balance_kind::transition(
        ctx,
        deal.parties().map(|id| Some(id.to_string())),
        Kind643::Advance,
        Kind643::PendingAdjustment,
        vat,
        format!(
            "ПДВ доплати, зарахованої у збільшення ціни, — до реєстрації покупцем розрахунку коригування на зменшення, {}",
            doc.number
        ),
    )
}

/// The entries of the kopecks that rounding leaves between the tax invoices of the advances and of
/// the rest of the shipment and the VAT of the shipment.
fn rounding_entries(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    closing: &AdvanceVat,
    subs: &[String; 3],
) -> Result<Vec<GlEntry>> {
    if closing.excess.is_zero() && closing.rounding.is_zero() {
        return Ok(Vec::new());
    }

    let other_expense =
        ctx.require_catalog_by_code(ExpenseItem::CODE, ExpenseItem::OTHER.code())?;
    let other_income = ctx.require_catalog_by_code(IncomeItem::CODE, IncomeItem::OTHER.code())?;
    let tax = liability::vat_tax_id(ctx)?;

    Ok(closing.kopeck_entries(
        subs,
        tax.as_deref(),
        &other_expense.id.to_string(),
        &other_income.id.to_string(),
        &format!(
            "Різниця округлення ПДВ авансів і ПН на решту відвантаження, {}",
            doc.number
        ),
    ))
}

/// The hryvnias of the part `covered` (in the contract currency) of the advance `offset` that a
/// sale under a foreign-currency contract offsets: the advance's hryvnias at its rate (П(С)БО 21
/// п. 6: an advance is a non-monetary item), or their share if the first event covers less than the
/// offset.
fn covered_in_uah(offset: Valued, covered: Amount) -> Amount {
    let cur = offset.cur().amount();
    if covered >= cur {
        offset.uah()
    } else {
        liability::share(offset.uah(), covered, cur)
    }
}

/// A supply to a buyer, by the deal whose advance it takes.
pub(crate) struct SupplyOnAdvance<'a> {
    doc: &'a Document,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    /// The deal of the contract that the supply settles. A sale on the basis of an invoice for
    /// payment takes the invoice's advance.
    invoice: DealKey,
    /// The total of the supply in the currency of its contract.
    total: CurAmount,
}

impl<'a> SupplyOnAdvance<'a> {
    pub fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &'a Document,
        counterparty: Ref<Counterparty>,
        contract: Ref<Contract>,
        total: CurAmount,
    ) -> Result<Self> {
        Ok(SupplyOnAdvance {
            doc,
            counterparty,
            contract,
            invoice: module_sdk_ledger::settlements::invoice_key(ctx, doc, counterparty)?,
            total,
        })
    }

    /// The buyer's settlements under the contract.
    fn settlement_key(&self) -> module_sdk_ledger::settlements::SettlementKey {
        module_sdk_ledger::settlements::SettlementKey {
            counterparty: self.counterparty,
            contract: self.contract,
            side: Side::Customer,
        }
    }

    /// Whether the contract is in a foreign currency.
    fn foreign(&self) -> bool {
        !self.total.currency().is_uah()
    }

    /// The balances just before the supply: its own movements are not counted.
    fn before(&self) -> MomentBound {
        MomentBound::Before(self.doc.moment())
    }

    /// The part of a sale's total (in its contract's currency) whose first event was an earlier
    /// payment of the buyer under the contract (п. 187.1 ПКУ): the advance the sale offsets, from
    /// the register just before the sale. Money paid for returned goods and not credited as an
    /// advance is the seller's debt, which the settlements show as an advance (681) without a
    /// liability on 643. A shipment settled with it is the first event of its whole amount (п. 187.1
    /// «б», 192.1 ПКУ), so the part is limited by the VAT of the advance on 643
    /// (`module_sdk_ledger::vat::cover`). The offset through 681 is limited by the balance of 681,
    /// while the VAT of the advance follows the money received (the register). A contract in a
    /// foreign currency takes the offset of the settlements with their parts in the ledger.
    ///
    /// The posting closes the VAT of the advance on 643 by it.
    pub fn first_event_cover(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
    ) -> Result<(Amount, AdvanceVatBalance)> {
        // The contract's balances by its deals (`engine::settlements::invoice`). A sale of an
        // invoice takes the invoice's advance, then the money paid without an invoice; a sale that
        // does not name its deal takes the advances of every deal, which on 681 are kept apart from
        // the debts of the other deals. The counterparty is the first dimension of the register, so
        // this reads one key (bounded).
        let keyed = module_sdk_ledger::settlements::KeyedBalances::read(
            ctx,
            &self.doc.org,
            self.settlement_key(),
            self.before(),
            Some(module_sdk_ledger::typed::AnyDocRef(self.doc.id)),
        )?;
        let register = keyed.contract_view();

        if self.foreign() {
            let full = module_sdk_ledger::settlements::with_ledger(
                ctx,
                &self.doc.org,
                self.doc.date,
                self.settlement_key(),
                register,
                self.before(),
            )?;
            return Ok((
                advance_offset_in(full, self.total)?.cur().amount(),
                AdvanceVatBalance::unknown(),
            ));
        }

        let view = match keyed.view(self.invoice) {
            Some(v) => v,
            None => register,
        };
        let first_event = advance_offset_in(view, self.total)?.cur().amount();
        let (advance_uah, advance_vat) = keyed.reached_advance(self.invoice);

        // The VAT of the first-event advance that the register holds (643 «ПДВ авансу»): a sale
        // that takes the whole advance closes all of it («закриває залишком»).
        let advance = liability::vat_advance(
            ctx,
            &self.doc.org,
            (&self.counterparty.id(), &self.contract.id(), self.invoice),
            self.before(),
        )?;
        Ok(match advance {
            // Money paid for returned goods is not a first-event advance: only the share of the
            // advance's VAT is known.
            Some(advance) => (first_event.min_of(advance), AdvanceVatBalance::unknown()),
            None => (
                first_event,
                AdvanceVatBalance::new(advance_vat, advance_uah),
            ),
        })
    }

    /// The parts of the advance the supply `of` takes, `covered` hryvnias of them: what it closes
    /// as a shipment does, and what an increase of the price takes back from the tax invoices on
    /// the money ([`TaxedSupply::increases`]).
    ///
    /// The difference between the VAT of a part it closes and the VAT of the goods: when the sale
    /// takes an advance at another rate than its goods (20 % paid, 7 % shipped), the VAT of the
    /// advance above the VAT of the goods waits on 643 «Зменшення, що чекає реєстрації РК» for the
    /// adjustment with the code 104.
    fn advance_parts(
        &self,
        ctx: &dyn PostingReads,
        of: &TaxedSupply<'_>,
        covered: Amount,
    ) -> Result<IncreaseParts> {
        let mut lots = advance_lots::replay(
            ctx,
            &self.doc.org,
            module_sdk_ledger::vat::OUT,
            (&self.counterparty.id(), &self.contract.id(), self.invoice),
            self.before(),
            of.rates,
        )?;
        let by_rate =
            advance_lots::supply_lines(of.lines.iter().map(|(rate, gross, _)| (*rate, *gross)))?;
        let taken = lots.take_for_supply(&by_rate, covered)?;

        let rule = &advance_lots::PRICE_INCREASE_TWO_ADJUSTMENTS;
        // The tax invoice on the advance of a contract in a foreign currency is drawn up on the
        // hryvnias above the shipments, not on the currency of the advance, so the two adjustments
        // would not agree with 643: such a contract keeps the one adjustment.
        if let Some(supply) = of.increases
            && !self.foreign()
            && acts_on(ctx, &self.doc.org, rule, self.doc.date)?
        {
            let supplied = ctx.document(&supply)?.moment();
            return IncreaseParts::split(ctx, taken, supplied, self.doc.date);
        }
        Ok(IncreaseParts {
            before: Vec::new(),
            offset: taken,
        })
    }
}

/// What a return of goods or a decrease of their price takes from a supply to a buyer.
pub(crate) struct LoweredSupply<'a> {
    /// The amount with VAT, hryvnias.
    pub gross: Amount,
    /// The VAT of it that lowers the liabilities.
    pub vat: Amount,
    /// The single rate of the lines ([`single_rate`]).
    pub rate: Option<&'a str>,
}

/// The single rate of the lines, if they all share it.
pub(crate) fn single_rate<'a>(lines: impl IntoIterator<Item = &'a Line>) -> Option<&'a str> {
    let mut rates = lines.into_iter().map(|l| l.rate.as_str());
    let first = rates.next()?;
    rates.all(|rate| rate == first).then_some(first)
}

/// The liability Дт 643 Кт 641 on the money paid for the supply that `doc` lowers, when it is
/// credited as payment for future supplies: it is then an advance, the first event of п. 187.1 «а»
/// ПКУ on the date of the document (п. 201.7 ПКУ), booked as for an advance received. `None` if
/// the document frees no money.
pub(crate) fn credited_advance(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: &Deal,
    vat_rates: &VatRates,
    lowered: &LoweredSupply<'_>,
    content: String,
) -> Result<Option<GlEntry>> {
    let counterparty = Ref::new(deal.counterparty);
    let freed = liability::freed_by_return(
        ctx,
        &doc.org,
        (
            &deal.counterparty,
            &deal.contract,
            module_sdk_ledger::settlements::invoice_key(ctx, doc, counterparty)?,
        ),
        module_sdk_ledger::settlements::credited_to(ctx, doc, Side::Customer, counterparty)?,
        MomentBound::Before(doc.moment()),
        lowered.gross,
        doc.date,
    )?;
    let vat = match lowered.rate {
        Some(rate) => {
            liability::advance_part_vat(vat_rates, lowered.vat, freed, lowered.gross, rate)
        }
        None => liability::share(lowered.vat, freed, lowered.gross),
    };

    Ok(liability::advance(
        subs_643(ctx, deal, Kind643::Advance)?,
        vat,
        liability::vat_tax_id(ctx)?.as_deref(),
        content,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::amount;

    #[test]
    fn a_line_the_advance_was_not_closed_for_is_an_error() {
        let advance = BuyerAdvance {
            covered: vec![amount("20"), Amount::ZERO],
            subs: Default::default(),
        };
        assert_eq!(advance.covered_at(0).unwrap(), amount("20"));
        assert_eq!(advance.covered_at(1).unwrap(), Amount::ZERO);
        // Not zero: the whole VAT of the line would go to 641 a second time.
        assert!(matches!(advance.covered_at(2), Err(Error::Internal(_))));
    }
}
