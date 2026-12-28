//! The module's documents: one folder per document with its metadata, checks, posting and print
//! form.

pub mod agent_stock_writeoff;
pub mod codes;
pub(crate) mod committent;
pub mod committent_report;
pub mod common;
pub mod consignment_report;
pub mod consignment_return;
pub mod consignment_transfer;
pub(crate) mod derived;
pub mod goods_receipt;
pub mod goods_return;
pub mod goods_sale;
pub(crate) mod held_stock;
mod lines;
pub mod min_base;
pub mod processing_receipt;
pub mod processing_return;
pub mod processing_transfer;
pub(crate) mod remainder;
pub mod tolling_receipt;
pub mod tolling_report;

pub use codes::*;

use module_sdk_ledger::ModuleBuilder;

/// Registers the document types with their print forms, in the order of the menu.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    derived::register(m);
    consignment_transfer::register(m);
    consignment_report::register(m);
    consignment_return::register(m);
    processing_transfer::register(m);
    processing_receipt::register(m);
    processing_return::register(m);
    agent_stock_writeoff::register(m);
    tolling_receipt::register(m);
    tolling_report::register(m);
    goods_receipt::register(m);
    goods_sale::register(m);
    committent_report::register(m);
    goods_return::register(m);
}
