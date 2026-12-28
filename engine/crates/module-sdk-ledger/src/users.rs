//! Users of a database: people who log in; the journal of changes says who did what

// surface: The uniqueness key of a name: trimmed, inner spaces collapsed, Unicode lowercase
pub use engine::users::name_key;
// surface: Whether `password` matches the PHC string (`false` for a malformed hash)
pub use engine::users::verify_password;
// surface: Which users a list includes besides the enabled people and agents: two named switches,
// so a call cannot swap them (clippy-bools)
pub use engine::users::UserFilter;
// surface: The id of the built-in user «Система»
pub use engine::users::SYSTEM_USER;
