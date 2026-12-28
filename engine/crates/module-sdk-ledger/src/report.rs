//! The reports: the framework and the reports of the core a module opens or reads

// surface: The parameters of «Аналіз рахунку»
pub use engine::accounting::reports::AccountAnalysisParams;
// surface: Картка рахунку з наростаючим сальдо
pub use engine::accounting::reports::AccountCard;
// surface: The parameters of «Картка рахунку»
pub use engine::accounting::reports::AccountCardParams;
// surface: The «Деталізація 1–3» params of a report
pub use engine::accounting::reports::DetailParams;
// surface: Оборотно-сальдова відомість
pub use engine::accounting::reports::TrialBalance;
// surface: The parameters of «Оборотно-сальдова відомість»
pub use engine::accounting::reports::TrialBalanceParams;
// surface: «Березень 2025»
pub use engine::report::month_label;
// surface: Converts report params into an object
pub use engine::report::params_object;
// surface: Standard params of period reports
pub use engine::report::period_params;
// surface: «01.01.2026–31.03.2026»
pub use engine::report::period_subtitle;
// surface: JSON with the standard params `{org, from, to}` plus extras
pub use engine::report::std_params;
// surface: Аналіз рахунку: обороти з кореспондуючими рахунками
pub use engine::report::AccountAnalysis;
// surface: Conditional formatting of a row or a cell: the client picks colours for the light and
// the dark theme, PDF and XLSX use fixed colours
pub use engine::report::CellStyle;
// surface: A report column with values of `T` (`ColumnValue`, which gives the column its type)
pub use engine::report::ColumnKey;
// surface: The type of a report column: the codes that `Column::col_type` takes, so no column type
// is written by hand (`#[column(kind = ColumnKind::Text)]`, `Column::of_kind`)
pub use engine::report::ColumnKind;
// surface: Результат проведення документа: проводки і рухи регістрів
pub use engine::report::DocumentMovements;
// surface: Drill-down target of a cell
pub use engine::report::Drill;
// surface: Typed access to report params
pub use engine::report::Params;
// surface: The organization and the period of a report (`report::period_params`)
pub use engine::report::PeriodParams;

/// The parameters of the base reports as structures
pub mod params {
    // surface: The parameters of a call of a report: an object (or none), read as the structure `P`
    pub use engine::accounting::reports::params::read;
}
