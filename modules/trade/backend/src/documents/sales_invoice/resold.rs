//! A resold service (п. 188.1 абз. 2 ПКУ: the base is not lower than the purchase price «таких
//! товарів/послуг»): the receipt that the row names holds the service, and a row that names none is
//! told when its purchases have different prices. A receipt named for more than it holds is told too:
//! the rest of the service was bought by another document, at its own price.

use module_sdk_ledger::kernel::{Exact, Rounding, format_amount_ua};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Currencies, DocDraft, draft_in};

use super::model::{SalesInvoice, SalesInvoiceTables};
use crate::calculators::trade_min_base::{ServicePurchase, resold_by, service_purchases};
use crate::documents::common::{SERVICES, row_label};
use crate::documents::model::{SaleServiceRow, SaleServiceRowDraft};
use crate::rules::TradeNotice;

const ROW: <SaleServiceRow as module_sdk_ledger::typed::FieldSet>::Ids = SaleServiceRow::F;

/// The named receipt must hold the service of the row.
pub(super) fn check(
    doc: &DocDraft<SalesInvoice>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    for (i, row) in doc.tables.services.iter().enumerate() {
        let (Some(item), Some(act)) = (row.item, row.purchase_act.as_ref()) else {
            continue;
        };
        let bought = service_purchases(ctx, &doc.doc.org, item, doc.doc.date)?;
        if !bought.iter().any(|p| p.receipt == act.id()) {
            errors.push(SalesInvoiceTables::F.services.row_error(
                i,
                ROW.purchase_act,
                "у цьому надходженні послуги рядка немає: оберіть акт, яким її придбано",
            ));
        }
    }
    Ok(())
}

pub(super) fn warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let rows = draft_in::<SalesInvoice>(doc.clone(), &Currencies::of(ctx))
        .tables
        .services;
    let mut out = without_act(ctx, doc, &rows)?;
    out.extend(above_act(ctx, doc, &rows)?);
    Ok(out)
}

/// The receipts named for more of a service than they hold, by every sale together: the first row of
/// each.
fn above_act(
    ctx: &dyn PostingReads,
    doc: &Document,
    rows: &[SaleServiceRowDraft],
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let (Some(item), Some(act)) = (row.item, row.purchase_act.as_ref()) else {
            continue;
        };
        let of = (item.id(), act.id());
        if seen.contains(&of) {
            continue;
        }
        seen.push(of);

        let bought: Qty = service_purchases(ctx, &doc.org, item, doc.date)?
            .iter()
            .filter(|p| p.receipt == act.id())
            .map(ServicePurchase::qty)
            .sum();
        let here: Qty = rows
            .iter()
            .filter(|r| r.item == Some(item))
            .filter(|r| r.purchase_act.as_ref().map(|a| a.id()) == Some(act.id()))
            .filter_map(|r| r.line.qty)
            .sum();
        let sold = here + resold_by(ctx, doc, item, act)?;
        if sold <= bought {
            continue;
        }

        let Some(title) = ctx.document_title(&act.id())? else {
            continue;
        };
        let text = format!(
            "{}: «{}» за документом {title} придбано {}, а перевиставлено {} разом із цим документом. Мінімальна база ПДВ — ціна придбання тієї самої послуги (п. 188.1 ПКУ): для решти вкажіть «Акт придбання», яким її куплено",
            row_label("Послуги", i),
            ctx.repr(&item.id().to_string())?,
            module_sdk_ledger::kernel::format_qty_ua(bought),
            module_sdk_ledger::kernel::format_qty_ua(sold)
        );
        out.push(Notice::on(
            TradeNotice::ResoldServiceActExceeded,
            FieldError::new(format!("{SERVICES}[{i}].{}", ROW.purchase_act.name()), text),
        ));
    }
    Ok(out)
}

/// The rows of `doc` below a purchase price of their service, without the receipt named, when the
/// purchases have different prices: the program takes the latest one.
fn without_act(
    ctx: &dyn PostingReads,
    doc: &Document,
    rows: &[SaleServiceRowDraft],
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(item) = row.item.filter(|_| row.purchase_act.is_none()) else {
            continue;
        };
        let bought = service_purchases(ctx, &doc.org, item, doc.date)?;
        let Some((last, other)) = other_price(&bought, row) else {
            continue;
        };
        let Some(title) = ctx.document_title(&other.receipt)? else {
            continue;
        };
        let text = format!(
            "{}: «{}» придбано за різними цінами. Мінімальну базу ПДВ (п. 188.1 ПКУ) пораховано за останнім надходженням — {} без ПДВ за одиницю, а в документі {} — {}. Якщо перевиставляєте не останнє, вкажіть «Акт придбання»",
            row_label("Послуги", i),
            ctx.repr(&item.id().to_string())?,
            money(last.unit()),
            title,
            money(other.unit())
        );
        out.push(Notice::on(
            TradeNotice::ResoldServicePurchaseNotNamed,
            FieldError::new(format!("{SERVICES}[{i}].{}", ROW.purchase_act.name()), text),
        ));
    }
    Ok(out)
}

/// The latest purchase and the nearest one of another price, when the row sells below one of the
/// two: otherwise either gives no liability on the difference.
fn other_price(
    bought: &[ServicePurchase],
    row: &SaleServiceRowDraft,
) -> Option<(ServicePurchase, ServicePurchase)> {
    let last = *bought.first()?;
    let other = *bought.iter().find(|p| p.unit() != last.unit())?;
    let (total, vat, qty) = (row.line.total?, row.line.vat?, row.line.qty?);
    // A contract in a foreign currency is not compared: its hryvnias are known on posting.
    let net = total.as_uah()? - vat.as_uah()?;
    (net.exact() < last.unit().max(other.unit()) * Exact::from(qty)).then_some((last, other))
}

fn money(unit: Exact) -> String {
    format_amount_ua(unit.round(Rounding::Kopeck))
}
