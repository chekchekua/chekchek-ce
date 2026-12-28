//! «Журнал Z-звітів» `retail.z_journal`: the internal counterpart of the book of settlement
//! operations. It lists the Z-reports of a period with the payments, the VAT by rate and the daily
//! tax invoices of «Неплатник» with their ЄРПН status.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::typed::{DocFields, FieldSet, ReportParams};
use module_sdk_ledger::vat::VatRate;

use super::{StorePeriodParams, stores_of};
use crate::documents::codes::RETAIL_SALES_REPORT;
use crate::documents::retail_sales_report::{LineKind, Payments, ZReportHeader, compute};
use crate::model::catalogs::Store;

/// Code of «Журнал Z-звітів».
pub const Z_JOURNAL: &str = "retail.z_journal";

/// «Журнал Z-звітів».
pub struct ZJournal;

const DATE: ColumnKey<Date> = ColumnKey::flow("date");
const STORE: ColumnKey<String> = ColumnKey::flow("store");
const PRRO: ColumnKey<String> = ColumnKey::flow("prro");
const Z: ColumnKey<String> = ColumnKey::flow("z");
const SHIFT: ColumnKey<String> = ColumnKey::flow("shift");
const CASH: ColumnKey<Amount> = ColumnKey::flow("cash");
const CARD: ColumnKey<Amount> = ColumnKey::flow("card");
const OTHER: ColumnKey<Amount> = ColumnKey::flow("other");
const RETURNS: ColumnKey<Amount> = ColumnKey::flow("returns");
const TAX_INVOICE: ColumnKey<String> = ColumnKey::flow("taxInvoice");
const STATUS: ColumnKey<String> = ColumnKey::flow("status");

/// The totals of the payments of the Z-reports.
#[derive(DocFields, Debug, Clone, Default, PartialEq)]
struct JournalTotals {
    #[field(no_meta)]
    cash: Option<Amount>,
    #[field(no_meta)]
    card: Option<Amount>,
    #[field(no_meta)]
    other: Option<Amount>,
    #[field(no_meta)]
    returns: Option<Amount>,
}

impl JournalTotals {
    fn add(&mut self, pay: &Payments) {
        for (t, v) in [
            (&mut self.cash, pay.sales_cash),
            (&mut self.card, pay.sales_card),
            (&mut self.other, pay.sales_other),
            (&mut self.returns, pay.returns()),
        ] {
            // saturate: the first value of a column starts its total
            *t = Some(t.unwrap_or_default() + v);
        }
    }
}

/// The VAT column for a rate (one per rate found in the Z-reports of the period).
fn vat_column(rate: VatRate) -> ColumnKey<Amount> {
    ColumnKey::dynamic(format!("vat_{}", rate.code()))
}

/// The VAT of a Z-report by the rates.
type VatByRate = BTreeMap<VatRate, Amount>;

/// A Z-report of the journal.
struct ZRow {
    doc: Document,
    pay: Payments,
    vat: VatByRate,
}

/// The Z-reports of the period.
struct Journal {
    rows: Vec<ZRow>,
    /// The rates found in them, in order.
    rates: Vec<VatRate>,
    /// Whether the VAT columns appear: the organization is a VAT payer at the end of the period or
    /// on the day of any Z-report (the dated tax profile).
    payer: bool,
}

impl Journal {
    fn read(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date, stores: &[Store]) -> Result<Journal> {
        let mut payer = ctx.tax_profile(&org, to)?.vat_payer;
        let docs = ctx.all_documents(&DocFilter {
            org: Some(org),
            types: Some(vec![RETAIL_SALES_REPORT.into()]),
            from: Some(from),
            to: Some(to),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })?;
        let mut rates: BTreeSet<VatRate> = BTreeSet::new();
        let mut rows = Vec::new();
        for doc in docs {
            let store = ZReportHeader::read_draft(&doc.header).strict()?.store.store;
            let Some(store) = stores.iter().find(|s| store == Some(s.id)) else {
                continue;
            };
            // The VAT of each Z-report follows the status on its day.
            let day_payer = ctx.is_vat_payer(&org, doc.date)?;
            payer |= day_payer;
            let mut vat = VatByRate::new();
            for line in compute(ctx, &doc, Some(store), day_payer)? {
                let of_rate = vat.entry(line.rate).or_default();
                if line.kind == LineKind::Sale {
                    *of_rate += line.vat;
                } else {
                    *of_rate -= line.vat;
                }
            }
            rates.extend(vat.keys().copied());
            rows.push(ZRow {
                pay: Payments::of(&doc)?,
                doc,
                vat,
            });
        }
        Ok(Journal {
            rows,
            rates: rates.into_iter().collect(),
            payer,
        })
    }

    fn columns(&self) -> Vec<Column> {
        let mut columns = vec![
            DATE.column("Дата"),
            STORE.column("Магазин"),
            PRRO.column("ПРРО"),
            Z.column("Z №"),
            SHIFT.column("Зміна"),
            CASH.column("Готівка"),
            CARD.column("Картка"),
            OTHER.column("Інше"),
            RETURNS.column("Повернення"),
        ];
        if self.payer {
            for rate in &self.rates {
                let code = rate.code();
                let label = module_sdk_ledger::core_catalogs::VAT_RATES
                    .iter()
                    .find(|(c, _)| *c == code)
                    // saturate: a rate that is not one of the tax groups shows its code
                    .map_or(code, |(_, label)| *label);
                columns.push(vat_column(*rate).column(&format!("ПДВ {label}")));
            }
            columns.push(TAX_INVOICE.column("Податкова накладна"));
        }
        columns.push(STATUS.column("Стан документа"));
        columns
    }
}

