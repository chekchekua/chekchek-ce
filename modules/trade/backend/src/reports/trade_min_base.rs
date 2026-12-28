//! «Продажі нижче ціни придбання (п. 188.1 ПКУ)» (`trade.min_base`): the goods sold below their
//! purchase price in the period, line by line, with the base difference and the tax liabilities on
//! it (the reason-15 tax invoice), and drill-down to the sale.
//!
//! The figures come from the calculator `trade.min_base`, which compares the purchase price with
//! the tax base of the line kept in its costing request. The purchase price is the cost written off
//! by the `inventory.costing` calculator together with the write-down to net realisable value that
//! the units carried. Lines with an exemption chosen in the row are listed with the exemption and
//! no liability, so the accountant sees every sale below cost.

use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::params::read;
use module_sdk_ledger::report::period_subtitle;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow, ReportRowValues, ReportTotals,
};

use crate::documents::codes::SALES_INVOICE;
use module_sdk_ledger::vat::min_base::{
    EXEMPT_REASONS, line_liability, line_of as sale_line, row_prices,
};

pub const MIN_BASE_REPORT: &str = "trade.min_base";

pub struct MinBaseReport;

/// The report parameters: the period and the buyer (blank for all buyers).
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct MinBaseParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Покупець")]
    pub counterparty: Option<Ref<Counterparty>>,
}

/// A row of the report: a sale (the group: its title and its totals) or a line of it below the
/// purchase price.
#[derive(ReportRow, Debug, Default, Clone)]
struct MinBaseRow {
    #[column(label = "Документ / номенклатура")]
    name: String,
    #[column(label = "Кількість")]
    qty: Option<Qty>,
    #[column(label = "База ПДВ (ціна продажу без ПДВ)")]
    base: Option<Amount>,
    #[column(label = "Ціна придбання (без уцінки)")]
    cost: Option<Amount>,
    #[column(label = "Різниця бази")]
    diff: Option<Amount>,
    #[column(label = "Ставка ПДВ")]
    rate: Option<String>,
    #[column(label = "ПЗ на різницю")]
    vat: Option<Amount>,
    #[column(label = "Виняток")]
    exempt: Option<String>,
}

/// The report totals: the base difference and its VAT (excluding exempt lines).
#[derive(ReportTotals, Debug, Default, Clone)]
#[totals(of = MinBaseRow)]
struct MinBaseTotals {
    diff: Option<Amount>,
    vat: Option<Amount>,
}

/// A turnover cell: a zero is blank.
fn flow(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

impl Report for MinBaseReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            MIN_BASE_REPORT,
            "Продажі нижче ціни придбання (п. 188.1 ПКУ)",
        )
        .params(MinBaseParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: MinBaseParams = read(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let docs = ctx.all_documents(&DocFilter {
            org: Some(org),
            types: Some(vec![SALES_INVOICE.into()]),
            from: Some(from),
            to: Some(to),
            status: Some(DocStatus::Posted),
            counterparty: p.counterparty.map(|c| c.id()),
            ascending: true,
            ..Default::default()
        })?;
        let mut result = ReportResult::new(
            "Продажі нижче ціни придбання (п. 188.1 ПКУ)",
            period_subtitle(from, to),
            MinBaseRow::columns(),
        );
        let (mut total_diff, mut total_vat) = (Amount::ZERO, Amount::ZERO);
        for doc in docs {
            let below = BelowCost::of(ctx, &doc)?;
            if below.rows.is_empty() {
                continue;
            }
            total_diff += below.diff;
            total_vat += below.vat;
            let title = ctx
                .document_title(&doc.id)?
                .unwrap_or_else(|| doc.number.clone());
            let group = MinBaseRow {
                name: title,
                diff: flow(below.diff),
                vat: flow(below.vat),
                ..MinBaseRow::default()
            };
            let mut row = drilled(ReportRow::of(0, &group).style(RowStyle::Group), &doc);
            row.children = below.rows;
            result.rows.push(row);
        }
        // The report totals keep their zeros.
        result.set_totals(&MinBaseTotals {
            diff: Some(total_diff),
            vat: Some(total_vat),
        });
        Ok(result)
    }
}

/// Makes a row lead to its document: from the amounts too, but only the name looks like a link.
fn drilled(row: ReportRow, doc: &Document) -> ReportRow {
    let f = MinBaseRow::F;
    row.drill_row(
        f.name.name(),
        &[f.diff.name(), f.vat.name()],
        &Drill::document(doc.id),
    )
}

/// The lines of a sale below the purchase price, and the totals of those with no exemption.
struct BelowCost {
    rows: Vec<ReportRow>,
    diff: Amount,
    vat: Amount,
}

impl BelowCost {
    fn of(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Self> {
        let names = ctx.names();
        let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
        let requests = ctx.recorder_costing_requests(&doc.id)?;
        let prices = row_prices(ctx, &doc.id, &requests)?;
        let mut out = BelowCost {
            rows: Vec::new(),
            diff: Amount::ZERO,
            vat: Amount::ZERO,
        };
        for r in requests {
            let Some(line) = sale_line(&r.request)? else {
                continue;
            };
            let goods = r.request.row_goods()?;
            let Some(cost) = prices.get(&goods.line).copied() else {
                continue;
            };
            let diff = cost - line.net;
            if !diff.is_positive() || !line.rate.is_taxed() {
                continue;
            }

            let vat = match line_liability(&rates, &line, cost) {
                Some((_, vat)) => vat,
                // No liability above the minimum base for the line.
                None => Amount::ZERO,
            };
            let exempt = match EXEMPT_REASONS.iter().find(|(c, _)| *c == line.exempt) {
                Some((_, label)) => (*label).to_string(),
                None => String::new(),
            };
            if exempt.is_empty() {
                out.diff += diff;
                out.vat += vat;
            }
            let row = MinBaseRow {
                name: names.get(&goods.item.to_string()),
                qty: (!goods.qty.is_zero()).then_some(goods.qty),
                base: flow(line.net),
                cost: flow(cost),
                diff: flow(diff),
                rate: Some(format!("{} %", line.rate.code())),
                vat: flow(vat),
                exempt: Some(exempt),
            };
            out.rows.push(drilled(ReportRow::of(1, &row), doc));
        }
        Ok(out)
    }
}

/// The places of the report in the menu, in order, registered with it as `Menu::place` (the
/// metadata do not place the type). The tax base of п. 188.1 ПКУ concerns a VAT payer, so in
/// «Продаж» only a payer sees the report, as with the section «ПДВ».
pub(crate) fn placements() -> [Placement; 2] {
    [
        Placement::new("sales", "reports", 40)
            .visible(Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer)),
        Placement::new("vat", "reports", 90),
    ]
}
