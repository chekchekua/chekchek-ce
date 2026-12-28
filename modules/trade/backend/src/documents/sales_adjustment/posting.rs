//! Posting of «Коригування реалізації»: a price decrease (Dt 704 Ct 361, Dt 643 Ct 704, an
//! overpayment credited as an advance, the exchange difference of a currency debt, `settlements`
//! (−), `vat_events` (out, `RETURN`)) or an increase (Dt 361 Ct 70x, Dt 681 Ct 361 for the buyer's
//! advance it takes, Dt 70x Ct 643 for the VAT of that advance and Ct 641 for the rest,
//! `settlements` (+), `vat_events` (out, `PRICE_INCREASE`)); see the type's documentation.

use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Balance;
use module_sdk_ledger::typed::{Account, Currencies, Ref, TypedRow, doc_in};
use module_sdk_ledger::vat::{Kind643, liability};

use super::is_increase;
use super::lines::{adjustment_reason, changes};
use super::model::{
    AdjustmentGoodsRow, AdjustmentServiceRow, ChangeFields, SalesAdjustment, SalesAdjustmentHeader,
};
use crate::documents::codes::SALES_ADJUSTMENT;
use crate::documents::common::{
    Deal, DocumentValuation, Line, LoweredSupply, SettlementMove, Side, TaxedSupply, UahFigures,
    VatEvents, VatMode, assign_uah, close_buyer_advance, credited_advance, deal_balance,
    doc_vat_mode, effective_rate_of, load_deal, offset_advance_valued, return_excess_in,
    settles_at_rate, single_rate, subs_643, supply_valuation, surcharge_vat, valued, with_cur,
};
use crate::model::items::{LineAccounts, Resolver};
use module_sdk_ledger::fx::deal_rate_on;

/// The changed lines of an adjustment priced in its contract's currency and in hryvnias at the rate
/// of its date (`increase` means a price increase). An increase is a supply: the part the buyer's
/// advance covers is at the hryvnias of the advance (П(С)БО 21 п. 6), as in a sale. Posting books
/// this valuation and the form shows the same one (`common::put_uah_vat`), computed over the
/// bounded reads.
pub(crate) struct Valuation {
    deal: Deal,
    mode: VatMode,
    rate: module_sdk_ledger::kernel::FxRate,
    vat_rates: module_sdk_ledger::vat::VatRates,
    lines: Vec<Change>,
    total_cur: CurAmount,
    v: DocumentValuation,
}

impl Valuation {
    /// `(rate code, amount with VAT in hryvnias, VAT)` of every changed line.
    fn vat_lines(&self) -> Vec<(&str, Amount, Amount)> {
        self.lines
            .iter()
            .map(|c| (c.line.rate.as_str(), c.line.uah.gross(), c.line.uah.vat))
            .collect()
    }
}

pub(crate) fn valuation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    increase: bool,
) -> Result<Valuation> {
    let deal = load_deal(ctx, doc, Side::Customer, "counterparty", "contract")?;
    let mode = doc_vat_mode(ctx, doc)?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let mut lines = change_lines(ctx, doc, mode, rate.currency(), increase)?;
    let total_cur = CurAmount::sum(rate.currency(), lines.iter().map(|c| c.line.cur_total()))?;
    let v = if increase {
        supply_valuation(
            ctx,
            doc,
            (&deal, Side::Customer),
            deal_balance(ctx, doc, &deal, Side::Customer)?,
            total_cur,
            &rate,
        )?
    } else {
        DocumentValuation::at_rate(total_cur, &rate)?
    };
    {
        let mut all: Vec<&mut Line> = lines.iter_mut().map(|c| &mut c.line).collect();
        assign_uah(&vat_rates, &mut all, &v, mode)?;
    }
    Ok(Valuation {
        deal,
        mode,
        rate,
        vat_rates,
        lines,
        total_cur,
        v,
    })
}

