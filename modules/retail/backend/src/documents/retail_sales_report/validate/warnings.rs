//! The warnings of a Z-report: about itself, shown in its form ([`warnings`]), and against the
//! day's cash orders, shown when it is posted ([`service_cash_warnings`]).

use chrono::NaiveDateTime;
use module_sdk_ledger::cash::{CashRecord, HolderKind, HolderRef};
use module_sdk_ledger::kernel::{GrossAmount, format_amount_ua, format_date_ua};
use module_sdk_ledger::kinds::CashDesk;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref};
use module_sdk_ledger::vat::VatRates;

use super::{mistyped_year, parse_datetime};
use crate::documents::common::{path, row_msg, store_for_recalc};
use crate::documents::retail_sales_report::excise;
use crate::documents::retail_sales_report::lines::{
    LineKind, Payments, compute, is_split, sold_value, tax_groups, vat_of,
};
use crate::documents::retail_sales_report::meta::{
    DAYS_LABEL, RETURNS_LABEL, ReturnLine, ReturnLineDraft, SALES_LABEL, ZLineBase, ZReportHeader,
    ZReportHeaderDraft, ZReportTables, desk_of,
};
use crate::documents::retail_sales_report::{
    CASH_ORDER_FIELD, Handover, LeftInPrro, RETAIL_SALES_REPORT, adjustment_last_day, left_in_prro,
    without_cash_order,
};
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::rules::notices::RetailNotice;

/// A Z-report's warnings about itself (shown in the form,
/// [`module_sdk_ledger::document::Phase::Edit`]): the shift, the cash order, the VAT of the fiscal
/// report, rows without a name, returns past 1095 days and returns with no sale on their day. They
/// read only one key (`sold_value`) and the parameters. Warnings that compare the report with the
/// day's cash orders come from posting ([`service_cash_warnings`]).
pub(in crate::documents::retail_sales_report) fn warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    // saturate(input): `warnings` reads a form, a card or a draft before it is saved; the generic
    // check on save reports a malformed field
    let header = ZReportHeader::read_draft(&doc.header).value;
    let store = store_for_recalc(ctx, doc, header.store.store)?;
    let vat_payer = ctx.is_vat_payer(&doc.org, doc.date)?;

    shift_year(&header, &mut out);
    shift(doc, &header, &mut out);
    cash_order_kind(doc, &header, &mut out)?;
    cash_without_order(ctx, doc, &mut out)?;
    if let Some(store) = &store {
        cash_left_in_prro(ctx, doc, (&header, store), &mut out)?;
    }
    if vat_payer {
        fiscal_vat(ctx, doc, store.as_ref(), &mut out)?;
    }
    rows(doc, &mut out);

    // saturate(input): the same draft as the header above
    let returns = doc.table_draft(ZReportTables::F.returns).value;
    if vat_payer {
        past_adjustment_term(ctx, doc, &returns, &mut out)?;
    }
    if let Some(store) = store
        .as_ref()
        .filter(|s| s.at_sale_prices && s.item_accounting)
    {
        without_sale(ctx, doc, store, &returns, &mut out)?;
    }
    Ok(out)
}

/// The moments when the shift was opened and closed, when both are filled in.
fn shift_times(header: &ZReportHeaderDraft) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let opened = header.shift_opened_at.as_deref().and_then(parse_datetime)?;
    let closed = header.shift_closed_at.as_deref().and_then(parse_datetime)?;
    Some((opened, closed))
}

/// A year of the shift that no calendar of the books has: neither the length of the shift nor the
/// month it belongs to is checked by such a time.
fn shift_year(header: &ZReportHeaderDraft, out: &mut Vec<Notice>) {
    let hf = ZReportHeader::F;
    for (field, time) in [
        (hf.shift_opened_at, &header.shift_opened_at),
        (hf.shift_closed_at, &header.shift_closed_at),
    ] {
        if let Some(time) = time
            && mistyped_year(time)
        {
            out.push(Notice::on(
                RetailNotice::ShiftYearMistyped,
                FieldError::new(
                    field.name(),
                    format!(
                        "Рік у часі зміни «{time}» набрано з помилкою: програма не перевірить, чи зміна тривала понад 24 години й чи перетнула межу місяця. Виправте його за Z-звітом ПРРО"
                    ),
                ),
            ));
        }
    }
}

