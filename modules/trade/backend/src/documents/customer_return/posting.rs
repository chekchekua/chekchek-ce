//! Posting of a return from a buyer: the deduction from revenue and the VAT correction by the kind
//! of item; the goods received at cost (at the sale's cost through a costing request, otherwise the
//! entered or average cost); the overpayment as an advance; the exchange difference of a currency
//! debt; `settlements`, `vat_events` and the reversal of the minimum base (see the documentation of
//! the type).

use std::collections::BTreeMap;

use module_sdk_ledger::analytics::resolve::slots_of;
use module_sdk_ledger::document::SetRow;
use module_sdk_ledger::document::cost_columns::cost_line;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Balance;
use module_sdk_ledger::stock::{CR_SUB, RETURN_OF, stock_moment};
use module_sdk_ledger::typed::{Account, Currencies, Ref, TypedRow, doc_in};
use module_sdk_ledger::vat::{Kind643, liability};

use super::CustomerReturnType;
use super::min_base::{book, returned_min_base};
use super::model::{
    CustomerReturn, CustomerReturnGoodsRow, CustomerReturnHeader, CustomerReturnTables,
};
use crate::documents::codes::CUSTOMER_RETURN;
use crate::documents::common::{
    Deal, DocumentValuation, Line, LoweredSupply, Priced, SettlementMove, Side, UahFigures,
    VatEvents, assign_uah, credited_advance, credited_notice, deal_balance, doc_vat_mode,
    load_deal, priced_read_lines, return_excess_in, row_label, settles_at_rate, single_rate,
    subs_643, valued, with_cur,
};
use crate::documents::sales_invoice::costs::{SaleCosts, SoldSet, costs_for_return};
use crate::model::items::Resolver;
use module_sdk_ledger::fx::deal_rate_on;

/// The lines of a return from a buyer, priced in the currency of its contract and in hryvnias at
/// the rate of its date: the single valuation that its posting books and its form shows
/// (`common::put_uah_vat`), computed over bounded reads.
pub(crate) struct Valuation {
    deal: Deal,
    vat_rates: module_sdk_ledger::vat::VatRates,
    typed: module_sdk_ledger::typed::Doc<CustomerReturn>,
    lines: Vec<Line>,
    total_cur: CurAmount,
    total_uah: Amount,
}

pub(crate) fn valuation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Valuation> {
    let deal = load_deal(ctx, doc, Side::Customer, "counterparty", "contract")?;
    let mode = doc_vat_mode(ctx, doc)?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let typed = doc_in::<CustomerReturn>(doc.clone(), &Currencies::of(ctx))?;
    // The rows are read only with their contract prices.
    let mut lines = priced_read_lines(
        &vat_rates,
        Priced::of(CustomerReturnTables::F.goods, &typed.tables.goods, mode)?,
        mode,
        rate.currency(),
    );
    let total_cur = CurAmount::sum(rate.currency(), lines.iter().map(Line::cur_total))?;
    let v = DocumentValuation::at_rate(total_cur, &rate)?;
    {
        let mut all: Vec<&mut Line> = lines.iter_mut().collect();
        assign_uah(&vat_rates, &mut all, &v, mode)?;
    }
    Ok(Valuation {
        deal,
        vat_rates,
        typed,
        lines,
        total_cur,
        total_uah: v.total_uah,
    })
}

/// The events for the returned lines, by rate. Goods sold where they lie outside the customs
/// territory («Не є об'єктом оподаткування») were not in the VAT return, and neither is their
/// return.
fn return_events(lines: &[Line]) -> VatEvents {
    let mut events = VatEvents::default();
    for l in lines
        .iter()
        .filter(|l| l.rate != module_sdk_ledger::vat::VAT_NOT_OBJECT)
    {
        events.add(&l.rate, l.uah.base, l.uah.vat);
    }
    events
}

