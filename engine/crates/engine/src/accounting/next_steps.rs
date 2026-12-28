//! The next steps in the books (`crate::document::next_steps`): the document an accountant enters
//! after another one, «на підставі» it. A row names both documents by their capabilities
//! ([`Cap`]), so a module joins by declaring what its documents are.
//!
//! The rows of the VAT documents only offer them. Whether the law asks for one on the document at
//! hand (the first event, the payer, the money given back) is the answer of the VAT module.

use crate::accounting::caps::Cap;
use crate::cash::HolderKind;
use crate::platform::app::CoreBuilder;
use crate::platform::document::next_steps::{NextStep, NextSteps};
use crate::platform::meta::capabilities::Capability;
use crate::settlements::Side;

/// The money received and paid, of a bank account before a cash desk: most settlements are made by
/// a payment instruction.
const RECEIPTS: [(&str, Cap); 2] = [
    ("bank", Cap::MoneyReceipt(HolderKind::Bank)),
    ("cash", Cap::MoneyReceipt(HolderKind::Cash)),
];
const PAYMENTS: [(&str, Cap); 2] = [
    ("bank", Cap::MoneyPayment(HolderKind::Bank)),
    ("cash", Cap::MoneyPayment(HolderKind::Cash)),
];

/// The rows, in the order of the menu: the money first, the step of every day, then the tax
/// document.
fn rows() -> Vec<NextStep> {
    let mut out = Vec::new();

    let mut money = |code: [&'static str; 2],
                     after: Capability,
                     holders: [(&str, Cap); 2],
                     because: &'static str| {
        for (code, (_, step)) in code.into_iter().zip(holders) {
            out.push(NextStep {
                code,
                after: after.clone(),
                step: step.into(),
                because,
            });
        }
    };

    money(
        ["sale_paid_by_bank", "sale_paid_in_cash"],
        Cap::Supply(Side::Customer).into(),
        RECEIPTS,
        "the buyer pays the debt of the sale (account 36)",
    );

    money(
        ["purchase_paid_by_bank", "purchase_paid_in_cash"],
        Cap::Supply(Side::Supplier).into(),
        PAYMENTS,
        "the debt to the supplier is paid (account 63)",
    );

    money(
        ["return_refunded_by_bank", "return_refunded_in_cash"],
        Cap::SupplyReturn(Side::Customer).into(),
        PAYMENTS,
        "the money for the returned goods is given back to the buyer",
    );

    money(
        [
            "purchase_return_refunded_by_bank",
            "purchase_return_refunded_in_cash",
        ],
        Cap::SupplyReturn(Side::Supplier).into(),
        RECEIPTS,
        "the supplier gives back the money for the returned goods",
    );

    money(
        ["asset_sale_paid_by_bank", "asset_sale_paid_in_cash"],
        Cap::AssetSale.into(),
        RECEIPTS,
        "the buyer of the asset pays (account 36 or 377)",
    );

    out.extend(tax_documents());
    out.push(NextStep {
        code: "withdrawn_cash_received",
        after: Cap::MoneyPayment(HolderKind::Bank).into(),
        step: Cap::MoneyReceipt(HolderKind::Cash).into(),
        because: "the cash taken from the bank is received by a receipt cash order (Положення НБУ № 148)",
    });

    out
}

fn tax_documents() -> Vec<NextStep> {
    let step = |code, after: Capability, step: Cap, because| NextStep {
        code,
        after,
        step: step.into(),
        because,
    };
    vec![
        step(
            "first_event_tax_invoice",
            Cap::VatFirstEvent(Side::Customer).into(),
            Cap::TaxInvoice(Side::Customer),
            "the seller draws up a tax invoice on the first event (п. 187.1, 201.1 ПКУ)",
        ),
        step(
            "purchase_incoming_tax_invoice",
            Cap::Supply(Side::Supplier).into(),
            Cap::TaxInvoice(Side::Supplier),
            "the tax invoice of the supplier gives the tax credit (п. 198.6 ПКУ)",
        ),
        step(
            "advance_incoming_tax_invoice",
            Cap::MoneyPayment(HolderKind::Bank).into(),
            Cap::TaxInvoice(Side::Supplier),
            "a prepayment is the first event of the buyer, too (п. 198.2 ПКУ)",
        ),
        step(
            "cash_advance_incoming_tax_invoice",
            Cap::MoneyPayment(HolderKind::Cash).into(),
            Cap::TaxInvoice(Side::Supplier),
            "a prepayment is the first event of the buyer, too (п. 198.2 ПКУ)",
        ),
        step(
            "return_adjustment",
            Cap::SupplyReturn(Side::Customer).into(),
            Cap::VatAdjustment(Side::Customer),
            "the seller adjusts the tax invoice after a return (п. 192.1 ПКУ)",
        ),
        step(
            "price_change_adjustment",
            Cap::SupplyPriceChange(Side::Customer).into(),
            Cap::VatAdjustment(Side::Customer),
            "the seller adjusts the tax invoice after a change of the price (п. 192.1 ПКУ)",
        ),
        step(
            "refund_adjustment",
            Cap::MoneyPayment(HolderKind::Bank).into(),
            Cap::VatAdjustment(Side::Customer),
            "the seller adjusts the tax invoice after a refund (п. 192.1 ПКУ)",
        ),
        step(
            "cash_refund_adjustment",
            Cap::MoneyPayment(HolderKind::Cash).into(),
            Cap::VatAdjustment(Side::Customer),
            "the seller adjusts the tax invoice after a refund (п. 192.1 ПКУ)",
        ),
        step(
            "purchase_return_adjustment",
            Cap::SupplyReturn(Side::Supplier).into(),
            Cap::VatAdjustment(Side::Supplier),
            "the adjustment of the supplier reduces the tax credit (п. 192.1 ПКУ)",
        ),
        step(
            "purchase_price_change_adjustment",
            Cap::SupplyPriceChange(Side::Supplier).into(),
            Cap::VatAdjustment(Side::Supplier),
            "the adjustment of the supplier changes the tax credit (п. 192.1 ПКУ)",
        ),
    ]
}

/// Adds the rows to the table.
pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    for row in rows() {
        app.contribute::<NextSteps>(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_a_name_of_its_own() {
        let mut names: Vec<&str> = rows().iter().map(|r| r.code).collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all);
    }
}
