//! Posting of a return to a supplier: the goods written off from the receipt's batch by costing
//! requests, the tax credit corrected, an overpayment as an advance issued, the exchange difference
//! of a currency contract, `settlements` and `vat_events` (see the type's documentation).

use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Balance;
use module_sdk_ledger::stock::DR_CURRENCY;
use module_sdk_ledger::typed::{Account, Currencies, Kind, Ref, TypedRow, doc_in};
use module_sdk_ledger::vat::min_base;

use super::model::{SupplierReturn, SupplierReturnHeader, SupplierReturnTables};
use super::{BATCH_ATTR, RETURN_ATTR};
use crate::documents::codes::SUPPLIER_RETURN;
use crate::documents::common::{
    Deal, DocumentValuation, Line, Priced, SettlementMove, Side, UahFigures, VatEvents, assign_uah,
    counterparty_vat_payer, credited_notice, deal_balance, doc_vat_mode, load_deal,
    priced_read_lines, read_doc_lines, return_excess_in, settles_at_rate, valued, with_cur,
};
use crate::documents::customer_return;
use crate::model::items::Resolver;
use crate::setup::seed::{RETURN_GAIN_ITEM, RETURN_LOSS_ITEM};
use module_sdk_ledger::fx::deal_rate_on;

/// The lines of a return to a supplier priced in the contract currency and in hryvnias at the rate
/// of its date, and the debt it reduces. Posting books this valuation and the form shows the same
/// one (`common::put_uah_vat`), computed over the bounded reads.
pub(crate) struct Valuation {
    deal: Deal,
    vat_rates: module_sdk_ledger::vat::VatRates,
    currency: Currency,
    typed: module_sdk_ledger::typed::Doc<SupplierReturn>,
    lines: Vec<Line>,
    total_cur: CurAmount,
    total_uah: Amount,
    receipt_rate: Option<(Amount, Amount)>,
}

pub(crate) fn valuation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Valuation> {
    let deal = load_deal(ctx, doc, Side::Supplier, "counterparty", "contract")?;
    let mode = doc_vat_mode(ctx, doc)?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let typed = doc_in::<SupplierReturn>(doc.clone(), &Currencies::of(ctx))?;
    // The rows are read only with their contract prices.
    let mut lines = priced_read_lines(
        &vat_rates,
        Priced::of(SupplierReturnTables::F.goods, &typed.tables.goods, mode)?,
        mode,
        rate.currency(),
    );
    let total_cur = CurAmount::sum(rate.currency(), lines.iter().map(Line::cur_total))?;
    let v = DocumentValuation::at_rate(total_cur, &rate)?;
    {
        let mut all: Vec<&mut Line> = lines.iter_mut().collect();
        assign_uah(&vat_rates, &mut all, &v, mode)?;
    }
    // Under a currency contract the goods go back at their historical value: the return price in
    // currency at the rate of the receipt (НП(С)БО 21 п. 7 «б»), or without a receipt at the rate
    // of the document.
    let receipt_rate = match typed.header.receipt.map(|r| r.id()) {
        Some(b) if deal.foreign() => receipt_rate(ctx, &b)?,
        _ => None,
    };
    Ok(Valuation {
        deal,
        vat_rates,
        currency: rate.currency(),
        typed,
        lines,
        total_cur,
        total_uah: v.total_uah,
        receipt_rate,
    })
}

impl Valuation {
    /// The receipt the goods go back by.
    fn receipt(&self) -> Option<Id> {
        self.typed.header.receipt.map(|r| r.id())
    }
}

/// The net of a line at historical value ([`valuation`]).
fn historical(receipt_rate: Option<(Amount, Amount)>, l: &Line) -> Amount {
    match receipt_rate {
        Some((uah, cur)) => l.cur.net().mul_dec(uah.decimal() / cur.decimal()),
        None => l.uah.net(),
    }
}

/// The debt the return reduces in hryvnias: the historical net of the lines and their VAT.
fn reversed(receipt_rate: Option<(Amount, Amount)>, lines: &[Line]) -> Amount {
    lines
        .iter()
        .map(|l| historical(receipt_rate, l) + l.uah.vat)
        .sum()
}

/// The lines' events, by rate: the correction of the tax credit and the buyer's own supply of the
/// part that `supply` takes; together they make up the base and the VAT of every line.
fn return_events(lines: &[Line], supply: &BuyerSupply) -> (VatEvents, VatEvents) {
    let (mut events, mut supply_events) = (VatEvents::default(), VatEvents::default());
    for (i, l) in lines.iter().enumerate() {
        let (supply_base, supply_vat) = supply.line(i);
        events.add(&l.rate, l.uah.base - supply_base, l.uah.vat - supply_vat);
        supply_events.add(&l.rate, supply_base, supply_vat);
    }
    (events, supply_events)
}

