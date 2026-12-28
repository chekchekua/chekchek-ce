//! The documents of the core: the opening balances, the manual operation, the start of the year

// surface: The reports for the year `year` that the income and expenses from 1 January complete,
// used as the subject of «… лише місяці обліку в програмі» in the warnings about turnovers not
// entered (the wizard «Нова організація», the migration from BAS)
pub use engine::core_docs::year_reports_cover;
// surface: A row of «Залишки по рахунках»: an account with its subconto and its balance
pub use engine::core_docs::AccountLine;
// surface: A row of «Рух коштів»: money received and paid on a cash flow item before the start of
// the books (НП(С)БО 1, form № 3; the card of the item gives its lines)
pub use engine::core_docs::CashFlowLine;
// surface: The kind of a money row: a bank account or a cash desk (the dimension `kind` of `cash`,
// `HolderKind`)
pub use engine::core_docs::CashKind;
// surface: A row of «Грошові кошти»
pub use engine::core_docs::CashLine;
// surface: A row of «Проводки»
pub use engine::core_docs::EntryLine;
// surface: The lines of form № 4 where a change of equity before the start of the books is entered
// (НП(С)БО 5 «Звіт про власний капітал», the lines of form № 4, НП(С)БО 1 додаток 1)
pub use engine::core_docs::EquityChangeLine;
// surface: The columns of form № 4
pub use engine::core_docs::EquityColumn;
// surface: A row of «Власний капітал»: a change of equity by a line and a column of form № 4
pub use engine::core_docs::EquityLine;
// surface: «Ручна операція»
pub use engine::core_docs::ManualOperation;
// surface: The table parts of «Ручна операція»
pub use engine::core_docs::ManualOperationTables;
// surface: The tab of a register derived from its ledger mirror (see the module documentation)
pub use engine::core_docs::MirrorOpening;
// surface: «Введення залишків»
pub use engine::core_docs::OpeningBalance;
// surface: The table parts of «Введення залишків» (the tabs of the modules follow them,
// `opening_contributor::add_tabs`)
pub use engine::core_docs::OpeningBalanceTables;
// surface: The extension point of the «Введення залишків» tabs (`Many`): a module contributes the
// tab of its register; `build` adds the tables in contribution order
pub use engine::core_docs::OpeningContributors;
// surface: The side of a settlement balance
pub use engine::core_docs::OpeningSide;
// surface: «Обороти до початку обліку»
pub use engine::core_docs::PreStartTurnovers;
// surface: The table parts of «Обороти до початку обліку»
pub use engine::core_docs::PreStartTurnoversTables;
// surface: A row of «Розрахунки з контрагентами»
pub use engine::core_docs::SettlementLine;
// surface: A row of «Товари»
pub use engine::core_docs::StockLine;
// surface: The figure of the appendix РІ or АМ that the months before the start of the books bring
// in
pub use engine::core_docs::TaxDifferenceKind;
// surface: A row of «Доходи й витрати»: an account of classes 7–9 and its turnovers before the
// start of the books
pub use engine::core_docs::TurnoverLine;
// surface: Auxiliary account for opening balances
pub use engine::core_docs::OPENING_ACCOUNT;

/// The port `OpeningContributor` (service `opening`): a tab of «Введення залишків»
/// (`opening_balance`) for a register of a module, without changing the core
pub mod opening_contributor {
    // surface: Code of the document the tabs are added to
    pub use engine::core_docs::opening_contributor::OPENING_BALANCE;
}