/// The events of the changed lines, by rate (goods «Не є об'єктом оподаткування» are not in
/// the VAT return, [`Change::in_return`]).
fn change_events(lines: &[Change]) -> VatEvents {
    let mut events = VatEvents::default();
    for c in lines.iter().filter(|c| c.in_return()) {
        events.add(&c.line.rate, c.line.uah.base, c.line.uah.vat);
    }
    events
}

/// Whether the adjustment books its events: for an increase, if the organization is a VAT payer;
/// for a decrease, if it is a VAT payer whose discount lowers the liabilities (п. 192.2 ПКУ,
/// [`super::decrease_lowers_liabilities`]).
fn books_events(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    increase: bool,
) -> Result<bool> {
    Ok((increase || super::decrease_lowers_liabilities(ctx, doc)?)
        && ctx.is_vat_payer(&doc.org, doc.date)?)
}

/// The hryvnias of the adjustment its posting books ([`post`]: the debt of `settlements`, the
/// events of the change), for its form.
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    let increase = is_increase(doc)?;
    let val = valuation(ctx, doc, increase)?;
    Ok(UahFigures {
        debt: (!val.total_cur.is_zero()).then_some(val.v.total_uah),
        events: books_events(ctx, doc, increase)?.then(|| change_events(&val.lines)),
    })
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    if is_increase(doc)? {
        post_increase(ctx, doc)
    } else {
        post_decrease(ctx, doc)
    }
}