/// The hryvnias of the return that posting books ([`post`]: the debt of `settlements`, and the
/// events of a VAT payer whose supplier is one), for its form. The buyer's own supply only moves
/// the amounts between its two kinds of events, so they are the same without it.
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    let val = valuation(ctx, doc)?;
    let (events, supply) = return_events(&val.lines, &BuyerSupply::default());
    Ok(UahFigures {
        debt: (!val.total_cur.is_zero()).then_some(reversed(val.receipt_rate, &val.lines)),
        events: books_events(ctx, doc)?.then(|| events.merged(&supply)),
    })
}

/// A VAT payer books the events of a return to a supplier who is one (п. 198.6 ПКУ).
fn books_events(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(ctx.is_vat_payer(&doc.org, doc.date)? && counterparty_vat_payer(ctx, doc)? != Some(false))
}

/// The notice of a return whose money is credited without an invoice ([`credited_notice`]).
pub(super) fn credited_without_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    credited_notice(ctx, doc, Side::Supplier, || {
        let ret = valuation(ctx, doc)?;
        Ok((ret.deal, valued(ret.total_cur, ret.total_uah)))
    })
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let ret = valuation(ctx, doc)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &ret)?;

    for (i, l) in ret.lines.iter().enumerate() {
        posting.goods_written_off(&mut set, l)?;
        posting.line_vat(&mut set, i, l);
    }
    posting.debt(&mut set)?;
    if posting.books_events {
        posting.vat_events(&mut set)?;
    }

    Ok(set)
}

