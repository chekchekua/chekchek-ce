//! The rules of the VAT that a release changed and that a database of an earlier release takes up
//! from the first period not closed and not filed ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::kernel::dates::OPEN_END;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed, changed_after, given_through};
use module_sdk_ledger::vat::advance_lots::PRICE_INCREASE_TWO_ADJUSTMENTS;
use module_sdk_ledger::vat::compensated::{
    LOSS_BY_PURCHASES, LOSS_VAT_ACCOUNT, PRODUCT_BASE_BY_PURCHASES,
};
use module_sdk_ledger::vat::goods_vat::GOODS_VAT_BY_ROWS;
use module_sdk_ledger::vat::payment::{
    ADVANCE_MOVE_CHANGES_SUBJECT, INVOICE_BEFORE_REGISTRATION, OVERPAYMENT_CREDITED_BY_HAND,
};

/// Line 15 for a decrease of the price in the month of the decrease. Formerly only a
/// return of goods and a refund of a prepayment gave line 15, and a decrease of the price was line
/// 14 of the month the supplier's adjustment was registered in.
pub const PRICE_DECREASE_LINE_15: ChangedRule = ChangedRule {
    code: "vat.price_decrease_line_15",
    change: "зменшення ціни постачальником показує рядок 15 декларації з ПДВ за місяць зменшення",
    given_in: &[GivenIn::VatReturn],
};

/// Line 15 takes the credit of the tax invoice of the returned goods, whatever other supplies of
/// the contract have no invoice. Formerly such a supply made up for the returned goods, and line 15
/// was less by it or blank.
pub const LINE_15_BY_SUPPLIES: ChangedRule = ChangedRule {
    code: "vat.line_15_by_supplies",
    change: "рядок 15 декларації з ПДВ бере кредит податкової накладної саме повернених товарів, а не інших поставок договору",
    given_in: &[GivenIn::VatReturn],
};

/// The liabilities of ст. 199 ПКУ on a non-current asset in its cost (НП(С)БО 7 п. 8).
/// Formerly they were always Дт 949.
pub const ASSET_LIABILITY_IN_COST: ChangedRule = ChangedRule {
    code: "vat.asset_liability_in_cost",
    change: "податкові зобов'язання за ст. 199 ПКУ на необоротний актив входять у його вартість, а не у витрати (рахунок 949)",
    given_in: &[GivenIn::VatReturn],
};

/// The lines of the return that the adjustments of the export and the imported goods without VAT go
/// to: 7.1.1 (of 7.1), 7.2.1–7.2.3 and 11.4 (Порядок № 21 розд. V п. 3 пп. 8, п. 4 пп. 1). Formerly
/// every such adjustment was in line 7.1, and lines 7.1.1 and 11.4 stayed blank.
pub const EXPORT_ADJUSTMENT_LINES: ChangedRule = ChangedRule {
    code: "vat.export_adjustment_lines",
    change: "коригування експорту й імпорту розподіляються за рядками 7.1.1, 7.2.1–7.2.3 і 11.4 декларації з ПДВ",
    given_in: &[GivenIn::VatReturn],
};

/// The day of the filing of a return, which line 14 or line 15 depends on, is the one of the receipt
/// or of the accountant's mark. Formerly the latest file exported by the deadline gave it.
pub const RETURN_FILING_DAY: ChangedRule = ChangedRule {
    code: "vat.return_filing_day",
    change: "рядок 14 чи 15 декларації з ПДВ залежить від дня квитанції або позначки «подано», а не від дня вивантаження файла",
    given_in: &[GivenIn::VatReturn],
};

/// The credit that a written-off payable takes with it is that of the supplies not paid for: a
/// supply without a registered tax invoice bore none. Formerly the debt of such a supply fell on
/// the tax invoices of the other supplies of the contract, paid ones too.
pub const WRITE_OFF_BY_SUPPLIES: ChangedRule = ChangedRule {
    code: "vat.write_off_by_supplies",
    change: "списаний борг постачальникові зменшує податковий кредит лише за неоплаченими поставками",
    given_in: &[GivenIn::VatReturn],
};

/// An adjustment that lowers the price for a buyer who is not a VAT payer does not lower the
/// liabilities (п. 192.2 ПКУ). Formerly the program only warned, and the registered adjustment
/// lowered them.
pub const NON_PAYER_PRICE_DECREASE: ChangedRule = ChangedRule {
    code: "vat.non_payer_price_decrease",
    change: "зниження ціни покупцеві, який не є платником ПДВ, не зменшує податкових зобов'язань (п. 192.2 ПКУ)",
    given_in: &[GivenIn::VatReturn],
};

/// Line 10.4 takes a purchase without VAT from a VAT payer by its receipt (Порядок № 21 розд. V п. 4
/// пп. 1). Formerly only the supplier's tax invoice gave the volume.
pub const UNTAXED_PURCHASES_BY_RECEIPTS: ChangedRule = ChangedRule {
    code: "vat.untaxed_purchases_by_receipts",
    change: "придбання без ПДВ у платника ПДВ потрапляє в рядок 10.4 декларації за надходженням, без податкової накладної",
    given_in: &[GivenIn::VatReturn],
};

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // The lines of the return and the liabilities it takes from the documents.
    changed(m, &PRICE_DECREASE_LINE_15);
    changed(m, &LINE_15_BY_SUPPLIES);
    changed(m, &ASSET_LIABILITY_IN_COST);
    changed(m, &EXPORT_ADJUSTMENT_LINES);
    changed(m, &RETURN_FILING_DAY);
    changed(m, &WRITE_OFF_BY_SUPPLIES);
    changed(m, &NON_PAYER_PRICE_DECREASE);
    changed(m, &UNTAXED_PURCHASES_BY_RECEIPTS);

    // The first event and the base of a supply.
    changed(m, &GOODS_VAT_BY_ROWS);
    changed(m, &ADVANCE_MOVE_CHANGES_SUBJECT);
    changed(m, &OVERPAYMENT_CREDITED_BY_HAND);
    changed(m, &INVOICE_BEFORE_REGISTRATION);
    changed_after(m, &PRICE_INCREASE_TWO_ADJUSTMENTS, increases_through);
    changed(m, &PRODUCT_BASE_BY_PURCHASES);
    changed(m, &LOSS_BY_PURCHASES);
    changed(m, &LOSS_VAT_ACCOUNT);
}

/// The last day an increase of the price keeps its one adjustment: the last posted one of the
/// earlier release, whose entries and tax documents stay as they were made, or the last return
/// given.
fn increases_through(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    use crate::invoices::queries::first_event::{self, Direction};
    let end = MomentBound::end_of_day(OPEN_END);
    let last = first_event::load(ctx, org, Direction::Out, end, None)?
        .values()
        .flatten()
        .filter(|e| e.adjusts.is_some())
        .map(|e| e.moment.date)
        .max();
    Ok(last.max(given_through(
        ctx,
        org,
        PRICE_INCREASE_TWO_ADJUSTMENTS.given_in,
    )?))
}
