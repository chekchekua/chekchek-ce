//! Immutable artifacts and conditional reads

// surface: An artifact: a method of reading built once per key (module documentation)
pub use engine::artifacts::Artifact;
// surface: The build level: the build gets the `App` and nothing from a database
pub use engine::artifacts::OfBuild;