/// The posting of the return `doc`: what its steps share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    ret: &'a Valuation,
    res: Resolver,
    chart: Chart,
    warehouse: Id,
    /// The debt to the supplier just before the return.
    balance: Balance,
    /// The account of the debt to the supplier, 631 or 632.
    payable: Account,
    books_events: bool,
    /// A provisional decision: the part of the return on the supplier's tax invoices older than
    /// 1095 days is the buyer's own supply under the option of the VAT module.
    supply: BuyerSupply,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document, ret: &'a Valuation) -> Result<Self> {
        let deal = &ret.deal;
        let res = Resolver::for_posting(ctx)?;
        let warehouse = doc.header.read_req(SupplierReturnHeader::F.warehouse)?.id();
        let balance = deal_balance(ctx, doc, deal, Side::Supplier)?;
        let chart = ctx.chart()?;
        let payable = Account::parse(
            res.trade().supplier_account(deal.foreign_accounts()),
            &chart,
        )?;

        // Make sure the items of the difference calculator exist before anything is written.
        ctx.require_catalog_by_code(ExpenseItem::CODE, RETURN_LOSS_ITEM)?;
        ctx.require_catalog_by_code(IncomeItem::CODE, RETURN_GAIN_ITEM)?;

        let books_events = books_events(ctx, doc)?;
        let supply = if books_events {
            BuyerSupply::of(ctx, doc, ret)?
        } else {
            BuyerSupply::default()
        };
        Ok(Posting {
            ctx,
            doc,
            ret,
            res,
            chart,
            warehouse,
            balance,
            payable,
            books_events,
            supply,
        })
    }

    /// The request for the goods of a line, written off at cost straight against the debt (no
    /// clearing account 949); the price difference is booked by the calculator
    /// `trade.return_diff`. The goods returned are the units of the receipt: they are written off
    /// from its batch (identified cost, П(С)БО 9 п. 16, 17), not by FIFO.
    fn goods_written_off(&self, set: &mut MovementSet, l: &Line) -> Result<()> {
        let foreign = self.ret.deal.foreign();
        let net = historical(self.ret.receipt_rate, l);
        let mut attrs = json!({RETURN_ATTR: {"net": net, "foreign": foreign}});
        if foreign {
            let currency = self.ret.currency.as_str();
            attrs[RETURN_ATTR]["currency"] = json!(currency);
            attrs[DR_CURRENCY] = json!({"currency": currency, "amount": l.cur.net()});
        }
        if let Some(batch) = self.ret.receipt() {
            attrs[BATCH_ATTR] = json!(batch);
        }

        let stock = match self.res.accounts(self.ctx, &l.item)?.stock {
            Some(code) => Account::parse(&code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };
        set.cost(
            CostingRequest::of_stock(
                Ref::new(self.warehouse),
                Ref::new(l.item),
                l.qty,
                self.payable.clone(),
            )
            .dr_subs(self.ret.deal.parties())
            .cr(stock)
            .content(format!(
                "Повернення товарів постачальнику, {}",
                self.doc.number
            ))
            .attrs(attrs)
            .line(l.line_no()),
        );
        Ok(())
    }

    /// The VAT of line `i`: the correction of the tax credit and the liability of the part that is
    /// the buyer's own supply.
    fn line_vat(&self, set: &mut MovementSet, i: usize, l: &Line) {
        let parties = self.ret.deal.parties();
        let (_, supply_vat) = self.supply.line(i);
        let credit_vat = l.uah.vat - supply_vat;

        if !credit_vat.is_zero() || supply_vat.is_zero() {
            set.entry(with_cur(
                GlEntry::between(
                    self.payable.clone(),
                    self.res.trade().vat_credit.clone(),
                    credit_vat,
                )
                .dr_subs(parties)
                .cr_subs(parties)
                .content(format!(
                    "Коригування податкового кредиту при поверненні, {}",
                    self.doc.number
                )),
                true,
                cur_part(l, credit_vat),
            ));
        }

        if !supply_vat.is_zero() {
            // п. 192.1 абз. 2, пп. 14.1.191, п. 185.1 «а» ПКУ: the liability of the buyer's supply
            // on 641 by the document of its first event (`module_sdk_ledger::vat::liability`)
            set.entry(with_cur(
                module_sdk_ledger::vat::liability::direct(
                    GlEntry::between(
                        self.payable.clone(),
                        self.res.trade().vat_liability.clone(),
                        supply_vat,
                    )
                    .dr_subs(parties)
                    .cr_subs(parties)
                    .content(format!(
                        "ПДВ: повернення товарів за ПН постачальника, складеною понад 1095 днів тому, — постачання покупця (п. 192.1 абз. 2, пп. 14.1.191 ПКУ), {}",
                        self.doc.number
                    )),
                    self.supply.tax.as_deref(),
                ),
                true,
                cur_part(l, supply_vat),
            ));
        }
    }

    /// The debt to the supplier that the return settles, and the overpayment as an advance.
    fn debt(&self, set: &mut MovementSet) -> Result<()> {
        let ret = self.ret;
        let deal = &ret.deal;
        let excess = return_excess_in(self.balance, valued(ret.total_cur, ret.total_uah))?;
        if excess.uah().is_positive() {
            set.entry(with_cur(
                GlEntry::between(
                    Account::parse(self.res.trade().advances_issued(), &self.chart)?,
                    self.payable.clone(),
                    excess.uah(),
                )
                .dr_subs(deal.parties())
                .cr_subs(deal.parties())
                .content(format!(
                    "Переплата постачальнику після повернення віднесена на аванси, {}",
                    self.doc.number
                )),
                false,
                excess.cur(),
            ));
        }

        // The part of the debt reduction that arises only from the rate is an exchange difference
        // (НП(С)БО 21 п. 4, 8: 714 / 945), not a difference of the return. The movement declares
        // that the return settles the debt at its hryvnias, and the calculator `fx_settlement`
        // books the difference against the book value of the settled part.
        let vat: Amount = ret.lines.iter().map(|l| l.uah.vat).sum();
        set.movement(settles_at_rate(
            deal,
            SettlementMove::of(deal, Side::Supplier)
                .sign(-1)
                .valued(valued(
                    ret.total_cur,
                    reversed(ret.receipt_rate, &ret.lines),
                ))
                // The return lowers the VAT of the purchase first event by this amount; the buyer's
                // own supply is not a correction of it (its event is `OUT`).
                .vat(vat - self.supply.vat())
                .movement(),
        ));
        Ok(())
    }

    /// The events of the return and, for the part that is the buyer's own supply, its events and
    /// the liabilities of the minimum base.
    fn vat_events(&self, set: &mut MovementSet) -> Result<()> {
        let ret = self.ret;
        let (events, supply_events) = return_events(&ret.lines, &self.supply);
        events.emit_with(
            &ret.vat_rates,
            set,
            &ret.deal,
            "IN",
            "RETURN",
            SUPPLIER_RETURN,
            customer_return::credit_attrs(customer_return::credit_as_advance(self.doc)?),
        )?;
        if !self.supply.any() {
            return Ok(());
        }

        // The first event of the buyer's supply: the tax invoice on the supplier under the
        // purchase contract (п. 187.1, 201.10 ПКУ), the generator of the VAT module.
        supply_events.emit_with(
            &ret.vat_rates,
            set,
            &ret.deal,
            "OUT",
            "SHIPMENT",
            SUPPLIER_RETURN,
            // The VAT module's `invoices::buyer_supply` reads it.
            module_sdk_ledger::vat::attrs::VatEventAttrs {
                buyer_supply: Some(true),
                ..Default::default()
            },
        )?;

        // п. 188.1 абз. 2 ПКУ: the base of the supply may not be below the purchase price, so the
        // excess brings liabilities and a tax invoice of type 15.
        min_base::book(
            self.ctx.reads(),
            set,
            &self.supply.min_base,
            Ref::new(ret.deal.counterparty),
            Ref::new(ret.deal.contract),
            1,
            self.doc,
            None,
        )
    }
}

