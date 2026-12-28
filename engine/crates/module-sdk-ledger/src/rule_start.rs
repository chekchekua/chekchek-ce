//! From what day a changed accounting rule acts in a database made by an earlier release

// surface: Whether the new `rule` acts for `org` on `date` (`fixed_through`)
pub use engine::rule_start::acts_on;
// surface: Registers a changed rule with the seeder of its start: the former rule stays through the
// last day closed, locked or given in the reports of the rule
pub use engine::rule_start::changed;
// surface: `changed` of a rule with a last day of its own
pub use engine::rule_start::changed_after;
// surface: Registers a changed rule whose start is not recorded any more
pub use engine::rule_start::changed_formerly;
// surface: The last day on which `org` keeps the former `rule`
pub use engine::rule_start::fixed_through;
// surface: The last day of the latest period given in the reports of the kinds
pub use engine::rule_start::given_through;
// surface: A rule that a release changed
pub use engine::rule_start::ChangedRule;
// surface: The reports made from what a changed rule changes
pub use engine::rule_start::GivenIn;
// surface: The information register «Початок дії змінених правил програми»
pub use engine::rule_start::RULE_START;
