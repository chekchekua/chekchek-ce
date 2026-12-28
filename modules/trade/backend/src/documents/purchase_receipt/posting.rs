//! Posting of a receipt: goods to the stock account for their kind (or into a shop at sale prices),
//! services to their expense account, the tax credit, the advance offset, `settlements`,
//! `vat_events` and the services of the minimum base (see the type's documentation).

use std::collections::{BTreeMap, VecDeque};

use module_sdk_ledger::analytics::LineRef;
use module_sdk_ledger::kernel::{CurAmount, Currency, Exact, Percent, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::StockMove;
use module_sdk_ledger::typed::{Account, Currencies, Ref, TypedRow, doc_in};
use module_sdk_ledger::vat::VatRate;

use super::model::{
    PurchaseReceipt, PurchaseReceiptHeader, PurchaseReceiptTables, ReceiptServiceRow,
};
use super::shop_receipt::{ShopReceipt, retail_receipt};
use crate::documents::codes::PURCHASE_RECEIPT;
use crate::documents::common::{
    Deal, DocumentValuation, Line, Priced, RecipientOfServices, SERVICES, SettlementMove, Side,
    UahFigures, VatEvents, assign_uah, charges_recipient_vat, counterparty_vat_payer, deal_balance,
    doc_vat_mode, is_purchase_side, load_deal, priced_lines, recipient_of_services,
    supply_valuation, with_cur,
};
use crate::model::items::Resolver;
use crate::ports::retail_pricing as retail;
use crate::registers::trade_services::service_purchase;
use module_sdk_ledger::fx::deal_rate_on;

/// The cost address of a service row.
const ADDRESS: &str = ReceiptServiceRow::F.expense.name();

/// The lines of a receipt priced in its contract's currency and in hryvnias. Posting books this
/// valuation and the form shows the same one (`common::put_uah_vat`), computed over the bounded
/// reads.
pub(crate) struct Valuation {
    deal: Deal,
    vat_rates: module_sdk_ledger::vat::VatRates,
    typed: module_sdk_ledger::typed::Doc<PurchaseReceipt>,
    goods: Vec<Line>,
    services: Vec<Line>,
    withholding: Option<module_sdk_ledger::movable_sale::Withholding>,
    v: DocumentValuation,
}

pub(crate) fn valuation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Valuation> {
    let deal = load_deal(ctx, doc, Side::Supplier, "counterparty", "contract")?;
    let mode = doc_vat_mode(ctx, doc)?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let typed = doc_in::<PurchaseReceipt>(doc.clone(), &Currencies::of(ctx))?;
    // A row is read only if it has a contract price: stock at 0,00 is against НП(С)БО 9 п. 8, 9,
    // 12, and a service at 0,00 changes nothing.
    let t = PurchaseReceiptTables::F;
    let (mut goods, mut services) = priced_lines(
        &vat_rates,
        Priced::of(t.goods, &typed.tables.goods, mode)?,
        Priced::of(t.services, &typed.tables.services, mode)?.rows(),
        mode,
        rate.currency(),
    );
    let total_cur = CurAmount::sum(
        rate.currency(),
        goods.iter().chain(&services).map(Line::cur_total),
    )?;
    // Computes the ПДФО and the military levy of a natural-person seller (п. 173.3 ПКУ) on the
    // total in hryvnias (the invariants reject a contract in a currency); the debt to the seller is
    // the total less these taxes.
    let withholding = match module_sdk_ledger::movable_sale::withholding(
        ctx,
        &doc.org,
        doc.date,
        Some(typed.header.counterparty),
        &doc.header,
        total_cur.amount(),
    )? {
        None => None,
        Some(Err(e)) => {
            let (field, message) = e.field_message();
            return Err(Error::field(field, message));
        }
        Some(Ok(w)) => Some(w),
    };
    let withheld = match &withholding {
        Some(w) => w.pdfo + w.military_levy,
        None => Amount::ZERO,
    };
    let due_cur = CurAmount::new(total_cur.amount() - withheld, rate.currency());
    let balance = deal_balance(ctx, doc, &deal, Side::Supplier)?;
    // Values the debt: the part covered by a paid advance is at the advance's hryvnias, the rest at
    // the rate. Taxes are withheld from a natural person only under a contract in hryvnias, whose
    // rows keep their amounts.
    let v = supply_valuation(ctx, doc, (&deal, Side::Supplier), balance, due_cur, &rate)?;
    {
        let mut all: Vec<&mut Line> = goods.iter_mut().chain(services.iter_mut()).collect();
        assign_uah(&vat_rates, &mut all, &v, mode)?;
    }
    Ok(Valuation {
        deal,
        vat_rates,
        typed,
        goods,
        services,
        withholding,
        v,
    })
}

/// The lines' tax credit events, by rate.
fn supply_events(goods: &[Line], services: &[Line]) -> VatEvents {
    let mut events = VatEvents::default();
    for l in goods.iter().chain(services) {
        events.add(&l.rate, l.uah.base, l.uah.vat);
    }
    events
}

/// A supplier who is not a VAT payer issues no tax invoice: no event of the tax credit
/// (п. 198.6 ПКУ).
fn books_events(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(ctx.is_vat_payer(&doc.org, doc.date)? && counterparty_vat_payer(ctx, doc)? != Some(false))
}

/// The hryvnias of the receipt its posting books ([`post`]: the debt of `settlements`, the
/// events of the tax credit), for its form.
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    let val = valuation(ctx, doc)?;
    Ok(UahFigures {
        debt: (!val.v.total.is_zero()).then_some(val.v.total_uah),
        events: books_events(ctx, doc)?.then(|| supply_events(&val.goods, &val.services)),
    })
}

