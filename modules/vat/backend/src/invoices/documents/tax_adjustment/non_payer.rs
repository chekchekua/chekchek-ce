//! A decrease of the price (or of the volume) of a supply to a buyer who was not a VAT payer on the
//! date of the supply (a tax invoice of type 02). ПКУ п. 192.2 абз. 2: «Зменшення суми податкових
//! зобов'язань платника податку - постачальника в разі зміни суми компенсації вартості
//! товарів/послуг, наданих особам, що не були платниками цього податку на дату такого постачання,
//! дозволяється лише при поверненні раніше поставлених товарів у власність постачальника з наданням
//! отримувачу повної грошової компенсації їх вартості, у тому числі при перегляді цін, пов'язаних з
//! гарантійною заміною товарів або низькоякісних товарів відповідно до закону або договору».
//! «У тому числі» belongs to the return: a revision of the price for low quality without the return
//! of the goods does not lower the liabilities either.
//!
//! So such an adjustment, drawn up by hand, books nothing and stays out of the return, registered or
//! not; the program itself never draws one up. A return has its own reason («Повернення товарів»).

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::posting::BoundedReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use super::{TaxAdjustmentHeader, decrease_registered_on, is_decrease};
use crate::invoices::documents::common::draft_of_ref;
use crate::invoices::documents::tax_invoice::TaxInvoice;
use crate::model::changed_rules::NON_PAYER_PRICE_DECREASE;
use crate::model::codes::AdjustmentReason;
use crate::model::reasons::ReasonType;
use crate::rules::VatNotice;
use crate::vat_return::queries::declaration::decrease_declared_on;

const H: <TaxAdjustmentHeader as FieldSet>::Ids = TaxAdjustmentHeader::F;

/// Whether `doc` lowers the price or the volume of a supply to a non-payer without a return.
fn is_price_decrease(ctx: &dyn BoundedReads, doc: &Document) -> Result<bool> {
    let reason = doc.header.read(H.reason)?;
    if !is_decrease(doc)?
        || !matches!(
            reason,
            Some(AdjustmentReason::Price | AdjustmentReason::Qty)
        )
    {
        return Ok(false);
    }
    let Some(ti) = doc.header.read(H.tax_invoice)? else {
        return Ok(false);
    };
    Ok(draft_of_ref::<TaxInvoice>(ctx, ti.r())?
        .is_some_and(|invoice| invoice.header.reason_type == Some(ReasonType::NonPayer)))
}

/// Whether the adjustment `doc` leaves the liabilities as they are: a decrease of the price to a
/// non-payer whose period of the return follows the rule ([`NON_PAYER_PRICE_DECREASE`]).
pub(super) fn keeps_liabilities(ctx: &dyn PostingReads, doc: &Document) -> Result<bool> {
    if !is_price_decrease(ctx, doc)? {
        return Ok(false);
    }
    let of_return = match decrease_registered_on(ctx, doc)? {
        Some(on) => decrease_declared_on(ctx, doc, on)?,
        None => doc.date,
    };
    acts_on(ctx, &doc.org, &NON_PAYER_PRICE_DECREASE, of_return)
}

/// Says that such an adjustment does not lower the liabilities.
pub(super) fn warning(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Notice>> {
    if !is_price_decrease(ctx, doc)? {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        VatNotice::NonPayerDecrease,
        FieldError::new(
            H.reason.name(),
            "Покупець не був платником ПДВ на дату постачання (ПН типу 02): зміна ціни чи обсягу без повернення товару податкових зобов'язань не зменшує, і через низьку якість теж — лише повернення товару з повною грошовою компенсацією його вартості (п. 192.2 ПКУ). Проводок за таким розрахунком немає, у декларацію він не входить. Якщо товар повернуто, оберіть причину «Повернення товарів»",
        ),
    )))
}
