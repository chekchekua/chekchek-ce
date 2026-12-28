//! The wizard of a new organization and the part a module adds to it

// surface: The part of module `code` in a raw draft, read as its type `T` (`SetupPart`)
pub use engine::setup::module_part_as;
// surface: The VAT registration date held by a draft part (`SetupStep::vat_registration`), with its
// field path
pub use engine::setup::DraftDate;
// surface: The single tax rate of the 3rd group held by a draft part (`SetupStep::rate3`), with its
// field path for the rejections from the profile rules
pub use engine::setup::DraftRate;
// surface: How a module closes the difference of the opening balances
// (`SetupStep::close_opening_difference`)
pub use engine::setup::OpeningClose;
// surface: The difference of the opening balances in words (`SetupState::balance`)
pub use engine::setup::OpeningDifference;
// surface: An object created by `org.create`
pub use engine::setup::SetupCreated;
// surface: The draft part a step reads, `draft.modules.<module>`
pub use engine::setup::SetupPart;
