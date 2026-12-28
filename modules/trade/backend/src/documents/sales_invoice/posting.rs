//! Posting of a sale: the advance offset, the revenue and VAT liabilities by item kind, the costing
//! requests of the goods, `settlements`, `vat_events` and the services of the minimum base (see the
//! type's documentation).

use module_sdk_ledger::analytics::LineRef;
use module_sdk_ledger::document::SetRow;
use module_sdk_ledger::document::cost_columns::cost_line;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::ports::item_sets::parts_of;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::offset_advance_valued;
use module_sdk_ledger::typed::{Account, Currencies, Ref, TypedRow, doc_in};
use module_sdk_ledger::vat::compensated::{DocParts, UntaxedSupply};
use module_sdk_ledger::vat::{VatRate, liability};

use super::model::{SalesInvoice, SalesInvoiceHeader, SalesInvoiceTables};
use crate::documents::codes::SALES_INVOICE;
use crate::documents::common::{
    Deal, DocumentValuation, GOODS, Line, Priced, SERVICES, SettlementMove, Side, TaxedSupply,
    UahFigures, VatEvents, assign_uah, close_buyer_advance, deal_balance, doc_vat_mode, load_deal,
    priced_lines, supply_valuation, with_cur,
};
use crate::documents::model::SaleGoodsRow;
use crate::model::items::Resolver;
use crate::registers::trade_services::service_sale;
use module_sdk_ledger::fx::deal_rate_on;

/// The lines of a sale priced in its contract's currency and in hryvnias. Posting books this
/// valuation and the form shows the same one (`common::put_uah_vat`), computed over the bounded
/// reads.
pub(crate) struct Valuation {
    deal: Deal,
    vat_rates: module_sdk_ledger::vat::VatRates,
    typed: module_sdk_ledger::typed::Doc<SalesInvoice>,
    goods: Vec<Line>,
    services: Vec<Line>,
    total_cur: CurAmount,
    v: DocumentValuation,
}

pub(crate) fn valuation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Valuation> {
    let deal = load_deal(ctx, doc, Side::Customer, "counterparty", "contract")?;
    let mode = doc_vat_mode(ctx, doc)?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let vat_rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let typed = doc_in::<SalesInvoice>(doc.clone(), &Currencies::of(ctx))?;
    // Rows are read only with their contract prices; a service at 0,00 only with the mark
    // «Безоплатно» (пп. «б» пп. 14.1.13, пп. 14.1.203 ПКУ).
    let t = SalesInvoiceTables::F;
    let (mut goods, mut services) = priced_lines(
        &vat_rates,
        Priced::of(t.goods, &typed.tables.goods, mode)?,
        Priced::of_but(t.services, &typed.tables.services, mode, |r| {
            r.free_of_charge
        })?
        .rows(),
        mode,
        rate.currency(),
    );
    let total_cur = CurAmount::sum(
        rate.currency(),
        goods.iter().chain(&services).map(Line::cur_total),
    )?;
    let balance = deal_balance(ctx, doc, &deal, Side::Customer)?;
    // The part an advance received covers at its hryvnias, the rest at the rate.
    let v = supply_valuation(ctx, doc, (&deal, Side::Customer), balance, total_cur, &rate)?;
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
        total_cur,
        v,
    })
}

/// The shipment events of the lines, by rate. Goods sold where they lie outside the customs
/// territory (a goods row «Не є об'єктом оподаткування», пп. «а» п. 185.1, пп. «а» п. 186.1 ПКУ)
/// are not shown in the VAT return: they have no `NOT_OBJECT` event of line 5, Д4 and the share of
/// ст. 199 (Порядок № 21 розд. V п. 3 пп. 6 does not name them; ЗІР 101.24 № 42881, № 43591).
/// Services abroad stay.
fn supply_events(goods: &[Line], services: &[Line]) -> VatEvents {
    let mut events = VatEvents::default();
    for l in goods
        .iter()
        .filter(|l| l.rate != module_sdk_ledger::vat::VAT_NOT_OBJECT)
    {
        events.add(&l.rate, l.uah.base, l.uah.vat);
    }
    for l in services {
        events.add(&l.rate, l.uah.base, l.uah.vat);
    }
    events
}

