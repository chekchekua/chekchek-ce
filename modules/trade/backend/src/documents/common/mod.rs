//! Shared building blocks of trade documents, one file per concern:
//!
//! * [`vat`]: VAT modes of documents, the VAT payer and residency checks, export, warnings;
//! * [`vat_lines`]: line amounts and the rows prepared for posting (UAH allocation);
//! * [`vat_events`]: the VAT events of a document per rate;
//! * [`rows`]: row checks and the recalculation of trade tables;
//! * [`buyer_advance`]: the VAT of the buyer's advance that a supply closes on 643;
//! * [`basis`]: the rows of a document from the base document chosen in a header field;
//! * [`invoice_rest`]: the rows of an invoice left for the next document on its basis;
//! * [`returns`]: copying rows and headers, the returnable quantities, and the rows and checks of a
//!   return against its base document;
//! * [`cost_objects`]: the cost objects of the service rows of a sale;
//! * [`party_change`]: what the documents that replace a party to an obligation share;
//! * [`collect`]: gathering the messages of a validation error with the other errors.
//!
//! What every module shares lives in the accounting core instead: the VAT rate codes, basis points
//! and VAT of an amount (`module_sdk_ledger::vat`), the VAT payer status of the organization
//! (`ctx.is_vat_payer`, `ctx.tax_profile`), the format of numbers in messages
//! (`module_sdk_ledger::format`); the counterparty and contract of a document, the side of
//! settlements, the balance of a contract, the advance offset, the part of a return that exceeds
//! the debt, the exchange difference of a return and the settlements movement
//! (`module_sdk_ledger::settlements`), the contract currency and its conversion
//! (`module_sdk_ledger::fx`). The names trade uses stay reachable as `crate::documents::common::…`.

pub mod basis;
pub(crate) mod buyer_advance;
pub(crate) mod cost_objects;
pub mod due_date;
pub(crate) mod equivalent;
pub mod header;
pub(crate) mod invoice_rest;
pub(crate) mod limitation;
pub mod party_change;
pub mod priced;
pub mod returns;
pub mod rows;
pub mod service_revenue;
pub mod vat;
pub mod vat_events;
pub mod vat_lines;

use module_sdk_ledger::kernel::{CurAmount, Valued};
use module_sdk_ledger::prelude::{Amount, Error, FieldError, Result};

pub(crate) use buyer_advance::{
    LoweredSupply, TaxedSupply, close_buyer_advance, credited_advance, single_rate, subs_643,
    surcharge_vat,
};
pub(crate) use cost_objects::{cost_objects, cost_objects_not_posted, places, split_of};
pub use due_date::*;
pub use header::{TradeHeader, required_counterparty};
pub use module_sdk_ledger::fx::currency_of as contract_currency;
pub use module_sdk_ledger::fx::{DocumentValuation, deal_rate};
pub use module_sdk_ledger::settlements::{
    Balance, Deal, SettlementMove, Side, advance_offset_in, balance as settlement_balance,
    excess_over_debt, load_deal, offset_advance_valued, return_excess_in, with_cur,
};
pub use priced::{
    Priced, contract_price, priced_lines, priced_read_lines, refuse_free_rows, refuse_free_rows_but,
};
pub use returns::*;
pub use rows::*;
pub use service_revenue::*;
pub use vat::*;
pub use vat_events::*;
pub use vat_lines::*;

/// Table of goods.
pub const GOODS: &str = "goods";
/// Table of services.
pub const SERVICES: &str = "services";

/// Hryvnia currency code.
pub const UAH: &str = module_sdk_ledger::fx::UAH;

/// Hidden header field: the document is in the foreign currency of its contract. Shows the
/// read-only «Валюта договору» and «Курс НБУ».
pub const FOREIGN_CURRENCY: &str = "foreignCurrency";
/// Hidden header field: the code of the contract currency (`USD`), for the totals line.
pub const CURRENCY_CODE: &str = "currencyCode";

/// Appends the messages of a validation error to `errors`; other errors are returned.
pub fn collect<T>(errors: &mut Vec<FieldError>, r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(Error::Validation { messages }) => {
            errors.extend(messages);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Marks `m` (the `settlements` movement of a return or a decrease of the price) as settling the
/// debt of a currency contract at its hryvnias on the date of the document. By this declaration
/// (`module_sdk_ledger::fx::debt::DebtValue::Rate`) the calculator `fx_settlement` books the
/// exchange difference of the settled part (НП(С)БО 21 п. 7–8). A hryvnia contract has none.
pub fn settles_at_rate(
    deal: &Deal,
    m: module_sdk_ledger::registers::RegMovement,
) -> module_sdk_ledger::registers::RegMovement {
    if deal.foreign() {
        module_sdk_ledger::fx::debt::DebtValue::Rate.stamp(m)
    } else {
        m
    }
}

/// An amount in the currency of a contract with its hryvnias (for a hryvnia contract, the hryvnias
/// themselves).
pub fn valued(cur: CurAmount, uah: Amount) -> Valued {
    Valued::new(cur, uah).unwrap_or_else(|| Valued::in_uah(uah))
}
