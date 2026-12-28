//! The marks a module puts on its documents

// surface: The documents of `org` that carry the mark `mark` (a bounded read through the index on
// mark and organization)
pub use engine::marks::marked;
// surface: The rule of a document mark that a module declares (`document_mark`)
pub use engine::marks::DocMark;