/// The hryvnias of the sale its posting books ([`post`]: the debt of `settlements`, the events of
/// a VAT payer), for its form.
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    let val = valuation(ctx, doc)?;
    let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
    Ok(UahFigures {
        debt: (!val.total_cur.is_zero()).then_some(val.v.total_uah),
        events: payer.then(|| supply_events(&val.goods, &val.services)),
    })
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let sale = valuation(ctx, doc)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc, &sale)?;

    posting.revenue(&mut set)?;
    if let Some(e) = offset_advance_valued(
        Side::Customer,
        &posting.res.trade().settlements,
        &sale.deal,
        sale.v.offset,
        format!("Залік авансу покупця, {}", doc.number),
    ) {
        set.entry(e);
    }
    posting.goods_cost(&mut set)?;
    posting.debt(&mut set);
    if posting.payer {
        supply_events(&sale.goods, &sale.services).emit(
            &sale.vat_rates,
            &mut set,
            &sale.deal,
            "OUT",
            "SHIPMENT",
            SALES_INVOICE,
        )?;
        posting.service_sales(&mut set)?;
    }

    Ok(set)
}

/// What one costing request of the sale writes off: the item of a goods line, or a part of its set.
struct Issue<'a> {
    line: &'a Line,
    row: &'a SaleGoodsRow,
    item: Id,
    qty: Qty,
    line_no: i64,
    /// The item is a part of the set of the line.
    of_set: bool,
}

