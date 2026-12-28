//! Report `vat.register_out`: the issued tax invoices and adjustments with their ЄРПН states.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{ColumnKey, period_subtitle, std_params};
use module_sdk_ledger::typed::{FieldSet, ReportParams, TypedRow};

use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::InvoiceTotals;
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, is_decrease, row_sign};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::registers::erpn::status_lines::{StatusLine, issued_documents, status_line};
use crate::invoices::reports::{
    BASE, COUNTERPARTY, DATE, KIND, NUMBER, RegisterDocKind, RegisterParams, TOTAL, VAT,
};

pub struct RegisterOut;

const STATUS: ColumnKey<String> = ColumnKey::flow("status");
const DEADLINE: ColumnKey<Date> = ColumnKey::flow("deadline");
const REG_NUMBER: ColumnKey<String> = ColumnKey::flow("regNumber");
const PENALTY: ColumnKey<Amount> = ColumnKey::flow("penalty");

impl Report for RegisterOut {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "vat.register_out",
            "Реєстр виданих податкових накладних і РК",
        )
        .params(RegisterParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = RegisterParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let cp_filter = p.counterparty();
        let mut r = ReportResult::new(
            "Реєстр виданих податкових накладних і РК",
            period_subtitle(from, to),
            vec![
                DATE.column("Дата"),
                NUMBER.column("Номер"),
                KIND.column("Вид"),
                COUNTERPARTY.column("Покупець"),
                BASE.column("Обсяг без ПДВ"),
                VAT.column("ПДВ"),
                TOTAL.column("Сума з ПДВ"),
                STATUS.column("Стан у ЄРПН"),
                DEADLINE.column("Граничний строк"),
                REG_NUMBER.column("Реєстраційний №"),
                PENALTY.column("Штраф / прогноз"),
            ],
        );
        let today = ctx.today();
        let mut totals = SignedTotals::default();
        let mut penalty = Amount::ZERO;
        for d in issued_documents(ctx, &org, from, to)? {
            if !d.is_posted() {
                continue;
            }
            // The recipient of a tax invoice or an adjustment (one name in both headers).
            let recipient = d.header.read(TaxInvoiceHeader::F.counterparty)?;
            if cp_filter.is_some() && recipient.map(|c| c.id()) != cp_filter {
                continue;
            }
            let line = status_line(ctx, &d, today)?;
            let sums = SignedTotals::of(&d)?;
            totals.base += sums.base;
            totals.vat += sums.vat;
            totals.total += sums.total;
            penalty += line.penalty;
            let mut row = register_row(&d, &line, &sums)?;
            if let Some(cp) = line.counterparty {
                let of_buyer = std_params(&org, from, to, json!({"counterparty": cp}));
                row = row.drill(
                    COUNTERPARTY.key(),
                    Drill::report("vat.register_out", of_buyer),
                );
            }
            r.rows.push(row);
        }
        r.totals.put(BASE.key(), totals.base);
        r.totals.put(VAT.key(), totals.vat);
        r.totals.put(TOTAL.key(), totals.total);
        r.totals.put(PENALTY.key(), penalty);
        Ok(r)
    }
}

/// The totals of a tax invoice or an adjustment as its rows hold them: «−» of a decrease, the
/// signed totals of a change of the nomenclature as they are.
#[derive(Default)]
struct SignedTotals {
    base: Amount,
    vat: Amount,
    total: Amount,
}

impl SignedTotals {
    fn of(d: &Document) -> Result<Self> {
        let as_rows =
            d.doc_type == TAX_INVOICE || row_sign(d.header.read(TaxAdjustmentHeader::F.kind)?) > 0;
        let sum = |f| -> Result<Amount> {
            let total: Amount = d.totals.read_or_default(f)?;
            Ok(if as_rows { total } else { -total })
        };
        let t = InvoiceTotals::F;
        Ok(SignedTotals {
            base: sum(t.amount)?,
            vat: sum(t.vat)?,
            total: sum(t.total)?,
        })
    }
}

fn register_row(d: &Document, line: &StatusLine, sums: &SignedTotals) -> Result<ReportRow> {
    let kind = if d.doc_type == TAX_INVOICE {
        RegisterDocKind::Invoice
    } else {
        RegisterDocKind::adjustment(is_decrease(d)?)
    };
    Ok(ReportRow::new(0)
        .put(&DATE, &d.date)
        .put(&NUMBER, &d.number)
        .put(&KIND, &kind.label())
        .put(&COUNTERPARTY, &line.counterparty_repr)
        .put(&BASE, &sums.base)
        .put(&VAT, &sums.vat)
        .put(&TOTAL, &sums.total)
        .put(&STATUS, &line.status_label)
        .put(&DEADLINE, &line.deadline)
        .put(&PENALTY, &line.penalty)
        .drill_row(
            NUMBER.key(),
            &[BASE.key(), VAT.key(), TOTAL.key(), STATUS.key()],
            &Drill::document(d.id),
        )
        .put_opt(&REG_NUMBER, line.reg_number.as_ref()))
}