/// The recipient's VAT on a service of a nonresident. п. 208.2 ПКУ: «за основною ставкою податку або
/// за ставкою 7 відсотків для послуг, визначених абзацами четвертим - шостим підпункту "в" пункту
/// 193.1». The service kind from its card is matched against the core's norms on the date of the
/// act. A service that is not an object of VAT (royalties, пп. 196.1.6 ПКУ) bears none.
fn recipient_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    date: Date,
    l: &Line,
) -> Result<Amount> {
    let card = module_sdk_ledger::core_catalogs::ItemData::F;
    let (kind, rate) = match ctx.catalog_item_opt(&l.item)? {
        Some(item) => (
            item.data.read(card.reduced_service)?,
            item.data.read(card.vat_rate)?,
        ),
        None => (None, None),
    };
    if rate == Some(VatRate::NotObject) || l.rate == VatRate::NotObject.code() {
        return Ok(Amount::ZERO);
    }
    let rate = module_sdk_ledger::vat::recipient_rate(ctx, date, kind)?;
    Ok(l.uah.net().mul_dec(rate.fraction()))
}

/// The recipient's VAT of a receipt by the month it arose in: the tax arises on the earlier of the
/// payment and the act (п. 187.8 ПКУ), and its calculation is by month (п. 208.4).
pub(crate) struct RecipientVat {
    /// The VAT of the month of the act by service: on what is paid in that month or not paid yet.
    lines: Vec<Amount>,
    /// The VAT on the payments of the earlier months, by the date of the payment. The receipt does
    /// not book it.
    pub earlier: Vec<(Date, Amount)>,
}

impl RecipientVat {
    /// The VAT of the month of the act.
    pub fn of_month(&self) -> Amount {
        self.lines.iter().copied().sum()
    }

    pub fn of_earlier_months(&self) -> Amount {
        self.earlier.iter().map(|(_, vat)| *vat).sum()
    }

