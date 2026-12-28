//! Numbers and dates in messages for the user (errors, warnings, closing diagnostics): the only
//! place for the Ukrainian format, `engine::format::…`

// surface: Amount `1 234,50` (always two decimals; `-1 234,50` for negative amounts)
pub use engine::format::amount;
// surface: an amount in a message with every digit it has
pub use engine::format::amount_exact;
// surface: `amount_exact` with no-break spaces: `1 023,255813…`
pub use engine::format::amount_exact_nbsp;
// surface: An amount with no-break spaces between the groups of digits: `1 200,50`
pub use engine::format::amount_nbsp;
// surface: Date `15.03.2026`
pub use engine::format::date;
// surface: An amount in hryvnias: `54 300,00 грн`
pub use engine::format::money;
// surface: An amount in hryvnias with no-break spaces: `1 200,50 грн`
pub use engine::format::money_nbsp;
// surface: Month in the genitive case: «листопада 2025» (for «з листопада 2025»)
pub use engine::format::period_genitive;
// surface: Capitalized Ukrainian month label: «Березень 2026»
pub use engine::format::period_title;
// surface: Price with 2 to 4 decimals: `10,25`, `10,1234`, `1 200,00`
pub use engine::format::price;
// surface: Quantity with up to 3 decimals and no trailing zeros: `2`, `1,5`, `1 200,125`
pub use engine::format::qty;
// surface: An exchange rate with a decimal comma: `41,2500`
pub use engine::format::rate;
// surface: The Roman numeral for `n` from 1 to 12, used to number the sections and summary rows of
// forms (the tax invoice, «Розділ III»); `None` outside that range
pub use engine::format::roman;
