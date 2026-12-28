//! Reads and computations over the data that several parts of the module share (closing steps,
//! reports, use cases, the print form and the tax form): the income book, ЄСВ, the fixed tax of
//! groups 1–2, the general system, the limit, the minimum tax
//! liability of agricultural land, the declaration, payments, the tax calendar and the
//! employees.

pub mod activity;
pub mod agent_money;
pub mod commission_twice;
pub mod council_rate;
pub mod customer_deals;
pub mod declaration;
pub mod esv;
pub(crate) mod esv_debt;
pub mod fixed_month;
pub mod general;
pub mod goods_cost;
pub mod goods_movements;
pub mod goods_stock;
pub mod goods_stock_sheet;
pub mod income;
pub mod limit;
pub mod method_change;
pub mod minimum_tax;
pub mod obligations;
pub mod opening;
pub mod paid_taxes;
pub mod payments;
pub mod prior_refunds;
pub mod staff;
pub mod supplier_deals;
pub mod tax_transition;
pub mod uncovered_correction;