    /// «3 600,00 грн — 20.10.2026; 5 400,00 грн — 20.11.2026».
    pub fn earlier_text(&self) -> String {
        self.earlier
            .iter()
            .map(|(day, vat)| {
                format!(
                    "{} грн — {}",
                    module_sdk_ledger::format::amount(*vat),
                    module_sdk_ledger::kernel::format_date_ua(*day)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// The recipient's VAT on all the services of the receipt, charged or not.
pub(crate) fn recipient_vat_of_receipt(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<RecipientVat> {
    split_recipient_vat(ctx, doc, &valuation(ctx, doc)?)
}

fn split_recipient_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Valuation,
) -> Result<RecipientVat> {
    let mut lines = Vec::new();
    for l in &receipt.services {
        lines.push(recipient_vat(ctx, doc.date, l)?);
    }
    let whole = receipt.v.total_uah.exact();
    // A single tax payer that chose to charge the VAT charges it all by the act.
    if recipient_of_services(ctx, doc)? == Some(RecipientOfServices::SingleTax) || whole.is_zero() {
        return Ok(RecipientVat {
            lines,
            earlier: Vec::new(),
        });
    }
    let paid = paid_in_earlier_months(ctx, doc, receipt)?;
    let paid_total: Exact = paid.iter().map(|(_, part)| *part).sum();
    if paid_total.is_zero() {
        return Ok(RecipientVat {
            lines,
            earlier: Vec::new(),
        });
    }

    let total: Amount = lines.iter().copied().sum();
    let of_month = Exact::from(Percent::from_int(100)) - part_of(paid_total, whole)?;
    let lines: Vec<Amount> = lines
        .into_iter()
        .map(|vat| vat.pro_rata(of_month, Rounding::Kopeck))
        .collect();
    // The last payment takes the kopecks of the rounding.
    let mut left = total - lines.iter().copied().sum::<Amount>();
    let mut earlier = Vec::new();
    for (i, (day, part)) in paid.iter().enumerate() {
        let vat = if i + 1 == paid.len() {
            left
        } else {
            total.pro_rata(part_of(*part, whole)?, Rounding::Kopeck)
        };
        left -= vat;
        if vat.is_positive() {
            earlier.push((*day, vat));
        }
    }
    Ok(RecipientVat { lines, earlier })
}

/// `part / whole`, unrounded. The callers divide by the sum of a receipt or of an advance, which is
/// never zero.
fn part_of(part: Exact, whole: Exact) -> Result<Exact> {
    part.checked_div(whole)
        .ok_or_else(|| Error::internal("частка нульової суми розрахунків"))
}

/// The hryvnias `uah` of the amount `whole` that fall on its part `part`, unrounded.
fn uah_of_part(uah: Exact, part: CurAmount, whole: CurAmount) -> Result<Exact> {
    part_of(uah * part.amount().exact(), whole.amount().exact())
}

/// An open advance of a deal: the date of its payment, the amount in the currency of the contract
/// and its hryvnias.
struct OpenAdvance {
    paid_on: Date,
    cur: CurAmount,
    uah: Exact,
}

/// The settlements of one deal of the contract (an invoice, or the money without one) replayed up
/// to the receipt.
struct Settled {
    debt: CurAmount,
    advances: VecDeque<OpenAdvance>,
}

impl Settled {
    fn new(currency: Currency) -> Self {
        Settled {
            debt: CurAmount::zero(currency),
            advances: VecDeque::new(),
        }
    }

    /// Money paid, or goods returned: closes the debt, and the rest is an advance.
    fn pay(&mut self, on: Date, cur: CurAmount, uah: Exact) -> Result<()> {
        let closes = self.debt.min_of(cur)?;
        self.debt = self.debt.checked_sub(closes)?;
        let rest = cur.checked_sub(closes)?;
        if rest.is_positive() {
            self.advances.push_back(OpenAdvance {
                paid_on: on,
                cur: rest,
                uah: uah_of_part(uah, rest, cur)?,
            });
        }
        Ok(())
    }

    /// Takes `cur` of the advances: a supply the oldest first, as `settlements::allocation` does, a
    /// refund the latest first (the money returned is that of the last payment). Returns the parts
    /// taken; what is not covered stays the debt.
    fn take(&mut self, cur: CurAmount, supply: bool) -> Result<Vec<OpenAdvance>> {
        let mut left = cur;
        let mut out = Vec::new();
        while left.is_positive() {
            let next = if supply {
                self.advances.pop_front()
            } else {
                self.advances.pop_back()
            };
            let Some(a) = next else { break };
            let part = a.cur.min_of(left)?;
            let uah = uah_of_part(a.uah, part, a.cur)?;
            left = left.checked_sub(part)?;
            let rest = a.cur.checked_sub(part)?;
            if rest.is_positive() {
                let rest = OpenAdvance {
                    paid_on: a.paid_on,
                    cur: rest,
                    uah: a.uah - uah,
                };
                if supply {
                    self.advances.push_front(rest);
                } else {
                    self.advances.push_back(rest);
                }
            }
            out.push(OpenAdvance {
                paid_on: a.paid_on,
                cur: part,
                uah,
            });
        }
        self.debt = self.debt.checked_add(left)?;
        Ok(out)
    }
}

/// The settlements of every deal of the contract (an invoice, or the money without one) before the
/// receipt.
fn settled_deals(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Valuation,
) -> Result<BTreeMap<Option<Id>, Settled>> {
    use module_sdk_ledger::settlements::{REGISTER, SettlementRecord, queries};
    let currency = receipt.v.offset.cur().currency();
    let f = SettlementRecord::F;
    let mut moves = ctx.key_movements(
        REGISTER,
        &doc.org,
        &queries::key(
            receipt.deal.counterparty,
            receipt.deal.contract,
            Side::Supplier,
        ),
        None,
        Some(MomentBound::Before(doc.moment())),
    )?;
    moves.sort_by_key(|m| m.moment);

    let mut deals = BTreeMap::new();
    for m in moves.iter().filter(|m| m.recorder_id != doc.id) {
        let deal = deals
            .entry(m.row.dim_id(f.invoice.name())?)
            .or_insert_with(|| Settled::new(currency));
        let signed = |amount: Amount| if m.sign < 0 { -amount } else { amount };
        let cur = CurAmount::new(signed(m.row.amount(f.cur_amount.name())?), currency);
        if cur.is_negative() {
            let uah = -signed(m.row.amount(f.amount.name())?);
            deal.pay(m.moment.date, -cur, uah.exact())?;
        } else if cur.is_positive() {
            let supply = ctx
                .document_type_of(&m.recorder_id)?
                .is_some_and(|t| is_purchase_side(ctx.app(), &t));
            deal.take(cur, supply)?;
        }
    }
    Ok(deals)
}

/// The hryvnias of the advance the receipt settles that were paid in the months before its month,
/// by the date of the payment. What it takes of each deal is told by the settlements themselves
/// ([`module_sdk_ledger::settlements::KeyedBalances::allocate`]), so that the dates are those of
/// the money that its movement closes.
fn paid_in_earlier_months(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Valuation,
) -> Result<Vec<(Date, Exact)>> {
    use module_sdk_ledger::settlements::{SettlementKey, settled_balances};
    let offset = receipt.v.offset;
    let whole = offset.cur();
    if !offset.uah().is_positive() || !whole.is_positive() {
        return Ok(Vec::new());
    }
    let key = SettlementKey {
        counterparty: Ref::new(receipt.deal.counterparty),
        contract: Ref::new(receipt.deal.contract),
        side: Side::Supplier,
    };
    let before = MomentBound::Before(doc.moment());
    let parts = match settled_balances(ctx, doc, key, before)? {
        Some((deal, mut balances)) => {
            let mut supply = balances.part(None);
            supply.uah = offset.uah();
            supply.cur = whole;
            supply.vat = Amount::ZERO;
            balances
                .allocate(deal, supply)?
                .into_iter()
                .map(|(invoice, part)| (invoice, part.cur))
                .collect()
        }
        // No supplier's invoices: all the money is that of the contract.
        None => vec![(None, whole)],
    };
    let mut deals = settled_deals(ctx, doc, receipt)?;
    let mut covered = CurAmount::zero(whole.currency());
    let mut taken: Vec<OpenAdvance> = Vec::new();
    for (invoice, cur) in parts {
        if let Some(deal) = deals.get_mut(&invoice) {
            for part in deal.take(cur, true)? {
                covered = covered.checked_add(part.cur)?;
                taken.push(part);
            }
        }
    }
    let uah: Exact = taken.iter().map(|a| a.uah).sum();
    if uah.is_zero() {
        return Ok(Vec::new());
    }

    // The hryvnias of the valuation: the average of the advances of different rates.
    let valued = uah_of_part(offset.uah().exact(), covered, whole)?;
    let month = Period::of(doc.date);
    let mut out: Vec<(Date, Exact)> = Vec::new();
    for a in taken.iter().filter(|a| Period::of(a.paid_on) < month) {
        let part = part_of(valued * a.uah, uah)?;
        match out.iter_mut().find(|(day, _)| *day == a.paid_on) {
            Some((_, sum)) => *sum += part,
            None => out.push((a.paid_on, part)),
        }
    }
    out.sort_by_key(|(day, _)| *day);
    Ok(out)
}

/// The recipient's VAT in the entries of the posted receipt.
pub(crate) fn booked_recipient_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Amount> {
    Ok(ctx
        .recorder_entries(&doc.id)?
        .iter()
        .filter(|e| module_sdk_ledger::acc::TAXES.is(&e.entry.cr))
        .map(|e| e.entry.amount)
        .sum())
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let receipt = valuation(ctx, doc)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &receipt)?;

    posting.goods(&mut set)?;
    posting.services(&mut set)?;
    posting.withheld_taxes(&mut set)?;
    posting.debt(&mut set);
    if books_events(ctx, doc)? {
        supply_events(&receipt.goods, &receipt.services).emit(
            &receipt.vat_rates,
            &mut set,
            &receipt.deal,
            "IN",
            "SHIPMENT",
            PURCHASE_RECEIPT,
        )?;
    }

    Ok(set)
}

/// The posting of the receipt `doc`: what its steps share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    receipt: &'a Valuation,
    res: Resolver,
    chart: Chart,
    /// The account of the debt to the supplier, 631 or 632.
    payable: Account,
    /// The analytics of that debt.
    parties: [Id; 2],
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document, receipt: &'a Valuation) -> Result<Self> {
        let deal = &receipt.deal;
        let res = Resolver::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let payable = Account::parse(
            res.trade().supplier_account(deal.foreign_accounts()),
            &chart,
        )?;
        Ok(Posting {
            ctx,
            doc,
            receipt,
            res,
            chart,
            payable,
            parties: deal.parties(),
        })
    }

    /// The goods, into the stock of the warehouse or into a shop at sale prices.
    fn goods(&self, set: &mut MovementSet) -> Result<()> {
        let (ctx, doc, receipt) = (self.ctx, self.doc, self.receipt);
        if receipt.goods.is_empty() {
            return Ok(());
        }

        let warehouse = doc.header.read_req(PurchaseReceiptHeader::F.warehouse)?;
        let store = retail::sale_store(ctx, &doc.org, &warehouse)?;
        let mut shop = match &store {
            Some(store) => ShopReceipt::new(ctx, doc, store, &self.payable, &self.parties)?,
            None => None,
        };
        for (l, row) in receipt.goods.iter().zip(&receipt.typed.tables.goods) {
            match shop.as_mut() {
                Some(shop) => retail_receipt(ctx, doc, set, l, row, shop)?,
                None => self.goods_in_stock(set, l, warehouse.id())?,
            }
            set.entry(self.tax_credit(l));
        }
        Ok(())
    }

    /// A line of goods on the stock account by the kind of the item: 281 goods, 201 materials, 22
    /// low-value items, 25 / 26 own products (Інструкція 291).
    fn goods_in_stock(&self, set: &mut MovementSet, l: &Line, warehouse: Id) -> Result<()> {
        let stock = match &self.res.accounts(self.ctx, &l.item)?.stock {
            Some(code) => Account::parse(code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };
        set.entry(with_cur(
            GlEntry::between(stock, self.payable.clone(), l.uah.net())
                .dr_by_kind(&self.chart, [("item", l.item), ("warehouse", warehouse)])
                .dr_qty(l.qty)
                .cr_subs(self.parties)
                .content(format!("Надходження товарів, {}", self.doc.number)),
            false,
            l.cur_net(),
        ));
        set.movement(
            StockMove::receipt(warehouse, l.item)
                .batch(self.doc.id)
                .qty(l.qty)
                .amount(l.uah.net())
                .movement()
                .line(l.line_no()),
        );
        Ok(())
    }

    fn tax_credit(&self, l: &Line) -> GlEntry {
        with_cur(
            GlEntry::between(
                self.res.trade().vat_credit.clone(),
                self.payable.clone(),
                l.uah.vat,
            )
            .dr_subs(self.parties)
            .cr_subs(self.parties)
            .content(format!("Податковий кредит з ПДВ, {}", self.doc.number)),
            false,
            l.cur_vat(),
        )
    }

    /// The services, each on the account of expenses of its row.
    fn services(&self, set: &mut MovementSet) -> Result<()> {
        // The recipient's VAT on the services of a nonresident, for a buyer that is not a VAT payer
        // (п. 208.2 ПКУ): at the basic rate on the volume, booked as an expense of the services (no
        // tax credit).
        let recipient_tax = if charges_recipient_vat(self.ctx, self.doc)? {
            let vat = split_recipient_vat(self.ctx, self.doc, self.receipt)?;
            let tax = self
                .ctx
                .require_catalog_by_code("tax", module_sdk_ledger::vat::liability::VAT_TAX)?;
            Some((tax.id, vat.lines))
        } else {
            None
        };

        let rows = &self.receipt.typed.tables.services;
        for (i, (l, row)) in self.receipt.services.iter().zip(rows).enumerate() {
            // The row's cost address: its account, its values by kind (23 = [item of expenses,
            // division, product], 91 = [item, division], 92 / 93 / 94x = [item]) and the
            // organization's analytic types. The core puts each on its side of the entry.
            let line = LineRef::new(SERVICES, i);
            let Some(address) = &row.expense else {
                return Err(Error::field(
                    line.path(ADDRESS),
                    "Вкажіть рахунок витрат рядка послуг",
                ));
            };
            let account = Account::parse(address.account.code(), &self.chart)?;
            set.entry(with_cur(
                GlEntry::between(account.clone(), self.payable.clone(), l.uah.net())
                    .dr_analytics(&self.chart, &address.analytics)
                    .from_line(line)
                    .cr_subs(self.parties)
                    .content(format!("Отримані послуги, {}", self.doc.number)),
                false,
                l.cur_net(),
            ));
            set.entry(self.tax_credit(l));

            if let Some((vat_tax, vat)) = &recipient_tax {
                let vat = vat[i];
                if !vat.is_zero() {
                    set.entry(
                        GlEntry::between(account, module_sdk_ledger::acc::TAXES.account(), vat)
                            .dr_analytics(&self.chart, &address.analytics)
                            .from_line(line)
                            .cr_subs([*vat_tax])
                            .content(format!(
                                "ПДВ отримувача послуг нерезидента (п. 208.2 ПКУ), {}",
                                self.doc.number
                            )),
                    );
                }
            }

            // Records the purchase price of the service for the minimum base of its resale (п. 188.1
            // ПКУ).
            if let Some(m) = service_purchase(Ref::new(l.item), l.qty, l.uah.net()) {
                set.movement(m);
            }
        }
        Ok(())
    }

    /// The taxes withheld from a natural person who sells movable property (п. 173.3 ПКУ).
    fn withheld_taxes(&self, set: &mut MovementSet) -> Result<()> {
        let Some(withholding) = &self.receipt.withholding else {
            return Ok(());
        };
        let property = module_sdk_ledger::movable_sale::SaleStatement::of_header(&self.doc.header)?
            .map(|s| s.property)
            .ok_or_else(|| Error::internal("the statement of the seller is gone"))?;
        for e in module_sdk_ledger::movable_sale::entries(
            self.ctx,
            withholding,
            &self.payable,
            self.parties,
            property,
            &self.doc.number,
        )? {
            set.entry(e);
        }
        Ok(())
    }

    /// The debt to the supplier and the advance it takes.
    fn debt(&self, set: &mut MovementSet) {
        let Valuation {
            deal,
            goods,
            services,
            v,
            ..
        } = self.receipt;
        if let Some(e) = module_sdk_ledger::settlements::offset_advance_valued(
            Side::Supplier,
            &self.res.trade().settlements,
            deal,
            v.offset,
            format!("Залік авансу, виданого постачальнику, {}", self.doc.number),
        ) {
            set.entry(e);
        }

        if v.total_uah.is_zero() && v.total.is_zero() {
            return;
        }
        let vat = goods.iter().chain(services).map(|l| l.uah.vat).sum();
        set.movement(
            SettlementMove::of(deal, Side::Supplier)
                .sign(1)
                .valued(v.valued())
                .vat(vat)
                .movement(),
        );
    }
}
