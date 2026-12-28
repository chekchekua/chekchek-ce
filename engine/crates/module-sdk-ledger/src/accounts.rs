//! The chart of accounts: the model of an account and the built-in chart of Наказ 291

// surface: An account of the chart described in code: its code and, in `K`, its subconto kinds in
// order (`Analytics`: `()`, `(Counterparty, Option<Contract>)`, …)
pub use engine::accounting::chart::ChartAccount;
// surface: The built-in chart of accounts (Наказ 291) as `Account` values
pub use engine::accounts::chart_291;
// surface: An account of the chart
pub use engine::accounts::Account;
// surface: Account kind: active, passive, active-passive
pub use engine::accounts::AccountKind;
// surface: The whole chart loaded in memory, with tree navigation
pub use engine::accounts::Chart;
// surface: A change a module makes to the standard chart the core seeds: the module adds what its
// analytics need to an account of the core instead of editing the built-in chart
pub use engine::accounts::ChartPatch;

/// The codes and names of the accounts and sub-accounts of Інструкція № 291 (наказ Мінфіну від
/// 30.11.1999 № 291), as kept in `engine/crates/engine/data/chart-291.yaml`, compiled in here
pub mod instruction291 {
    // surface: 379 «Розрахунки за операціями з деривативами» (Інструкція № 291): a sub-account of
    // 37 that the program does not seed
    pub use engine::accounting::chart::instruction291::DERIVATIVES;
}