/// The length of the shift and the day's end within it.
///
/// Under ПКУ п. 187.1 «б» the liabilities arise on the day of the sale, and the tax invoice of the
/// daily totals is made on that day «незалежно від дати формування Z-звіт» (ЗІР 101.06 № 44012). A
/// shift that crosses a month end without the split is an error ([`super::days`]); one that crosses
/// midnight within a month gets a warning.
fn shift(doc: &Document, header: &ZReportHeaderDraft, out: &mut Vec<Notice>) {
    let hf = ZReportHeader::F;
    let Some((opened, closed)) = shift_times(header) else {
        return;
    };
    if (closed - opened).num_minutes() > 24 * 60 {
        out.push(Notice::on(
            RetailNotice::ShiftOver24Hours,
            FieldError::new(
                hf.shift_closed_at.name(),
                "Зміна тривала понад 24 години: Z-звіт формується щодня (ст. 3 Закону № 265/95-ВР)",
            ),
        ));
    }

    let (first, last) = (opened.date(), closed.date());
    if !is_split(doc) && first != last && Period::of(first) == Period::of(last) {
        out.push(Notice::on(RetailNotice::ShiftCrossesDay, FieldError::new(
            hf.shift_opened_at.name(),
            format!(
                "Зміна перетинає межу дня ({} — {}): якщо пробито чеки двох днів, ПН за щоденними підсумками складається на кожен день продажу (п. 187.1 «б», п. 201.4 ПКУ) — заповніть «{DAYS_LABEL}» і дату чеків у рядках. Без розбивки вся зміна відображається датою Z-звіту",
                format_date_ua(first),
                format_date_ua(last),
            ),
        )));
    }
}

/// The kind of the reserved cash order follows the sign of the net cash (Положення НБУ № 148, п.
/// 25, 26 розд. III: receipts — ПКО, payments — ВКО).
fn cash_order_kind(
    doc: &Document,
    header: &ZReportHeaderDraft,
    out: &mut Vec<Notice>,
) -> Result<()> {
    let Some(order) = header.cash_order_number.as_deref().map(str::trim) else {
        return Ok(());
    };
    let Some(handover) = Handover::of(&Payments::of(doc)?) else {
        return Ok(());
    };
    let (moved, expected, wrong) = match handover {
        Handover::HandedIn(_) => ("здану в касу готівку", "прибутковий (ПКО)", "ВКО-"),
        Handover::Issued(_) => (
            "видану з каси на повернення готівку",
            "видатковий (ВКО)",
            "ПКО-",
        ),
    };
    if order.starts_with(wrong) {
        out.push(Notice::on(RetailNotice::CashOrderKindMismatch, FieldError::new(
            CASH_ORDER_FIELD.name(),
            format!(
                "Номер {order} не відповідає Z-звіту: на {moved} {} складається {expected} касовий ордер. Очистіть поле й присвойте номер знову",
                format_amount_ua(handover.amount())
            ),
        )));
    }
    Ok(())
}

/// The net cash of an enterprise that no cash order records in the cash book.
fn cash_without_order(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    out: &mut Vec<Notice>,
) -> Result<()> {
    let Some(handover) = without_cash_order(ctx, doc)? else {
        return Ok(());
    };
    let (moved, order) = match handover {
        Handover::HandedIn(_) => ("здану в касу", "прибутковим"),
        Handover::Issued(_) => ("видану з каси на повернення", "видатковим"),
    };
    out.push(Notice::on(RetailNotice::CashWithoutOrder, FieldError::new(
        CASH_ORDER_FIELD.name(),
        format!(
            "Готівку {}, {moved}, не оформлено {order} касовим ордером: у касову книгу записують за ордером. Присвойте номер касового ордера; магазину — відокремленому підрозділу без касової книги він не потрібен",
            format_amount_ua(handover.amount())
        ),
    )));
    Ok(())
}

/// The cash that stays in the ПРРО (308) while the shop keeps its cash in a desk of its own.
fn cash_left_in_prro(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    (header, store): (&ZReportHeaderDraft, &Store),
    out: &mut Vec<Notice>,
) -> Result<()> {
    let Some(LeftInPrro { handover, desk }) = left_in_prro(ctx, doc, header.cash_desk, store)?
    else {
        return Ok(());
    };
    let amount = format_amount_ua(handover.amount());
    let text = match handover {
        Handover::HandedIn(_) => format!(
            "Готівка {amount} лишиться в ПРРО (рахунок 308): у касу «{desk}» вона не надійде, і касового ордера не буде. Якщо готівку здають у касу, виберіть «{desk}» в полі «Каса» або оформіть здачу окремим касовим ордером"
        ),
        Handover::Issued(_) => format!(
            "Повернення {amount} проведено з готівки ПРРО (рахунок 308): каса «{desk}» цих грошей не видає, і касового ордера не буде. Якщо готівку видала каса, виберіть «{desk}» в полі «Каса» або оформіть видачу окремим касовим ордером"
        ),
    };
    out.push(Notice::on(
        RetailNotice::CashStaysInPrro,
        FieldError::new(ZReportHeader::F.cash_desk.name(), text),
    ));
    Ok(())
}

