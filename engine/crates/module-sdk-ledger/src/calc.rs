//! Calculators of derived movements ("two layers of movements")

// surface: A calculator known by a type
pub use engine::calc::CalculatorKind;
// surface: The default of `Calculator::verify`, for a calculator that adds to it, and what it
// returns
pub use engine::calc::{CalcDifference, verify_full};
// surface: What a calculator keeps of the rows that a repost removes (`Calculator::before_repost`)
pub use engine::calc::KeptRows;
