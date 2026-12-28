//! The relief of a treaty on the avoidance of double taxation (ст. 103 ПКУ)

// surface: What a document says of the military levy next to the treaty relief
pub use engine::tax_treaty::LEVY_IS_WITHHELD;
// surface: The fields of a document that state the treaty relief, with their errors
pub use engine::tax_treaty::Statement;
// surface: The rate of the ПДФО a treaty gives: the smaller of it and the rate of the Code applies
pub use engine::tax_treaty::TreatyRate;

// surface: What a certificate of residence says of the income of a year: its year or the next one
pub use engine::tax_treaty::Residence;
// surface: What is due after the end of the year when the certificate is for the year before
pub use engine::tax_treaty::certificate_due;
// surface: The certificate a document states: its date, the year it confirms and what is said of it
pub use engine::tax_treaty::Certificate;
// surface: Why a certificate for another year gives no relief
pub use engine::tax_treaty::not_confirmed;
// surface: The check of a stated rate of a treaty and its text
pub use engine::tax_treaty::{RATE_OUT_OF_RANGE, is_out_of_range};
