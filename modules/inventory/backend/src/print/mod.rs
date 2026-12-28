//! The module's print forms. Each form lives in its document's folder (`documents/<code>/print/`)
//! and is registered there; this folder holds only what several forms share ([`common`]). The
//! crate's README lists the forms.

pub(crate) mod act;
pub(crate) mod common;
pub(crate) mod low_value;