/// The currency VAT amount of a row, in the same share that `part` is of its hryvnia VAT.
fn cur_part(l: &Line, part: Amount) -> CurAmount {
    if part == l.uah.vat || l.uah.vat.is_zero() {
        return CurAmount::new(
            if part == l.uah.vat {
                l.cur.vat
            } else {
                Amount::ZERO
            },
            l.currency,
        );
    }
    CurAmount::new(
        Amount::new(l.cur.vat.decimal() * part.decimal() / l.uah.vat.decimal()),
        l.currency,
    )
}

/// The part of a return to the supplier that is the buyer's own supply, not a correction of the tax
/// credit (a provisional decision). It covers the goods of the supplier's tax invoices whose
/// adjustment can no longer be registered, «Розрахунок коригування … не може бути зареєстрований …
/// пізніше 1095 календарних днів з дати складання податкової накладної» (п. 192.1 абз. 2 ПКУ),
/// under the option of the VAT module `vat.returnPastAdjustmentTerm` = `SUPPLY` (the port
/// `module_sdk_ledger::ports::PurchaseTaxInvoices::buyer_supply`; the position of the ДПС, ЗІР
/// 101.15 № 44888, an auxiliary source). Holds by row the base and the VAT of the supply, and the
/// liabilities of the minimum base (п. 188.1 абз. 2 ПКУ) when the return price is below the
/// purchase price of the receipt.
#[derive(Debug, Default)]
struct BuyerSupply {
    /// `(base, VAT)` of the supply by row, hryvnias.
    rows: Vec<(Amount, Amount)>,
    /// The liabilities on the excess of the purchase price by rate.
    min_base: min_base::ByRate,
    /// The subconto «ПДВ» of 641.
    tax: Option<String>,
}

impl BuyerSupply {
    fn of(ctx: &PostingCtx<'_>, doc: &Document, ret: &Valuation) -> Result<BuyerSupply> {
        let Some(port) = ctx.port::<dyn module_sdk_ledger::ports::PurchaseTaxInvoices>() else {
            return Ok(BuyerSupply::default());
        };
        let lines = &ret.lines;
        let vat: Amount = lines.iter().map(|l| l.uah.vat).sum();
        let gross: Amount = lines.iter().map(|l| l.uah.base).sum::<Amount>() + vat;
        let Some((supply_gross, supply_vat)) = port.buyer_supply(
            ctx.reads(),
            doc,
            (ret.deal.counterparty, ret.deal.contract),
            gross,
            vat,
        )?
        else {
            return Ok(BuyerSupply::default());
        };

        let vats = by_weight(supply_vat, lines.iter().map(|l| l.uah.vat))?;
        let bases = by_weight(supply_gross - supply_vat, lines.iter().map(|l| l.uah.base))?;
        let rows: Vec<(Amount, Amount)> = bases.into_iter().zip(vats).collect();
        let min_base = match ret.receipt() {
            Some(receipt) => purchase_min_base(ctx, doc, ret, &receipt, &rows)?,
            None => min_base::ByRate::new(),
        };

        Ok(BuyerSupply {
            rows,
            min_base,
            tax: module_sdk_ledger::vat::liability::vat_tax_id(ctx.reads())?,
        })
    }

    /// The VAT of the supply, hryvnias.
    fn vat(&self) -> Amount {
        self.rows.iter().map(|(_, v)| *v).sum()
    }

    fn any(&self) -> bool {
        self.rows.iter().any(|(b, v)| !b.is_zero() || !v.is_zero())
    }

    /// `(base, VAT)` of the supply of row `i`: zero without a supply (the rows are empty then,
    /// the whole return corrects the credit).
    fn line(&self, i: usize) -> (Amount, Amount) {
        match self.rows.get(i) {
            Some(row) => *row,
            None => (Amount::ZERO, Amount::ZERO),
        }
    }
}

