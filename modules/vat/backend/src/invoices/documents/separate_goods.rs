//! The «окремі види товарів» of п. 97 підрозд. 2 розд. XX ПКУ in a tax invoice: honey, walnuts,
//! grain, oilseeds, oils and oilcake.
//!
//! * «У податковій накладній, яка складається за операціями з постачання на митній території
//!   України окремих видів товарів, одиниці виміру товарів зазначаються у кілограмах», and so in
//!   the one on their export (пп. 97.2; Порядок № 1307 п. 16 пп. 3).
//! * The tax invoice on their export (type 22) has «тільки один товар за одним кодом згідно з УКТ
//!   ЗЕД» (пп. 97.2), in one row (Порядок № 1307 п. 16 пп. 1), or ЄРПН does not take it.
//!
//! Both are warnings: the row keeps what the primary document has, and a tax invoice sent to ЄРПН
//! has none.

use module_sdk_ledger::kernel::{Exact, format_qty_ua};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::rows::{
    InvoiceRow, InvoiceTables, ROWS, of_excess, rows_by_invoices,
};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::regforms::{codes_of, unit_of};
use crate::invoices::registers::erpn;
use crate::model::norms::EXPORT_SUPPORT;
use crate::model::reasons::ReasonType;
use crate::rules::VatNotice;

/// The codes УКТ ЗЕД of the goods of the regime: the list of the resolution № 1261 as the
/// accounting press printed it. The list only calls for a check, so the accountant decides.
const CODES: &[&str] = &[
    "0409", // honey
    "080231", "080232", // walnuts
    "1001", "1002", "1003", "1004", "1005", // wheat, rye, barley, oats, maize
    "1201", "1205", "1206", // soya beans, rape and sunflower seeds
    "1507", "1512", "1514", // their oils
    "2306", // oilcake
];

/// 0301 — кілограм (КСПОВО).
const KILOGRAM: &str = "0301";
/// 0306 — тонна (КСПОВО).
const TONNE: &str = "0306";
// not-a-norm: technical: the units of mass, not a value of the law
const KILOGRAMS_IN_A_TONNE: i64 = 1000;

/// The warnings about the rows of a tax invoice with these goods.
pub fn separate_goods_warnings(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    if doc.doc_type != TAX_INVOICE || !EXPORT_SUPPORT.in_force(ctx, doc.date)? {
        return Ok(Vec::new());
    }
    // The content of a tax invoice in ЄРПН is frozen: there is nothing to change in its rows.
    if erpn::submission(ctx, &doc.id)?.is_some_and(|s| s.status.freezes_document()) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let rows = doc.rows(ROWS);
    let reason = doc.header.read(TaxInvoiceHeader::F.reason_type)?;
    if reason == Some(ReasonType::ExportSpecial) && rows.len() > 1 {
        out.push(Notice::on(
            VatNotice::ExportSpecialOneItem,
            FieldError::new(ROWS, format!(
                "У податковій накладній на експорт окремих видів товарів (тип причини 22) — один товар за одним кодом УКТ ЗЕД, а рядків {}: ЄРПН таку накладну не прийме (пп. 97.2 п. 97 підрозд. 2 розд. XX ПКУ). Складіть на кожен товар окрему накладну",
                rows.len()
            )),
        ));
    }
    // Neither has units: the rows of these invoices are not goods.
    if rows_by_invoices(ctx, doc)? || of_excess(ctx, &doc.header)? {
        return Ok(out);
    }

    for (i, row) in rows.iter().enumerate() {
        let (code, _) = codes_of(ctx, row)?;
        let digits: String = code.chars().filter(char::is_ascii_digit).collect();
        let (unit, kspovo) = unit_of(ctx, row)?;
        // A row without a unit has its own warning.
        if !CODES.iter().any(|c| digits.starts_with(c)) || unit.is_empty() || kspovo == KILOGRAM {
            continue;
        }
        let how = match row.read(InvoiceRow::F.qty)? {
            Some(qty) if kspovo == TONNE => {
                let tonnes = Exact::new(qty.value());
                let kilograms = tonnes * Exact::from(Qty::from_int(KILOGRAMS_IN_A_TONNE));
                format!(
                    "{} {unit} — це {} кг, а ціна за кілограм у 1 000 разів менша",
                    format_qty_ua(tonnes.to_qty()),
                    format_qty_ua(kilograms.to_qty())
                )
            }
            _ => "вкажіть масу в кілограмах, а ціну — за кілограм".to_string(),
        };
        out.push(Notice::on(
            VatNotice::KilogramsExpected,
            InvoiceTables::F.goods.row_error(
                i,
                InvoiceRow::F.unit,
                format!(
                    "код УКТ ЗЕД {code}, одиниця «{unit}». Для зерна, насіння олійних, олій, макухи, меду й волоських горіхів з 01.12.2024 податкову накладну складають у кілограмах (пп. 97.2 п. 97 підрозд. 2 розд. XX ПКУ, постанова КМУ № 1261). Перевірте товар і змініть одиницю, кількість і ціну в рядку: {how}; обсяг і ПДВ ті самі"
                ),
            ),
        ));
    }
    Ok(out)
}
