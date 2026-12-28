//! The bound of a catalog's list imported from a text file (one card per line, CSV)

// surface: Refuses the list `text` of the input field `field` when it has more than `MAX_LINES`
// lines
pub use engine::platform::text_list::check_length;