/// `total` split over the rows by their weights; zeroes when there is nothing to split or to split
/// by.
fn by_weight(total: Amount, weights: impl Iterator<Item = Amount>) -> Result<Vec<Amount>> {
    let weights: Vec<_> = weights.map(|w| w.decimal()).collect();
    if total.is_zero() || weights.iter().all(|w| w.is_zero()) {
        return Ok(vec![Amount::ZERO; weights.len()]);
    }
    Ok(Amount::allocate(total, &weights)?)
}

/// The liabilities of the minimum base (п. 188.1 абз. 2 ПКУ) of the buyer's supply, whose `(base,
/// VAT)` by line of the return `doc` are `rows`: the excess of the purchase price in `receipt`.
fn purchase_min_base(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    ret: &Valuation,
    receipt: &Id,
    rows: &[(Amount, Amount)],
) -> Result<min_base::ByRate> {
    let prices = purchase_prices(ctx, receipt, ret.currency)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let mut out = min_base::ByRate::new();
    for (l, (base, _)) in ret.lines.iter().zip(rows) {
        let (Some((net, qty)), false) = (prices.get(&l.item), base.is_zero()) else {
            continue;
        };
        // A row without a rate of the law bears no liabilities on the difference.
        let Some(rate) = module_sdk_ledger::vat::VatRate::parse(&l.rate) else {
            continue;
        };

        // The purchase price of the row's units is the receipt's net × the returned quantity / its
        // quantity; the supply takes the same share of it as it takes of the row's base.
        let whole = Amount::new(net.decimal() * l.qty.decimal() / qty.decimal());
        let bought = if *base == l.uah.base || l.uah.base.is_zero() {
            whole
        } else {
            Amount::new(whole.decimal() * base.decimal() / l.uah.base.decimal())
        };

        let line = min_base::MinBaseLine {
            net: *base,
            rate,
            exempt: String::new(),
        };
        if let Some((b, v)) = min_base::line_liability(&vat_rates, &line, bought) {
            min_base::add(&mut out, rate, b, v);
        }
    }
    Ok(out)
}

/// The purchase amount without VAT, in hryvnias, and the quantity of the items of a hryvnia receipt
/// (the first row of an item): the price that the minimum base of the buyer's supply is compared
/// with (п. 188.1 абз. 2 ПКУ: «ціни придбання»; the batch of the receipt is what goes back). A
/// receipt in a foreign currency gives none (unverified: the purchase price at the rate of the
/// receipt).
fn purchase_prices(
    ctx: &PostingCtx<'_>,
    receipt: &Id,
    currency: Currency,
) -> Result<std::collections::BTreeMap<Id, (Amount, Qty)>> {
    use crate::documents::purchase_receipt::model::PurchaseReceipt;
    let mut out = std::collections::BTreeMap::new();
    if !currency.is_uah() {
        return Ok(out);
    }
    let Some(d) = ctx.document_opt(receipt)? else {
        return Ok(out);
    };
    if d.doc_type != crate::documents::codes::PURCHASE_RECEIPT {
        return Ok(out);
    }
    let mode = doc_vat_mode(ctx, &d)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, d.date)?;
    let typed = doc_in::<PurchaseReceipt>(d, &Currencies::of(ctx))?;
    // The VAT of a rate is that of the goods and the services of the receipt together.
    let (goods, _) = read_doc_lines(
        &vat_rates,
        &typed.tables.goods,
        &typed.tables.services,
        mode,
        currency,
    );
    for l in goods {
        if l.qty.is_zero() {
            continue;
        }
        out.entry(l.item).or_insert((l.cur.net(), l.qty));
    }
    Ok(out)
}

/// The rate at which the goods of the receipt `receipt` came in, as its hryvnias and currency
/// amount in `settlements` (with an advance offset, the advance's rate for the part it covers, as
/// the receipt valued them). `None` if the receipt has no currency amount.
fn receipt_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    receipt: &Id,
) -> Result<Option<(Amount, Amount)>> {
    let (mut uah, mut cur) = (Amount::ZERO, Amount::ZERO);
    for m in ctx.recorder_movements(receipt)? {
        if m.register == "settlements" && m.sign > 0 && m.source == "primary" {
            uah += m.row.amount(
                module_sdk_ledger::settlements::SettlementRecord::F
                    .amount
                    .name(),
            )?;
            cur += m.row.amount(
                module_sdk_ledger::settlements::SettlementRecord::F
                    .cur_amount
                    .name(),
            )?;
        }
    }
    Ok((uah.is_positive() && cur.is_positive()).then_some((uah, cur)))
}