/// The posting of the adjustment `doc`: what its steps share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    val: &'a Valuation,
    sale: Id,
    res: Resolver,
    chart: Chart,
    /// The account of the buyer's debt, 361 or 362.
    receivable: Account,
    /// The account and the item of the difference of the equivalent of the price, when the
    /// adjustment is one: an expense (949) or other operating income (719), not a deduction of the
    /// revenue or revenue of the sale.
    difference: Option<(Account, (&'static str, Id))>,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(
        ctx: &'a PostingCtx<'c>,
        doc: &'a Document,
        val: &'a Valuation,
        increase: bool,
    ) -> Result<Self> {
        let sale = doc.header.read_req(SalesAdjustmentHeader::F.sale)?.id();
        // The accounts are those of the sale, so the rule of its date.
        let sold = ctx.document(&sale)?.date;
        let res = Resolver::for_posting(ctx)?.under_contract(ctx, &val.deal.contract, sold)?;
        let chart = ctx.chart()?;
        let receivable = Account::parse(
            res.trade().customer_account(val.deal.foreign_accounts()),
            &chart,
        )?;
        let difference = match (super::equivalent::is_difference(&doc.header)?, increase) {
            (false, _) => None,
            (true, true) => Some(super::equivalent::gain(ctx)?),
            (true, false) => Some(super::equivalent::loss(ctx)?),
        };
        Ok(Posting {
            ctx,
            doc,
            val,
            sale,
            res,
            chart,
            receivable,
            difference,
        })
    }

    /// The account that the change of the line `c` goes to instead of the revenue, and the
    /// analytics of its side.
    fn revenue_side(
        &self,
        c: &Change,
        revenue: impl FnOnce(&LineAccounts) -> Result<Account>,
    ) -> Result<(Account, Vec<(&'static str, Id)>)> {
        let item = c.line.item;
        let accounts = self
            .res
            .accounts(self.ctx, &item)?
            .with_revenue(c.revenue.as_ref());
        let mut subs = self.res.income_subs(&accounts, item);
        let account = match &self.difference {
            Some((account, item)) => {
                replace_sub(&mut subs, *item);
                account.clone()
            }
            None => revenue(&accounts)?,
        };
        Ok((account, subs))
    }

    /// The text of the entry of a line: `change`, or the difference of the equivalent.
    fn content(&self, change: &str) -> String {
        let what = match &self.difference {
            Some(_) => EQUIVALENT_DIFFERENCE,
            None => change,
        };
        format!("{what}, {}", self.doc.number)
    }

    /// The VAT of the changed lines, hryvnias.
    fn vat(&self) -> Amount {
        self.val.lines.iter().map(|c| c.line.uah.vat).sum()
    }

    /// A line of a decrease taken out of the revenue, and its VAT out of the liabilities if the
    /// adjustment lowers them (`lowers`).
    fn deduction(&self, set: &mut MovementSet, c: &Change, lowers: bool) -> Result<()> {
        let l = &c.line;
        // Discounts on sales revenue (70x) go to 704 «Вирахування з доходу»; revenue of other
        // current assets (712) is reduced directly (Інструкція № 291, рахунки 70, 71).
        let (reduce, subs) = self.revenue_side(c, |accounts| {
            if accounts.sales_revenue() {
                Ok(self.res.trade().sales_returns.clone())
            } else {
                Account::parse(&accounts.revenue, &self.chart)
            }
        })?;
        set.entry(with_cur(
            GlEntry::between(reduce.clone(), self.receivable.clone(), l.uah.total)
                .dr_by_kind(&self.chart, &subs)
                .cr_subs(self.val.deal.parties())
                .content(self.content("Коригування реалізації (зменшення ціни)")),
            false,
            l.cur_total(),
        ));

        if lowers {
            // The VAT of the lower price waits under «зменшення» for the registration of the
            // adjustment.
            let pending = subs_643(self.ctx, &self.val.deal, Kind643::PendingAdjustment)?;
            set.entry(
                GlEntry::between(self.res.trade().vat_liability.clone(), reduce, l.uah.vat)
                    .dr_subs(&pending)
                    .cr_by_kind(&self.chart, &subs)
                    .content(format!(
                        "Зменшення податкових зобов'язань з ПДВ за коригуванням, {}",
                        self.doc.number
                    )),
            );
        }
        Ok(())
    }

    /// The debt that a decrease settles; `vat` is the part of the liabilities it lowers.
    ///
    /// A discount on a paid supply does not by itself make the overpayment an advance: until a
    /// document refunds it or credits it to another supply, it is the seller's payable to the buyer
    /// and stays on the credit of 361. With the flag (`credit`) it is credited as an advance
    /// received (681).
    fn lower_debt(
        &self,
        set: &mut MovementSet,
        balance: Balance,
        vat: Amount,
        credit: bool,
    ) -> Result<()> {
        let deal = &self.val.deal;
        let total = valued(self.val.total_cur, self.val.v.total_uah);
        let excess = return_excess_in(balance, total)?;
        if excess.uah().is_positive() && credit {
            set.entry(with_cur(
                GlEntry::between(
                    self.receivable.clone(),
                    Account::parse(self.res.trade().advances_received(), &self.chart)?,
                    excess.uah(),
                )
                .dr_subs(deal.parties())
                .cr_subs(deal.parties())
                .content(format!(
                    "Переплату покупця після зменшення ціни зараховано в аванс, {}",
                    self.doc.number
                )),
                true,
                excess.cur(),
            ));
        }

        // The settled part of a currency debt is revalued on the date of the document (П(С)БО 21
        // п. 7–8), as a payment does; the excess becomes an advance without revaluation: the
        // movement declares it, and the calculator `fx_settlement` books the difference.
        set.movement(settles_at_rate(
            deal,
            SettlementMove::of(deal, Side::Customer)
                .sign(-1)
                .valued(total)
                .vat(vat)
                .keep_on_debt(!credit)
                .movement(),
        ));
        Ok(())
    }

    /// The liability of the overpayment credited as an advance, for a VAT payer: Дт 643 Кт 641 on
    /// the date of the crediting (п. 187.1 «а», 201.7 ПКУ), as for a return of paid goods.
    fn credited_advance(&self, set: &mut MovementSet, vat: Amount) -> Result<()> {
        let liability = credited_advance(
            self.ctx,
            self.doc,
            &self.val.deal,
            &self.val.vat_rates,
            &LoweredSupply {
                gross: self.val.v.total_uah,
                vat,
                rate: single_rate(self.val.lines.iter().map(|c| &c.line)),
            },
            format!(
                "Податкові зобов'язання з ПДВ: переплату після зменшення ціни зараховано в аванс, {}",
                self.doc.number
            ),
        )?;
        if let Some(e) = liability {
            set.entry(e);
        }
        Ok(())
    }

    /// The events `event` of the change.
    fn events(&self, set: &mut MovementSet, event: &str, credit: bool) -> Result<()> {
        change_events(&self.val.lines).emit_with(
            &self.val.vat_rates,
            set,
            &self.val.deal,
            "OUT",
            event,
            SALES_ADJUSTMENT,
            module_sdk_ledger::vat::attrs::VatEventAttrs {
                adjustment_reason: Some(adjustment_reason(self.doc)?),
                sale: Some(self.sale),
                credit_as_advance: credit.then_some(true),
                ..Default::default()
            },
        )
    }

    /// The liabilities on the excess of the purchase price over the new base and the event of a tax
    /// invoice of type 15 (п. 188.1 ПКУ).
    fn min_base(&self, set: &mut MovementSet) -> Result<()> {
        let (doc, deal) = (self.doc, &self.val.deal);
        let by_rate = super::min_base::added_min_base(
            self.ctx,
            doc,
            &self.sale,
            self.val.mode,
            &self.val.rate,
        )?;
        super::min_base::book(
            self.ctx,
            set,
            &by_rate,
            Ref::new(deal.counterparty),
            Ref::new(deal.contract),
            1,
            doc,
            Some(self.sale),
        )
    }

    /// The increase of the revenue by the lines, their VAT first closing the VAT of the buyer's
    /// advance.
    fn added_revenue(&self, set: &mut MovementSet) -> Result<()> {
        let (ctx, doc, val) = (self.ctx, self.doc, self.val);
        let tax = liability::vat_tax_id(ctx)?;
        let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
        let line_vats = val.vat_lines();
        let advance = close_buyer_advance(
            ctx,
            doc,
            &val.deal,
            &TaxedSupply {
                rates: &val.vat_rates,
                valuation: &val.v,
                lines: &line_vats,
                payer,
                increases: Some(self.sale),
            },
            set,
        )?;

        for (n, c) in val.lines.iter().enumerate() {
            let l = &c.line;
            let (revenue, subs) =
                self.revenue_side(c, |accounts| Account::parse(&accounts.revenue, &self.chart))?;
            set.entry(with_cur(
                GlEntry::between(self.receivable.clone(), revenue.clone(), l.uah.total)
                    .dr_subs(val.deal.parties())
                    .cr_by_kind(&self.chart, &subs)
                    .content(self.content("Коригування реалізації (збільшення ціни)")),
                true,
                l.cur_total(),
            ));

            let vat = GlEntry::between(revenue, self.res.trade().vat_liability.clone(), l.uah.vat)
                .dr_by_kind(&self.chart, &subs)
                .cr_subs(&advance.subs)
                .content(format!(
                    "Податкові зобов'язання з ПДВ за збільшенням ціни, {}",
                    doc.number
                ));
            for e in liability::supply(vat, advance.covered_at(n)?, tax.as_deref()) {
                set.entry(e);
            }
        }
        Ok(())
    }
}

/// The VAT of the buyer's money received after the sale and before the day of the increase `doc`, whose decreasing
/// adjustment the buyer registers.
pub(super) fn surcharge(ctx: &dyn PostingReads, doc: &Document) -> Result<Amount> {
    let val = valuation(ctx, doc, true)?;
    let lines = val.vat_lines();
    let sale = doc.header.read_req(SalesAdjustmentHeader::F.sale)?.id();
    let of = TaxedSupply {
        rates: &val.vat_rates,
        valuation: &val.v,
        lines: &lines,
        payer: true,
        increases: Some(sale),
    };
    surcharge_vat(ctx, doc, &val.deal, &of)
}

/// Posting of a decrease of the price: Dt 704 Ct 361 (362) the decrease with VAT, Dt 643 Ct 704 its
/// VAT, Dt 361 Ct 681 an overpayment credited as an advance, `settlements` (−), `vat_events` (out,
/// `RETURN`).
fn post_decrease(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let val = valuation(ctx, doc, false)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &val, false)?;
    let balance = deal_balance(ctx, doc, &val.deal, Side::Customer)?;
    // п. 192.2 ПКУ: a discount to a buyer that was not a VAT payer on the date of the sale keeps
    // the liabilities. The VAT stays in the decrease of revenue (Dt 704 Ct 361 with VAT), with no
    // Dt 643 Ct 704 and no tax adjustment.
    let lowers = super::decrease_lowers_liabilities(ctx.reads(), doc)?;
    let lowered_vat = if lowers { posting.vat() } else { Amount::ZERO };
    let credit = super::credit_as_advance(doc)?;

    for c in &val.lines {
        posting.deduction(&mut set, c, lowers)?;
    }
    posting.lower_debt(&mut set, balance, lowered_vat, credit)?;
    if books_events(ctx, doc, false)? {
        if credit {
            posting.credited_advance(&mut set, lowered_vat)?;
        }
        posting.events(&mut set, "RETURN", credit)?;
        posting.min_base(&mut set)?;
    }

    Ok(set)
}