/// The hryvnias of the return its posting books ([`post`]: the debt of `settlements`, the events
/// of a VAT payer), for its form.
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    let val = valuation(ctx, doc)?;
    let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
    Ok(UahFigures {
        debt: (!val.total_cur.is_zero()).then_some(val.total_uah),
        events: payer.then(|| return_events(&val.lines)),
    })
}

/// The part of a return in a foreign currency over the debt of the buyer, in that currency: the
/// posting books it as an advance ([`Posting::debt`]). `None` without one and in hryvnias.
pub(super) fn overpayment(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<CurAmount>> {
    let ret = valuation(ctx, doc)?;
    let balance = deal_balance(ctx, doc, &ret.deal, Side::Customer)?;
    let excess = return_excess_in(balance, valued(ret.total_cur, ret.total_uah))?;
    let advance = excess.cur();
    Ok((excess.uah().is_positive() && !advance.currency().is_uah()).then_some(advance))
}

/// The notice of a return whose money is credited without an invoice ([`credited_notice`]).
pub(super) fn credited_without_invoice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    credited_notice(ctx, doc, Side::Customer, || {
        let ret = valuation(ctx, doc)?;
        Ok((ret.deal, valued(ret.total_cur, ret.total_uah)))
    })
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let ret = valuation(ctx, doc)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &ret)?;

    for (l, row) in ret.lines.iter().zip(&ret.typed.tables.goods) {
        posting.revenue_deduction(&mut set, l)?;
        posting.goods_received(&mut set, l, row)?;
    }
    posting.debt(&mut set)?;
    if ctx.is_vat_payer(&doc.org, doc.date)? {
        posting.vat(&mut set)?;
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
    /// The sale the goods come back from.
    sale: Option<Id>,
    /// The cost of the items in that sale and the sets it sold by their parts.
    costs: SaleCosts,
    /// The debt of the buyer just before the return.
    balance: Balance,
    /// The account of the buyer's debt, 361 or 362.
    receivable: Account,
    /// The analytics of 643 for the VAT that waits for the registration of the adjustment, as
    /// «зменшення».
    pending643: [String; 3],
    /// The part of the return that decreases the first event (п. 192.1 ПКУ).
    decrease: Amount,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document, ret: &'a Valuation) -> Result<Self> {
        let deal = &ret.deal;
        let res = Resolver::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let warehouse = doc.header.read_req(CustomerReturnHeader::F.warehouse)?.id();
        let sale = CustomerReturnType::sale(ctx, doc)?.map(|d| d.id);
        let costs = match &sale {
            Some(id) => costs_for_return(ctx, &ctx.document(id)?, stock_moment(doc))?,
            None => SaleCosts::default(),
        };
        let balance = deal_balance(ctx, doc, deal, Side::Customer)?;
        let receivable = Account::parse(
            res.trade().customer_account(deal.foreign_accounts()),
            &chart,
        )?;
        let pending643 = subs_643(ctx, deal, Kind643::PendingAdjustment)?;
        let counterparty = Ref::new(deal.counterparty);
        let decrease = liability::return_decrease(
            ctx,
            &doc.org,
            (
                &deal.counterparty,
                &deal.contract,
                module_sdk_ledger::settlements::invoice_key(ctx, doc, counterparty)?,
            ),
            module_sdk_ledger::settlements::credited_to(ctx, doc, Side::Customer, counterparty)?,
            MomentBound::Before(doc.moment()),
            ret.total_uah,
            doc.date,
        )?;
        Ok(Posting {
            ctx,
            doc,
            ret,
            res,
            chart,
            warehouse,
            sale,
            costs,
            balance,
            receivable,
            pending643,
            decrease,
        })
    }

    /// The line taken out of the revenue, and its VAT out of the liabilities.
    fn revenue_deduction(&self, set: &mut MovementSet, l: &Line) -> Result<()> {
        let accounts = self.res.accounts(self.ctx, &l.item)?;
        let subs = self.res.subs(l.item);
        // Returns of sales revenue (70x) go to 704 «Вирахування з доходу»; returns of other
        // current assets reverse 712 directly (Інструкція 291, рахунки 70, 71).
        let returns = if accounts.sales_revenue() {
            self.res.trade().sales_returns.clone()
        } else {
            Account::parse(&accounts.revenue, &self.chart)?
        };

        set.entry(with_cur(
            GlEntry::between(returns.clone(), self.receivable.clone(), l.uah.total)
                .dr_by_kind(&self.chart, &subs)
                .cr_subs(self.ret.deal.parties())
                .content(format!(
                    "Повернення товарів від покупця, {}",
                    self.doc.number
                )),
            false,
            l.cur_total(),
        ));

        for (vat, kind) in self.vat_by_balance(l.uah.vat)? {
            set.entry(
                GlEntry::between(self.res.trade().vat_liability.clone(), returns.clone(), vat)
                    .dr_subs(&kind)
                    .cr_by_kind(&self.chart, &subs)
                    .content(format!(
                        "Коригування ПДВ при поверненні, {}",
                        self.doc.number
                    )),
            );
        }
        Ok(())
    }

    /// The VAT of a line by the balances of 643 it goes to. The part of the return that decreases
    /// the first event (п. 192.1 ПКУ) waits for the adjustment. The rest (a buyer who is not a VAT
    /// payer keeps the payment until its refund, п. 192.2 ПКУ) stays the VAT of the advance that
    /// the payment now is, until the refund moves it. A line without VAT keeps its zero entry.
    fn vat_by_balance(&self, vat: Amount) -> Result<Vec<(Amount, [String; 3])>> {
        let pending = if self.decrease >= self.ret.total_uah {
            vat
        } else {
            liability::share(vat, self.decrease, self.ret.total_uah)
        };
        let rest = vat - pending;

        let mut out = Vec::new();
        if !pending.is_zero() || rest.is_zero() {
            out.push((pending, self.pending643.clone()));
        }
        if !rest.is_zero() {
            out.push((rest, subs_643(self.ctx, &self.ret.deal, Kind643::Advance)?));
        }
        Ok(out)
    }

    /// The goods of a line back in stock, at the cost of the sale or at the one the row, the sale
    /// or the stock gives now.
    fn goods_received(
        &self,
        set: &mut MovementSet,
        l: &Line,
        row: &CustomerReturnGoodsRow,
    ) -> Result<()> {
        let accounts = self.res.accounts(self.ctx, &l.item)?;
        let subs = self.res.subs(l.item);
        let stock = match &accounts.stock {
            Some(code) => Account::parse(code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };
        let cost_account = Account::parse(&accounts.cost, &self.chart)?;
        let content = format!("Оприбуткування повернених товарів, {}", self.doc.number);

        if let Some((sale, sold)) = self.sale.zip(self.costs.set(l.item)) {
            return self.set_received(set, l, (sale, sold), &cost_account);
        }

        if let Some(sale) = valued_by_sale(l, row, &self.sale, &self.costs.items) {
            // The goods come back at the share of the cost the sale has when the calculator
            // values it, so a back-dated change of the sale's cost reaches the return
            // (П(С)БО 9 п. 16; mod-inventory `attrs.returnOf`).
            let cost_subs = slots_of(&self.chart, &accounts.cost, &subs);
            set.cost(
                CostingRequest::of_stock(Ref::new(self.warehouse), Ref::new(l.item), l.qty, stock)
                    .cr(cost_account)
                    .content(content)
                    .attr_value(RETURN_OF, json!(sale))
                    .attr_value(CR_SUB, json!(cost_subs))
                    .line(l.line_no()),
            );
            return Ok(());
        }

        let cost = return_cost(self.ctx, l, row, &self.warehouse, &self.costs.items)?;
        set.entry(
            GlEntry::between(stock, cost_account, cost)
                .dr_by_kind(
                    &self.chart,
                    [("item", l.item), ("warehouse", self.warehouse)],
                )
                .dr_qty(l.qty)
                .cr_by_kind(&self.chart, &subs)
                .content(content),
        );
        set.movement(
            RegMovement::receipt("stock")
                .dim("warehouse", self.warehouse)
                .dim("item", l.item)
                .dim("batch", self.doc.id)
                .qty("qty", l.qty)
                .amount("amount", cost)
                .line(l.line_no()),
        );
        Ok(())
    }

    /// The parts of a returned set back in stock, each at its share of the cost of the sale: the
    /// composition is the one the sale wrote off, whatever the card says now.
    fn set_received(
        &self,
        set: &mut MovementSet,
        l: &Line,
        (sale, sold): (Id, &SoldSet),
        cost_account: &Account,
    ) -> Result<()> {
        let subs = self.res.subs(l.item);
        let cost_subs = slots_of(&self.chart, cost_account.code(), &subs);
        for (p, (item, qty)) in sold.parts_of(l.qty).into_iter().enumerate() {
            let stock = match &self.res.accounts(self.ctx, &item)?.stock {
                Some(code) => Account::parse(code, &self.chart)?,
                None => self.res.trade().goods_stock.clone(),
            };
            set.cost(
                CostingRequest::of_stock(Ref::new(self.warehouse), Ref::new(item), qty, stock)
                    .cr(cost_account.clone())
                    .content(format!(
                        "Оприбуткування складових набору, {}",
                        self.doc.number
                    ))
                    .attr_value(RETURN_OF, json!(sale))
                    .attr_value(CR_SUB, json!(cost_subs))
                    .with(&SetRow {
                        item: l.item,
                        qty: l.qty,
                        line: l.line_no(),
                    })
                    .line(cost_line(self.ret.lines.len(), l.index, p)?),
            );
        }
        Ok(())
    }

    /// The debt of the buyer that the return settles, and the overpayment as an advance.
    fn debt(&self, set: &mut MovementSet) -> Result<()> {
        let deal = &self.ret.deal;
        let total = valued(self.ret.total_cur, self.ret.total_uah);
        let excess = return_excess_in(self.balance, total)?;
        if excess.uah().is_positive() {
            set.entry(with_cur(
                GlEntry::between(
                    self.receivable.clone(),
                    Account::parse(self.res.trade().advances_received(), &self.chart)?,
                    excess.uah(),
                )
                .dr_subs(deal.parties())
                .cr_subs(deal.parties())
                .content(format!(
                    "Переплата покупця після повернення віднесена на аванси, {}",
                    self.doc.number
                )),
                true,
                excess.cur(),
            ));
        }

        // The settled part of a currency debt is recalculated on the date of the document (П(С)БО
        // 21 п. 7–8), as a payment does; the excess becomes an advance without recalculation. The
        // movement declares this, and the calculator `fx_settlement` books the difference.
        set.movement(settles_at_rate(
            deal,
            SettlementMove::of(deal, Side::Customer)
                .sign(-1)
                .valued(total)
                .vat(self.vat_total())
                .movement(),
        ));
        Ok(())
    }

    /// The liability of the money credited as an advance, the events of the return and the reversal
    /// of the minimum base.
    fn vat(&self, set: &mut MovementSet) -> Result<()> {
        let (ctx, doc, ret) = (self.ctx, self.doc, self.ret);
        let credit = credit_as_advance(doc)?;
        if credit {
            // The adjustment of the return itself waits for the buyer's registration (Дт 643
            // Кт 704 of the lines, п. 192.1 ПКУ).
            let liability = credited_advance(
                ctx,
                doc,
                &ret.deal,
                &ret.vat_rates,
                &LoweredSupply {
                    gross: ret.total_uah,
                    vat: self.vat_total(),
                    rate: single_rate(&ret.lines),
                },
                format!(
                    "Податкові зобов'язання з ПДВ: оплату повернутого товару зараховано в аванс, {}",
                    doc.number
                ),
            )?;
            if let Some(e) = liability {
                set.entry(e);
            }
        }

        return_events(&ret.lines).emit_with(
            &ret.vat_rates,
            set,
            &ret.deal,
            "OUT",
            "RETURN",
            CUSTOMER_RETURN,
            credit_attrs(credit),
        )?;

        // Reverses the returned goods' share of the minimum base (п. 188.1, 192.1 ПКУ; the policy
        // cannot switch the minimum base off).
        if let Some(sale) = self.sale {
            let by_rate = returned_min_base(ctx, &sale, &ret.lines)?;
            book(
                ctx,
                set,
                &by_rate,
                Ref::new(ret.deal.counterparty),
                Ref::new(ret.deal.contract),
                -1,
                doc,
                Some(sale),
            )?;
        }
        Ok(())
    }

    /// The VAT of the returned goods, hryvnias.
    fn vat_total(&self) -> Amount {
        self.ret.lines.iter().map(|l| l.uah.vat).sum()
    }
}

