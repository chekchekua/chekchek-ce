//! «Товарний звіт» `retail.goods_report`: the opening balance of a store at sale prices, the
//! receipts and issues by document, the closing balance (a primary document of the store's own
//! form, ст. 9 Закону № 996-XIV; Положення № 88).

/// Print forms of the report.
pub mod print {
    pub mod retail_goods_report_form;
}

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::typed::{DocFields, FieldSet, Kind, RegisterRecord, ReportParams};

use super::{OneStorePeriodParams, account_card, sub};
use crate::documents::retail_sales_report::{RetailSalesReport, ZReportHeader};
use crate::documents::retail_transfer_in::{RetailTransferIn, TransferInHeader};
use crate::documents::retail_transfer_out::{RetailTransferOut, TransferOutHeader};
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::model::scope::Scope;
use crate::queries::markup::{markup_on_hand, stock_value};
use crate::registers::RetailStockRecord;

/// Code of «Товарний звіт».
pub const GOODS_REPORT: &str = "retail.goods_report";

/// Registers the report and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(GoodsReport)
        .place("retail", 10)
        .print(print::retail_goods_report_form::GoodsReportForm);
}

/// «Товарний звіт».
pub struct GoodsReport;

pub(super) const DATE: ColumnKey<Date> = ColumnKey::flow("date");
pub(super) const DOCUMENT: ColumnKey<String> = ColumnKey::flow("document");
pub(super) const PARTNER: ColumnKey<String> = ColumnKey::flow("partner");
pub(super) const AMOUNT: ColumnKey<Amount> = ColumnKey::flow("amount");
/// The balance of a «Залишок» row: shown even when zero.
const AMOUNT_STATE: ColumnKey<Amount> = ColumnKey::state("amount");
pub(super) const MARKUP: ColumnKey<Amount> = ColumnKey::flow("markup");
const MARKUP_STATE: ColumnKey<Amount> = ColumnKey::state("markup");

/// The totals of the report (read by its print form).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub(super) struct GoodsReportTotals {
    #[field(no_meta)]
    pub opening: Option<Amount>,
    #[field(no_meta)]
    pub receipts: Option<Amount>,
    #[field(no_meta)]
    pub issues: Option<Amount>,
    #[field(no_meta)]
    pub closing: Option<Amount>,
    #[field(no_meta)]
    pub closing_markup: Option<Amount>,
    #[field(no_meta)]
    pub closing_cost: Option<Amount>,
}

/// What a document moving goods of a store is, for the goods report.
fn partner_text(ctx: &ReadCtx<'_>, doc: &Document) -> Result<String> {
    let r = |id: Option<Id>| -> Result<String> {
        Ok(match id {
            Some(i) => ctx.repr(&i.to_string())?,
            None => String::new(),
        })
    };
    Ok(match doc.doc_type.as_str() {
        RetailTransferIn::CODE => {
            let h = TransferInHeader::read_draft(&doc.header).strict()?;
            format!("зі складу {}", r(h.warehouse_from.map(|w| w.id()))?)
        }
        RetailTransferOut::CODE => {
            let h = TransferOutHeader::read_draft(&doc.header).strict()?;
            format!("на {}", r(h.warehouse_to.map(|w| w.id()))?)
        }
        RetailSalesReport::CODE => {
            let h = ZReportHeader::read_draft(&doc.header).strict()?;
            format!(
                "ПРРО {}, Z № {}",
                // saturate: a Z-report without the fiscal numbers shows them blank
                h.prro_fiscal_number.unwrap_or_default(),
                // saturate: a Z-report without the fiscal numbers shows them blank
                h.z_fiscal_number.unwrap_or_default()
            )
        }
        // A document of another module (a supplier's receipt straight into the store): its deal
        // party by the role.
        _ => r(module_sdk_ledger::document::party::deal_party_id(
            ctx.app(),
            doc,
        )?)?,
    })
}

/// The account cards that the balances open.
struct Cards {
    card282: Drill,
    card285: Drill,
}

/// The goods of the store at a moment. The «у т. ч. торгова націнка» is the markup of the goods on
/// hand: inside an unclosed month the 285 balance still holds the markup of the goods sold.
struct Balance {
    sale: Amount,
    markup: Amount,
}

impl Balance {
    fn row(&self, title: &str, cards: &Cards) -> ReportRow {
        ReportRow::new(0)
            .style(RowStyle::Total)
            .put(&DOCUMENT, &title.to_string())
            // A balance row: its amounts are shown at zero too.
            .put(&AMOUNT_STATE, &self.sale)
            .put(&MARKUP_STATE, &self.markup)
            .drill(AMOUNT.key(), cards.card282.clone())
            .drill(MARKUP.key(), cards.card285.clone())
    }
}

/// The documents of the period that move the goods one way.
#[derive(Default)]
struct Turnover {
    documents: Vec<ReportRow>,
    total: Amount,
}