/// A tax invoice of «Неплатник».
struct DailyInvoice {
    id: Id,
    /// The number, with the name of its state in ЄРПН when it has one: «ПН-000027 (не подано на
    /// реєстрацію)».
    title: String,
}

/// The tax invoices of «Неплатник» by date (type 11 is made per day), from the VAT module through
/// the port `module_sdk_ledger::ports::IssuedTaxInvoices`.
fn daily_invoices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<BTreeMap<Date, Vec<DailyInvoice>>> {
    let mut invoices: BTreeMap<Date, Vec<DailyInvoice>> = BTreeMap::new();
    let nonpayer = crate::model::nonpayer::nonpayer_id(ctx)?;
    let Some(vat) = ctx.port::<dyn module_sdk_ledger::ports::IssuedTaxInvoices>() else {
        return Ok(invoices);
    };
    if nonpayer.is_none() {
        return Ok(invoices);
    }
    for invoice in vat.tax_invoices(ctx, org, from, to)? {
        if invoice.counterparty != nonpayer {
            continue;
        }
        let title = match invoice.erpn_state {
            Some(state) => format!("{} ({})", invoice.number, state.to_lowercase()),
            None => invoice.number,
        };
        invoices
            .entry(invoice.date)
            .or_default()
            .push(DailyInvoice {
                id: invoice.id,
                title,
            });
    }
    Ok(invoices)
}

impl Report for ZJournal {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(Z_JOURNAL, "Журнал Z-звітів").params(StorePeriodParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StorePeriodParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let stores = stores_of(ctx, &org, p.store)?;
        let journal = Journal::read(ctx, org, from, to, &stores)?;
        let invoices = daily_invoices(ctx, &org, from, to)?;

        let mut r = ReportResult::new(
            "Журнал Z-звітів",
            period_subtitle(from, to),
            journal.columns(),
        );
        let mut totals = JournalTotals::default();
        let mut vat_totals = VatByRate::new();
        for z in &journal.rows {
            let mut row = z_row(ctx, z)?;
            totals.add(&z.pay);
            if journal.payer {
                for (rate, vat) in &z.vat {
                    row = row.put(&vat_column(*rate), vat);
                    *vat_totals.entry(*rate).or_default() += *vat;
                }
                if let Some([first, others @ ..]) = invoices.get(&z.doc.date).map(Vec::as_slice) {
                    let titles: Vec<&str> = std::iter::once(first)
                        .chain(others)
                        .map(|invoice| invoice.title.as_str())
                        .collect();
                    row = row
                        .put(&TAX_INVOICE, &titles.join(", "))
                        .drill(TAX_INVOICE.key(), Drill::document(first.id));
                }
            }
            r.rows.push(row);
        }

        // The totals in the order of their keys: the VAT columns of the rates before the forms of
        // payment.
        let mut keyed: BTreeMap<String, Value> = BTreeMap::new();
        for (rate, vat) in vat_totals {
            keyed.insert(
                vat_column(rate).key().to_string(),
                serde_json::to_value(vat)?,
            );
        }
        let mut payments = Row::new();
        totals.write(&mut payments);
        keyed.extend(payments);
        r.totals.extend(keyed);
        Ok(r)
    }
}

/// The row of a Z-report without its VAT.
fn z_row(ctx: &ReadCtx<'_>, z: &ZRow) -> Result<ReportRow> {
    let header = ZReportHeader::read_draft(&z.doc.header).strict()?;
    let store = ctx.repr(
        &header
            .store
            .store
            .map(|s| s.to_string())
            // saturate: a Z-report without a store shows a blank store
            .unwrap_or_default(),
    )?;
    let status = if z.doc.is_posted() {
        "проведено"
    } else {
        "чернетка"
    };
    Ok(ReportRow::new(0)
        .put(&DATE, &z.doc.date)
        .put(&STORE, &store)
        // saturate: a Z-report without the fiscal numbers shows them blank
        .put(&PRRO, &header.prro_fiscal_number.unwrap_or_default())
        // saturate: a Z-report without the fiscal numbers shows them blank
        .put(&Z, &header.z_fiscal_number.unwrap_or_default())
        .put(
            &SHIFT,
            &header
                .shift_number
                .map(|n| n.to_string())
                // saturate: a Z-report without a shift number shows it blank
                .unwrap_or_default(),
        )
        .put(&CASH, &z.pay.sales_cash)
        .put(&CARD, &z.pay.sales_card)
        .put(&OTHER, &z.pay.sales_other)
        .put(&RETURNS, &z.pay.returns())
        .put(&STATUS, &status.to_string())
        .drill_row(
            Z.key(),
            &[
                DATE.key(),
                CASH.key(),
                CARD.key(),
                OTHER.key(),
                RETURNS.key(),
            ],
            &Drill::document(z.doc.id),
        ))
}
