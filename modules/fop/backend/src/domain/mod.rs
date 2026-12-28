//! Pure rules and arithmetic of the module without `ctx`, with unit tests next to them: the
//! deadlines, the classification of money movements, the parts of an income under the limit, the
//! reporting periods and the rows of the declaration, ЄСВ за себе, the taxes that are an
//! expense, the activities of group 1.

pub mod agent_income;
pub mod buyer_money;
pub mod calendar;
pub mod classify;
pub mod commission_income;
pub mod decl_period;
pub mod declaration;
pub mod esv;
pub mod goods_expense;
pub mod group_activity;
pub mod income_split;
pub mod lease_depreciation;
pub mod lots;
pub mod payment_matching;
pub mod tax_expense;
pub mod tax_transition;
