//! The production calendar and the deadlines of a declaration

// surface: Calendar days in `from..=to` (0 when `to < from`)
pub use engine::calendar::calendar_days_between;
// surface: The deadlines for filing a declaration and paying its tax
pub use engine::calendar::FilingDeadlines;
// surface: The base reporting period of a declaration under п. 49.18 ПКУ, which decides how many
// days there are to file it
pub use engine::calendar::FilingPeriod;
// surface: The core's production calendar, built from the norms of a database
pub use engine::calendar::NormCalendar;
// surface: The day from which the 10 calendar days of payment after the filing deadline are counted
// (п. 57.1 абз. 1 ПКУ
pub use engine::calendar::PaymentCount;
// surface: A row of a Держстат calendar for submitting its forms (one version per submission year,
// a list norm of the module that owns the forms, `payroll.stat_deadline_calendar`)
pub use engine::calendar::StatCalendarRow;