impl Turnover {
    fn row(self, title: &str) -> ReportRow {
        let group = ReportRow::new(0)
            .style(RowStyle::Group)
            .put(&DOCUMENT, &title.to_string())
            .put(&AMOUNT, &self.total);
        self.documents.into_iter().fold(group, ReportRow::child)
    }
}

/// The receipts and the issues of the period by documents.
fn turnovers(
    ctx: &ReadCtx<'_>,
    org: &Id,
    store: &Store,
    start: MomentBound,
    end: MomentBound,
) -> Result<[Turnover; 2]> {
    let movements = ctx.movements(
        &MovementQuery::new(RetailStockRecord::CODE, *org)
            .filter(DimFilter::new().dim(RetailStockRecord::F.warehouse, &store.warehouse))
            .after(start)
            .through(end),
    )?;
    let mut by_document: BTreeMap<(Moment, Id, i8), Amount> = BTreeMap::new();
    for movement in movements {
        let sale = RetailStockRecord::from_reg_row(&movement.row)?.sale;
        *by_document
            .entry((movement.moment, movement.recorder_id, movement.sign))
            .or_default() += sale;
    }

    let mut receipts = Turnover::default();
    let mut issues = Turnover::default();
    for ((moment, recorder, sign), amount) in by_document {
        let received = sign > 0;
        let (title, partner) = match ctx.document_opt(&recorder)? {
            Some(doc) => {
                let title = ctx.document_title(&doc.id)?;
                let partner = partner_text(ctx, &doc)?;
                (
                    title.unwrap_or_else(|| doc.number.clone()),
                    if received && doc.doc_type == RetailSalesReport::CODE {
                        format!("повернення покупців, {partner}")
                    } else {
                        partner
                    },
                )
            }
            None => (recorder.to_string(), String::new()),
        };
        let turnover = if received { &mut receipts } else { &mut issues };
        turnover.total += amount;
        turnover.documents.push(
            ReportRow::new(1)
                .put(&DATE, &moment.date)
                .put(&DOCUMENT, &title)
                .put(&PARTNER, &partner)
                .put(&AMOUNT, &amount)
                .drill_row(DOCUMENT.key(), &[AMOUNT.key()], &Drill::document(recorder)),
        );
    }
    Ok([receipts, issues])
}

impl Report for GoodsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(GOODS_REPORT, "Товарний звіт").params(OneStorePeriodParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = OneStorePeriodParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let store_field = OneStorePeriodParams::F.store.name();
        let store = Store::load(ctx, &org, &p.store, store_field)?;
        let scope = Scope::store(store.warehouse);
        let start = MomentBound::start_of_day(from);
        let end = MomentBound::end_of_day(to);
        let mut r = ReportResult::new(
            "Товарний звіт",
            format!("{} — {}", store.name, period_subtitle(from, to)),
            vec![
                DATE.column("Дата"),
                DOCUMENT.column("Документ"),
                PARTNER.column("Від кого / кому"),
                AMOUNT.column("Сума в цінах продажу"),
                MARKUP.column("У т. ч. торгова націнка"),
            ],
        );
        let card282 = account_card(
            &org,
            from,
            to,
            acc::GOODS_IN_RETAIL.code(),
            sub(2, &store.warehouse),
        );
        let card285 = account_card(
            &org,
            from,
            to,
            acc::TRADE_MARKUP.code(),
            sub(1, &store.warehouse),
        );
        let cards = Cards { card282, card285 };
        let rounding = RetailPolicy::for_org(ctx, &org, to)?.avg_percent_rounding;
        let opening = Balance {
            sale: stock_value(ctx, &org, &scope, start)?,
            markup: markup_on_hand(
                ctx,
                &org,
                &scope,
                module_sdk_ledger::kernel::dates::prev_day(from),
                start,
                rounding,
            )?,
        };
        r.rows.push(opening.row("Залишок на початок", &cards));

        let [receipts, issues] = turnovers(ctx, &org, &store, start, end)?;
        let received = receipts.total;
        let issued = issues.total;
        r.rows.push(receipts.row("Надходження"));
        r.rows.push(
            ReportRow::new(0)
                .style(RowStyle::Total)
                .put(&DOCUMENT, &"Разом із залишком".to_string())
                .put(&AMOUNT, &(opening.sale + received)),
        );
        r.rows.push(issues.row("Вибуття"));

        let closing = Balance {
            sale: stock_value(ctx, &org, &scope, end)?,
            markup: markup_on_hand(ctx, &org, &scope, to, end, rounding)?,
        };
        r.rows.push(closing.row("Залишок на кінець", &cards));
        GoodsReportTotals {
            opening: Some(opening.sale),
            receipts: Some(received),
            issues: Some(issued),
            closing: Some(closing.sale),
            closing_markup: Some(closing.markup),
            closing_cost: Some(closing.sale - closing.markup),
        }
        .write(&mut r.totals);
        Ok(r)
    }
}
