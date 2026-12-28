//! The requisites of the parties: warnings about identification codes (the check digits of ЄДРПОУ,
//! РНОКПП and ІПН) and the requisites that a type of documents keeps itself.

// surface: Warning of a field check (see `FieldCheck`)
pub use engine::requisites::check_warning;
// surface: a type whose documents print with the requisites they were submitted with tells how the
// cards differ now (`DocumentType::kept_requisites`)
pub use engine::document::requisites::KeptRequisite;
