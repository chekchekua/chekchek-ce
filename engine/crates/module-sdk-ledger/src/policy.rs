//! An organization's accounting policy

// surface: Fills the options of `fields` that are not set in `row` with the defaults from their
// metadata, and the parts of a group inside its object (created when the group is not set)
pub use engine::platform::policy::with_defaults;
// surface: Whether the order prints a clause of the class (in its own section or the tax block)
pub use engine::policy::OptionClass;
// surface: How a field of a `PolicySection` is used (`#[option(…)]`)
pub use engine::policy::OptionUse;
// surface: A section of the accounting policy as one structure (`#[derive(DocFields,
// PolicySection)]`)
pub use engine::policy::PolicySection;
// surface: A value of an option that is no longer a legal variant (a value that the law does not
// allow is removed, not justified)
pub use engine::policy::RetiredValue;