/// Posting of an increase of the price: Dt 361 (362) Ct 70x the increase with VAT, Dt 681 Ct 361
/// the buyer's advance it takes, `settlements` (+), `vat_events` (out, `PRICE_INCREASE`). The buyer
/// may pay the difference before the document is entered (or earlier on the same day): that payment
/// is an advance with its liability Dt 643 Ct 641. The increase closes the VAT of the money of its
/// own day (Dt 70x Ct 643) and charges on 641 the VAT of the rest, as a sale does. The VAT of the
/// money of an earlier day waits for the buyer's registration of the decreasing adjustment (Dt 643
/// Ct 643), and the increase charges its own VAT in full ([`close_buyer_advance`]).
fn post_increase(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let val = valuation(ctx, doc, true)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &val, true)?;

    posting.added_revenue(&mut set)?;
    if let Some(e) = offset_advance_valued(
        Side::Customer,
        &posting.res.trade().settlements,
        &val.deal,
        val.v.offset,
        format!("Залік авансу покупця, {}", doc.number),
    ) {
        set.entry(e);
    }
    set.movement(
        SettlementMove::of(&val.deal, Side::Customer)
            .sign(1)
            .valued(val.v.valued())
            .vat(posting.vat())
            .movement(),
    );
    if books_events(ctx, doc, true)? {
        posting.events(&mut set, module_sdk_ledger::vat::PRICE_INCREASE, false)?;
    }

    Ok(set)
}

