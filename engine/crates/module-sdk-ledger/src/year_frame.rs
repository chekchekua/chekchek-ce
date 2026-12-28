//! The frame of a reporting year

// surface: Whether the entry is an opening balance: one of its sides is the auxiliary account 00
// «введення залишків»
pub use engine::year_frame::is_opening_entry;
// surface: The side of an opening entry (`is_opening_entry`); `None` if it is a movement
pub use engine::year_frame::opening_side;
// surface: What the provider answers for a year
pub use engine::year_frame::CategoryAnswer;
// surface: The port for the category of a year (`Optional`; mod-statements provides it)
pub use engine::year_frame::CategoryOfYear;
// surface: Where the category of a year comes from
pub use engine::year_frame::CategorySource;
// surface: The movement reads on every context that reads the books (`ctx.movement_turnovers(…)`)
pub use engine::year_frame::MovementReads;
// surface: The side of the account an opening entry entered its balance on
pub use engine::year_frame::OpeningSide;
// surface: The data «до початку обліку» of a year, from every source
pub use engine::year_frame::PreStartData;
// surface: A piece of the data «до початку обліку» entered for the year
pub use engine::year_frame::PreStartEntry;
// surface: What a piece of the data «до початку обліку» is
pub use engine::year_frame::PreStartPart;
// surface: The port for a module's data «до початку обліку» (`Many`)
pub use engine::year_frame::PreStartSource;
// surface: A figure of the appendix РІ or АМ of the profit tax return before the start of the
// books
pub use engine::year_frame::PreStartTaxDifference;
// surface: Which figure of the previous year
pub use engine::year_frame::PriorColumn;
// surface: The port for the figures of the previous year (`Optional`; mod-statements provides it)
pub use engine::year_frame::PriorYear;
// surface: The frame of a reporting year of an organization
pub use engine::year_frame::YearFrame;

/// The category of an enterprise and its set of financial statements for a year
pub mod category {
    // surface: Whether `org` compiles only the annual balance in `year`
    pub use engine::year_frame::category::annual_balance_only;
    // surface: The category of `org` for `year`; in an application without the provider, nothing is
    // known
    pub use engine::year_frame::category::of_year;
}

/// The figures of the previous year with their source
pub mod prior_year {
    // surface: The previous year's figure of line `line` of form `form` for `frame` (see
    // `PriorYear::figure`); `None` if the program does not know it or no module provides the port
    pub use engine::year_frame::prior_year::figure;
}