/// The VAT of the tax groups against the VAT in their sums.
fn fiscal_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    out: &mut Vec<Notice>,
) -> Result<()> {
    let taxes = ZReportTables::F.taxes.name();
    if doc.rows(taxes).is_empty() {
        return Ok(());
    }
    let tolerance = RetailPolicy::for_org(ctx, &doc.org, doc.date)?.vat_tolerance_uah;
    let rates = VatRates::on(ctx, doc.date)?;
    // Without the retail excise in the sums of the group (п. 188.1 ПКУ).
    let lines = match excise::applied(ctx, doc)? {
        Some(_) => compute(ctx, doc, store, false)?,
        None => Vec::new(),
    };

    for (rate, group) in tax_groups(doc)? {
        for (gross, vat, sales, what) in [
            (group.sales_gross, group.sales_vat, true, "продажів"),
            (group.returns_gross, group.returns_vat, false, "повернень"),
        ] {
            let excise: Amount = lines
                .iter()
                .filter(|line| line.rate == rate && (line.kind == LineKind::Sale) == sales)
                .filter_map(|line| line.excise.as_ref())
                .map(|excise| excise.amount)
                .sum();
            let taxable = gross - GrossAmount::from_amount(excise);
            let expected = vat_of(&rates, taxable, rate);
            if (vat - expected).abs() <= tolerance {
                continue;
            }
            out.push(Notice::on(RetailNotice::FiscalVatDiffers, FieldError::new(
                taxes,
                format!(
                    "ПДВ {what} за ставкою {}: фіскальне значення {} відрізняється від розрахункового {} \
                     більше ніж на {} (ПРРО рахує ПДВ по кожному чеку — перевірте Z-звіт)",
                    rate.code(),
                    format_amount_ua(vat),
                    format_amount_ua(expected),
                    format_amount_ua(tolerance)
                ),
            )));
        }
    }
    Ok(())
}

/// The rows without a name.
fn rows(doc: &Document, out: &mut Vec<Notice>) {
    let (t, base) = (ZReportTables::F, ZLineBase::F);
    // saturate(input): the draft of `warnings`: the generic check on save reports a malformed field
    let sales = doc.table_draft(t.sales).value;
    // saturate(input): the draft of `warnings`: the generic check on save reports a malformed field
    let returns = doc.table_draft(t.returns).value;
    let sales = sales
        .iter()
        .enumerate()
        .map(|(i, sale)| (t.sales.name(), SALES_LABEL, i, &sale.base));
    let returns = returns
        .iter()
        .enumerate()
        .map(|(i, returned)| (t.returns.name(), RETURNS_LABEL, i, &returned.base));

    for (table, label, i, row) in sales.chain(returns) {
        let named = row
            .name
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty());
        if row.item.is_none() && !named {
            out.push(Notice::on(RetailNotice::RowWithoutName, FieldError::new(
                path(table, i, base.name),
                row_msg(
                    label,
                    i,
                    "без номенклатури й найменування рядок не потрапить у податкову накладну як товар (п. 14 Порядку № 1307)",
                ),
            )));
        }
    }
}

/// Under ПКУ п. 192.1 абз. 2 the adjustment to the sale day's tax invoice cannot be registered later
/// than 1095 days after that invoice: the return is accepted, but the liabilities are not decreased.
fn past_adjustment_term(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    returns: &[ReturnLineDraft],
    out: &mut Vec<Notice>,
) -> Result<()> {
    for (i, row) in returns.iter().enumerate() {
        if let Some(day) = row.sale_date
            && let Some(last) = adjustment_last_day(ctx, day)?
            && doc.date > last
        {
            out.push(Notice::on(
                RetailNotice::ReturnPastAdjustmentTerm,
                on_sale_date(i, &format!(
                    "ПН дня продажу {} старша за {} днів: розрахунок коригування вже не реєструється (п. 192.1 абз. 2 ПКУ) — податкові зобов'язання не зменшуються, ПДВ повернення списується на витрати (Дт 949 Кт 643)",
                    format_date_ua(day),
                    (last - day).num_days()
                )),
            ));
        }
    }
    Ok(())
}