/// The text of the entries of the difference of the equivalent of the price.
const EQUIVALENT_DIFFERENCE: &str = "Різниця курсу еквівалента ціни на дату оплати";

/// Puts the item of income or expense of the difference in the place of the one of the sale.
fn replace_sub(subs: &mut Vec<(&'static str, Id)>, item: (&'static str, Id)) {
    subs.retain(|(kind, _)| *kind != item.0);
    subs.push(item);
}

/// A row of an adjustment: its item, the quantity and the price before and after, the rate.
trait ChangeRow {
    fn item(&self) -> Id;
    fn before(&self) -> (Qty, Price);
    fn after(&self) -> (Qty, Price);
    fn change(&self) -> &ChangeFields;
}

macro_rules! change_row {
    ($($ty:ty),*) => {$(
        impl ChangeRow for $ty {
            fn item(&self) -> Id {
                self.item.id()
            }
            fn before(&self) -> (Qty, Price) {
                (
                    // saturate: a line the adjustment adds had nothing before: zero quantity and price
                    self.qty_before.unwrap_or(Qty::ZERO),
                    // saturate: a line the adjustment adds had no price before: zero
                    self.price_before.unwrap_or(Price::ZERO),
                )
            }
            fn after(&self) -> (Qty, Price) {
                (self.qty, self.price)
            }
            fn change(&self) -> &ChangeFields {
                &self.change
            }
        }
    )*};
}