/// The sale by which a returned line is valued, when the row has no entered cost and the sale has
/// written the item off at cost. Such a line is received through a costing request at its share of
/// the sale's cost, which the calculator keeps up to date; other lines are valued once by
/// [`return_cost`].
fn valued_by_sale(
    line: &Line,
    row: &CustomerReturnGoodsRow,
    sale: &Option<Id>,
    sale_costs: &BTreeMap<Id, (Qty, Amount)>,
) -> Option<Id> {
    if row.cost.is_some() {
        return None;
    }
    sale.filter(|_| {
        sale_costs
            .get(&line.item)
            .is_some_and(|(qty, _)| qty.is_positive())
    })
}

/// Cost of returned goods: the entered row cost, else the unit cost of the original sale, else
/// the current average cost on the warehouse.
fn return_cost(
    ctx: &PostingCtx<'_>,
    line: &Line,
    row: &CustomerReturnGoodsRow,
    warehouse: &Id,
    sale_costs: &BTreeMap<Id, (Qty, Amount)>,
) -> Result<Amount> {
    if let Some(cost) = row.cost {
        return Ok(cost);
    }
    if let Some((qty, amount)) = sale_costs.get(&line.item)
        && qty.is_positive()
    {
        return Ok(line.qty.share_of(*qty, *amount));
    }
    let stock = ctx.balance_total(
        "stock",
        &DimFilter::new()
            .eq("warehouse", warehouse)
            .eq("item", line.item),
    )?;
    let (qty, amount) = (
        stock.qty(
            module_sdk_ledger::stock::register::StockRecord::F
                .qty
                .name(),
        )?,
        stock.amount(
            module_sdk_ledger::stock::register::StockRecord::F
                .amount
                .name(),
        )?,
    );
    if qty.is_positive() && !amount.is_negative() {
        return Ok(line.qty.share_of(qty, amount));
    }
    Err(Error::field(
        format!("goods[{}].cost", line.index),
        format!(
            "{}: не вдалося визначити собівартість «{}» — немає собівартості реалізації і залишку на складі. Вкажіть собівартість у рядку.",
            row_label("Товари", line.index),
            ctx.repr(&line.item.to_string())?
        ),
    ))
}

/// Whether the money paid for the returned goods is credited as the payment of the supplies to
/// come (the header field `creditAsAdvance`, [`engine::vat::cover::CREDIT_AS_ADVANCE`]).
pub(crate) fn credit_as_advance(doc: &Document) -> Result<bool> {
    doc.header.read_or_default(
        crate::documents::customer_return::CustomerReturnHeader::F.credit_as_advance,
    )
}

/// The attributes of the `RETURN` events of a return whose money is credited as an advance.
pub(crate) fn credit_attrs(credit: bool) -> module_sdk_ledger::vat::attrs::VatEventAttrs {
    module_sdk_ledger::vat::attrs::VatEventAttrs {
        credit_as_advance: credit.then_some(true),
        ..Default::default()
    }
}
