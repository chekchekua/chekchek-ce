//! The run of «Сформувати ПН» draws up the tax invoices of our supplies only. The tax invoice of the
//! recipient of a nonresident's services (type 14) is drawn up «на підставі» the act or the
//! payment, so the run names the payments of the month that have none (п. 187.8, 208.2 ПКУ).

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::Generator;
use crate::invoices::documents::tax_invoice::by_hand;
use crate::invoices::queries::nonresident_prepayment;
use crate::model::rates::money;
use crate::rules::VatRunNotice;

impl Generator<'_, '_> {
    /// Warns about each payment for the services of a nonresident without its tax invoice.
    pub(super) fn uncharged_payments(&mut self, period: Period) -> Result<()> {
        let list = nonresident_prepayment::uncharged(
            &self.ctx.read(),
            &self.org,
            Some(period.first_day()),
            Some(period.last_day()),
        )?;
        for p in list.iter().filter(|p| p.services) {
            self.result.warnings.put(Notice::new(
                VatRunNotice::ReverseChargeNotDrawnUp,
                format!(
                    "Оплата нерезиденту «{}» на {} — перша подія за послугами, а податкової накладної отримувача (тип 14) немає: складіть її на підставі оплати, ПДВ {} (п. 187.8, 208.2 ПКУ)",
                    self.ctx.repr(&p.payment.id.to_string())?,
                    money(p.base),
                    money(p.vat)
                ),
            ));
        }
        Ok(())
    }

    /// Warns about the liabilities of п. 198.5, ст. 199 ПКУ that manual operations charge: the run
    /// has no event to draw up their tax invoice by.
    pub(super) fn manual_liabilities(&mut self, period: Period) -> Result<()> {
        if let Some(found) = by_hand::uninvoiced(&self.ctx.read(), &self.org, period)? {
            let text = found.text(&self.ctx.read())?;
            self.result.warnings.put(Notice::new(
                VatRunNotice::ManualLiabilityWithoutInvoice,
                format!("{text}. {}", by_hand::DRAW_UP),
            ));
        }
        Ok(())
    }
}