change_row!(AdjustmentGoodsRow, AdjustmentServiceRow);

/// A change line of an adjustment, with the table of its row.
struct Change {
    line: Line,
    /// The row is of the table «Товари» (not «Послуги»).
    goods: bool,
    /// The revenue account of a service row, as in its sale; blank: that of the policy.
    revenue: Option<Account>,
}

impl Change {
    /// Whether the change goes to the VAT return as a `vat_events` event. Goods sold where they lie
    /// outside the customs territory (a goods row «Не є об'єктом оподаткування», пп. «а» п. 185.1,
    /// пп. «а» п. 186.1 ПКУ) are not shown in the return, neither in line 5 nor in Д4 (Порядок № 21
    /// розд. V п. 3 пп. 6 does not name them; ЗІР 101.24 № 42881, № 43591). The sale itself
    /// (`sales_invoice::posting`) and its return (`customer_return::posting`) are not shown either,
    /// and a change of their price is a change of that same supply, so it is not shown. Services
    /// abroad stay in line 5.
    fn in_return(&self) -> bool {
        !(self.goods && self.line.rate == module_sdk_ledger::vat::VAT_NOT_OBJECT)
    }
}

/// The change lines of an adjustment's rows (before − after for a decrease, after − before for an
/// increase) in the sale's VAT mode and the contract currency; a row that changes nothing is no
/// line.
fn change_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    mode: VatMode,
    currency: Currency,
    increase: bool,
) -> Result<Vec<Change>> {
    let typed = doc_in::<SalesAdjustment>(doc.clone(), &Currencies::of(ctx))?;
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    // The rows of both tables: before and after are each one document (`lines::doc_changes`).
    let mut rows: Vec<(usize, Id, Qty, String)> = Vec::new();
    let (mut before, mut after) = (Vec::new(), Vec::new());
    collect_rows(
        &typed.tables.goods,
        mode,
        &mut rows,
        &mut before,
        &mut after,
    );
    // The rows of «Товари» go first.
    let goods_rows = rows.len();
    collect_rows(
        &typed.tables.services,
        mode,
        &mut rows,
        &mut before,
        &mut after,
    );
    let codes: Vec<String> = rows.iter().map(|(.., rate)| rate.clone()).collect();
    let mut lines = Vec::new();
    for (n, ((index, item, qty1, rate), (_, _, decrease))) in rows
        .into_iter()
        .zip(changes(&rates, &codes, &before, &after, mode))
        .enumerate()
    {
        let cur = if increase {
            decrease.negated()
        } else {
            decrease
        };
        if cur.total.is_zero() && cur.vat.is_zero() {
            continue;
        }
        let revenue = typed
            .tables
            .services
            .get(index)
            .filter(|_| n >= goods_rows)
            .and_then(|r| r.revenue_account.clone());
        lines.push(Change {
            line: Line::new(index, item, qty1, rate, cur, currency),
            goods: n < goods_rows,
            revenue,
        });
    }
    Ok(lines)
}

/// The rows of a table of an adjustment: index, item, quantity after and rate, with their
/// `(qty, price)` before and after.
fn collect_rows<R: ChangeRow>(
    rows: &[R],
    mode: VatMode,
    out: &mut Vec<(usize, Id, Qty, String)>,
    before: &mut Vec<(Qty, Price)>,
    after: &mut Vec<(Qty, Price)>,
) {
    for (index, row) in rows.iter().enumerate() {
        let rate = effective_rate_of(row.change().vat_rate, mode);
        let (qty1, price1) = row.after();
        out.push((index, row.item(), qty1, rate));
        before.push(row.before());
        after.push((qty1, price1));
    }
}
