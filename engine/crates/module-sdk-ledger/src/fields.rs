//! Typed access to JSON objects (document headers, table rows, catalog data, RPC params)

// surface: A JSON object: a document header, a table row, catalog `data`, report/RPC params
pub use engine::fields::Row;

/// The rules of `Fields` for one value: `v` is the value of `key` (`None`: the key is missing), and
/// `key` names the field in the errors.
pub mod value {
    // surface: A boolean (`Fields::opt_flag_of`, `FieldValue for bool`)
    pub use engine::fields::value::boolean;
    // surface: An identifier (`Fields::get_id`)
    pub use engine::fields::value::get_id;
    // surface: Missing, `null` or a string of spaces
    pub use engine::fields::value::is_blank;
    // surface: An arbitrary decimal (`Fields::opt_decimal`)
    pub use engine::fields::value::opt_decimal;
    // surface: A text (`Fields::opt_text_of`, `FieldValue for String`, the codes, an account)
    pub use engine::fields::value::text;
}