/// A return of goods sold on an earlier day reverses that day's sale at its accounting value. If the
/// item was not sold in this store that day, the goods come back at the current price and a later
/// price change is not revalued.
fn without_sale(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    returns: &[ReturnLineDraft],
    out: &mut Vec<Notice>,
) -> Result<()> {
    for (i, row) in returns.iter().enumerate() {
        let (Some(item), Some(day)) = (row.base.item, row.sale_date) else {
            continue;
        };
        if day >= doc.date {
            continue;
        }
        // saturate: a blank quantity is refused by the check of the row
        let qty = row.base.qty.unwrap_or_default();
        if sold_value(ctx, &doc.org, store.warehouse, item, day, qty)?.is_none() {
            out.push(Notice::on(
                RetailNotice::ReturnWithoutSale,
                on_sale_date(i, &format!(
                    "продажу цього товару в магазині {} не знайдено: товар повертається за поточною обліковою ціною без переоцінки — перевірте дату продажу",
                    format_date_ua(day)
                )),
            ));
        }
    }
    Ok(())
}

/// A message at the date of the sale of the return `i`.
fn on_sale_date(i: usize, message: &str) -> FieldError {
    FieldError::new(
        path(ZReportTables::F.returns, i, ReturnLine::F.sale_date),
        row_msg(RETURNS_LABEL, i, message),
    )
}

/// Compares the service cash of a Z-report with that day's cash orders (the Z-report itself does
/// not post them). It reads the day's cash desk movements, which come from other documents, so this
/// is a posting warning, not a form warning.
pub(in crate::documents::retail_sales_report) fn service_cash_warnings(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    // saturate(input): `service_cash_warnings` reads the input of a form, a card or a draft before
    // it is saved; the generic check on save reports a malformed field
    let header = ZReportHeader::read_draft(&doc.header).value;
    let hf = ZReportHeader::F;
    // saturate: a blank service deposit is none, as the Z-report prints it
    let service_in = header.service_in.unwrap_or_default();
    // saturate: a blank service payout is none, as the Z-report prints it
    let service_out = header.service_out.unwrap_or_default();
    let store = store_for_recalc(ctx, doc, header.store.store)?;
    let Some(desk) = store.and_then(|store| desk_of(header.cash_desk, &store)) else {
        return Ok(out);
    };
    if !service_in.is_positive() && !service_out.is_positive() {
        return Ok(out);
    }

    let orders = day_orders(ctx, doc, desk)?;
    if service_in.is_positive() && orders.received < service_in {
        out.push(Notice::on(RetailNotice::ServiceInWithoutOrders, FieldError::new(
            hf.service_in.name(),
            format!(
                "Службове внесення {} за Z-звітом не оформлено прибутковими касовими ордерами каси магазину за цей день (оформлено {})",
                format_amount_ua(service_in),
                format_amount_ua(orders.received)
            ),
        )));
    }
    if service_out.is_positive() && orders.paid_out < service_out {
        out.push(Notice::on(RetailNotice::ServiceOutWithoutOrders, FieldError::new(
            hf.service_out.name(),
            format!(
                "Службова видача {} за Z-звітом не оформлена видатковими касовими ордерами каси магазину за цей день (оформлено {})",
                format_amount_ua(service_out),
                format_amount_ua(orders.paid_out)
            ),
        )));
    }
    Ok(out)
}

/// The cash of a cash desk that the documents of a day moved, without the Z-reports.
struct DayOrders {
    received: Amount,
    paid_out: Amount,
}

fn day_orders(ctx: &dyn PostingReads, doc: &Document, desk: Ref<CashDesk>) -> Result<DayOrders> {
    let c = CashRecord::F;
    let movements = ctx.movements(
        &MovementQuery::new(CashRecord::CODE, doc.org)
            .filter(
                DimFilter::new()
                    .dim(c.kind, &HolderKind::Cash)
                    .dim(c.account, &HolderRef::new(desk.id())),
            )
            .after(MomentBound::start_of_day(doc.date))
            .through(MomentBound::end_of_day(doc.date))
            .exclude_recorder(doc.id),
    )?;

    let mut orders = DayOrders {
        received: Amount::ZERO,
        paid_out: Amount::ZERO,
    };
    for movement in &movements {
        let z_report = ctx
            .document_opt(&movement.recorder_id)?
            .is_some_and(|d| d.doc_type == RETAIL_SALES_REPORT);
        if z_report {
            continue;
        }
        let amount = movement.row.amount(c.amount.name())?;
        if movement.sign > 0 {
            orders.received += amount;
        } else {
            orders.paid_out += amount;
        }
    }
    Ok(orders)
}
