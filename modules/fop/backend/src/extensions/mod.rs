//! What the module adds to other modules' documents, chosen by their capabilities: never by another
//! module's code and never on every type (`"*"`).
//!
//! * [`money_receipts`] — the warnings for a FOP when money is received into a bank account or a
//!   cash desk: the group's income limit and an activity outside the register;
//! * [`hire`] — the limit of the employees of groups 1–2 on a hire;
//! * [`supplier_payment`] — what a payment to a supplier is for, on the payment of an entrepreneur on
//!   the general system;
//! * [`vat_payment`] — the month that a payment of ПДВ is for, on the same entrepreneur's payment;
//! * [`tax_status`] — the single tax payer's part of the core's «Податковий статус»;
//! * [`tax_card`] — the account on the card of a tax of the module, by the kind of the payment.

pub mod hire;
pub mod money_receipts;
pub mod supplier_payment;
pub mod tax_card;
pub mod tax_status;
pub mod vat_payment;