/// The posting of the sale `doc`: what its steps share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    sale: &'a Valuation,
    res: Resolver,
    chart: Chart,
    /// The account of the buyer's debt, 361 or 362.
    receivable: Account,
    /// The organization is a VAT payer on the date of the sale.
    payer: bool,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document, sale: &'a Valuation) -> Result<Self> {
        let res = Resolver::for_posting(ctx)?.under_contract(ctx, &sale.deal.contract, doc.date)?;
        let chart = ctx.chart()?;
        let receivable = Account::parse(
            res.trade().customer_account(sale.deal.foreign_accounts()),
            &chart,
        )?;
        Ok(Posting {
            ctx,
            doc,
            sale,
            res,
            chart,
            receivable,
            payer: ctx.is_vat_payer(&doc.org, doc.date)?,
        })
    }

    /// The lines of the sale with their tables: the goods, then the services.
    fn lines(&self) -> impl Iterator<Item = (&'a Line, &'static str)> + use<'a> {
        let sale = self.sale;
        sale.goods
            .iter()
            .map(|l| (l, GOODS))
            .chain(sale.services.iter().map(|l| (l, SERVICES)))
    }

    /// The revenue account that the row of the line names (a service row).
    fn own_revenue(&self, l: &Line, table: &str) -> Option<&'a Account> {
        let rows = &self.sale.typed.tables.services;
        rows.get(l.index)
            .filter(|_| table == SERVICES)
            .and_then(|r| r.revenue_account.as_ref())
    }

    /// The revenue of every line and its VAT. The VAT of the advance this sale offsets is closed
    /// against the revenue (Дт 70х Кт 643), the rest of the VAT is the liability of the shipment
    /// (Дт 70х Кт 641).
    fn revenue(&self, set: &mut MovementSet) -> Result<()> {
        let (ctx, doc, sale) = (self.ctx, self.doc, self.sale);
        let tax = liability::vat_tax_id(ctx)?;
        // The VAT of the rows with their base in UAH, the amounts of the VAT events.
        let line_vats: Vec<(&str, Amount, Amount)> = self
            .lines()
            .map(|(l, _)| (l.rate.as_str(), l.uah.gross(), l.uah.vat))
            .collect();
        let advance = close_buyer_advance(
            ctx,
            doc,
            &sale.deal,
            &TaxedSupply {
                rates: &sale.vat_rates,
                valuation: &sale.v,
                lines: &line_vats,
                payer: self.payer,
                increases: None,
            },
            set,
        )?;

        for (n, (l, table)) in self.lines().enumerate() {
            // The row's analytics block overrides the header's and goes to the row's revenue and
            // liability; a split service row goes by its parts.
            let line = LineRef::new(table, l.index);
            let what = if table == GOODS {
                "Реалізація товарів"
            } else {
                "Реалізація послуг"
            };
            let accounts = self
                .res
                .accounts(ctx, &l.item)?
                .with_revenue(self.own_revenue(l, table));
            let subs = self.res.income_subs(&accounts, l.item);
            // Revenue by the kind of the item (Інструкція 291: 701 products, 702 goods,
            // 703 services, 712 other current assets, 713 the rent under an operating lease), or the
            // account of the service row.
            let revenue = Account::parse(&accounts.revenue, &self.chart)?;

            set.entry(with_cur(
                GlEntry::between(self.receivable.clone(), revenue.clone(), l.uah.total)
                    .dr_subs(sale.deal.parties())
                    .cr_by_kind(&self.chart, &subs)
                    .from_line(line)
                    .content(format!("{what}, {}", doc.number)),
                true,
                l.cur_total(),
            ));

            let vat = GlEntry::between(revenue, self.res.trade().vat_liability.clone(), l.uah.vat)
                .dr_by_kind(&self.chart, &subs)
                .from_line(line)
                .cr_subs(&advance.subs)
                .content(format!("Податкові зобов'язання з ПДВ, {}", doc.number));
            for e in liability::supply(vat, advance.covered_at(n)?, tax.as_deref()) {
                set.entry(e);
            }
        }
        Ok(())
    }

    /// The costing requests of the goods: the inventory module values them.
    fn goods_cost(&self, set: &mut MovementSet) -> Result<()> {
        let sale = self.sale;
        if sale.goods.is_empty() {
            return Ok(());
        }

        let warehouse = self
            .doc
            .header
            .read_req(SalesInvoiceHeader::F.warehouse)?
            .id();
        let untaxed = UntaxedSupply::new(self.ctx)?;
        // The goods bought with the input VAT compensated at the purchase (п. 198.5 ПКУ, read only
        // when a row is sold untaxed) and what the rows of this sale took of them.
        let issues = self.issues()?;
        let mut compensated = DocParts::new(self.doc, issues.iter().map(|i| i.item));
        for issue in &issues {
            let (l, row) = (issue.line, issue.row);
            let mut request = self.cost_request(issue, warehouse)?;
            if self.payer {
                // The base of a set is compared with the price of all its parts: its first request
                // carries the mark of the row.
                if issue.line_no == l.line_no() {
                    request = min_base_attrs(request, l, row);
                }
                request =
                    self.compensating_attrs(request, issue, warehouse, &untaxed, &mut compensated)?;
            }
            set.cost(request);
        }
        Ok(())
    }

    /// What leaves the stock by the goods lines: the item of a line, or the parts of a set sold by
    /// its parts.
    fn issues(&self) -> Result<Vec<Issue<'a>>> {
        let sale = self.sale;
        let lines = sale.goods.len();
        let mut out = Vec::with_capacity(lines);
        for (i, (line, row)) in sale.goods.iter().zip(&sale.typed.tables.goods).enumerate() {
            let parts = parts_of(self.ctx.reads(), Ref::new(line.item))?;
            if parts.is_empty() {
                out.push(Issue {
                    line,
                    row,
                    item: line.item,
                    qty: line.qty,
                    line_no: line.line_no(),
                    of_set: false,
                });
            }
            for (p, part) in parts.iter().enumerate() {
                out.push(Issue {
                    line,
                    row,
                    item: part.item.id(),
                    qty: Qty::new(line.qty.decimal() * part.qty.decimal()),
                    line_no: cost_line(lines, i, p)?,
                    of_set: true,
                });
            }
        }
        Ok(out)
    }

    /// The request for the cost of an issue. Cost of sales by the kind of the item sold: 902 goods,
    /// 901 products, 943 materials (Інструкція 291). The parts of a set are the cost of the set,
    /// the material among them too: one item is sold, and its revenue is on 702 (НП(С)БО 9 п. 9).
    fn cost_request(&self, issue: &Issue<'_>, warehouse: Id) -> Result<CostingRequest> {
        let l = issue.line;
        let accounts = self.res.accounts(self.ctx, &l.item)?;
        let stock = match &self.res.accounts(self.ctx, &issue.item)?.stock {
            Some(code) => Account::parse(code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };
        let request = CostingRequest::of_stock(
            Ref::new(warehouse),
            Ref::new(issue.item),
            issue.qty,
            Account::parse(&accounts.cost, &self.chart)?,
        )
        .dr_by_kind(&self.chart, self.res.subs(l.item))
        .from_line(LineRef::new(GOODS, l.index))
        .cr(stock)
        .content(format!(
            "Собівартість реалізованих товарів, {}",
            self.doc.number
        ))
        .line(issue.line_no);
        Ok(if issue.of_set {
            request.with(&SetRow {
                item: l.item,
                qty: l.qty,
                line: l.line_no(),
            })
        } else {
            request
        })
    }

    /// The mark of the compensating liabilities. Goods sold exempt («б» п. 198.5 ПКУ) or where they
    /// are not an object of VAT («а») bring them on the cost written off (п. 189.1 ПКУ), at the
    /// rate on the item card (an item exempt by its card was bought without a credit: no
    /// liabilities), booked Dt 949 Ct 641 by the core's conditional supply.
    fn compensating_attrs(
        &self,
        request: CostingRequest,
        issue: &Issue<'_>,
        warehouse: Id,
        untaxed: &UntaxedSupply,
        compensated: &mut DocParts<'_>,
    ) -> Result<CostingRequest> {
        let mark = untaxed.mark(
            self.ctx,
            self.doc.date,
            VatRate::parse(&issue.line.rate),
            Some(Ref::new(self.sale.deal.contract)),
            Ref::new(issue.line.item),
            Ref::new(issue.item),
        )?;
        let Some(mark) = mark else {
            return Ok(request);
        };
        Ok(request.with(&compensated.mark_at(
            self.ctx,
            Some(Ref::new(warehouse)),
            Ref::new(issue.item),
            issue.qty,
            mark,
        )?))
    }

    /// The debt of the buyer in `settlements`.
    fn debt(&self, set: &mut MovementSet) {
        let v = &self.sale.v;
        if v.total_uah.is_zero() && self.sale.total_cur.is_zero() {
            return;
        }
        let vat = self.lines().map(|(l, _)| l.uah.vat).sum();
        set.movement(
            SettlementMove::of(&self.sale.deal, Side::Customer)
                .sign(1)
                .valued(v.valued())
                .vat(vat)
                .movement(),
        );
    }

    /// The services sold, for the minimum base. п. 188.1 ПКУ: the base of a service is not lower
    /// than its purchase price; the calculator `trade.min_base` compares the lines with the
    /// purchases of the service.
    fn service_sales(&self, set: &mut MovementSet) -> Result<()> {
        for (l, row) in self
            .sale
            .services
            .iter()
            .zip(&self.sale.typed.tables.services)
        {
            // The liabilities of a free service that promotes sales go to 93.
            let purpose = match (row.free_of_charge, row.free_purpose) {
                (true, Some(p)) => Some(p),
                (false, _) => None,
                // The invariants refuse a free service without its purpose.
                (true, None) => {
                    let err = SalesInvoiceTables::F.services.row_error(
                        l.index,
                        crate::documents::model::SaleServiceRow::F.free_purpose,
                        "оберіть призначення безоплатної послуги",
                    );
                    return Err(Error::field(err.field, err.message));
                }
            };
            set.movement(service_sale(
                Ref::new(l.item),
                l.qty,
                l.uah.base,
                VatRate::parse(&l.rate),
                exemption(&row.min_base_exempt),
                purpose,
                row.purchase_act.as_ref().map(|act| act.id()),
            ));
        }
        Ok(())
    }
}

/// Passes `trade.min_base` the data of the minimum-base check (п. 188.1 ПКУ): the row's VAT base in
/// UAH. A line without a statutory rate has no base to compare.
fn min_base_attrs(request: CostingRequest, l: &Line, row: &SaleGoodsRow) -> CostingRequest {
    match VatRate::parse(&l.rate) {
        Some(rate) => request.with(&module_sdk_ledger::vat::min_base::attrs(
            l.uah.base,
            rate,
            exemption(&row.min_base_exempt),
        )),
        None => request,
    }
}

/// The code by which a row is exempt from the minimum base (п. 188.1 ПКУ); the empty one means it
/// is not.
fn exemption(code: &Option<String>) -> &str {
    match code {
        Some(code) => code,
        None => "",
    }
}
