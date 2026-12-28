//! The tax profile of an organization

// surface: The earliest dates the accounting in the program can start
pub use engine::accounting::tax_profile::AccountingFloors;
// surface: Whether the first status of a new organization records its state registration, so that
// the profile begins at it (`ProfileDraft::at_state_registration`)
pub use engine::tax_profile::begins_at_state_registration;
// surface: The last VAT return period whose return is due by `date` (its filing deadline,
// `VatReturnPeriod::filing_deadline`, is not later than `date`)
pub use engine::tax_profile::last_declared_period;
// surface: The profile of `org` on `date`; the only constructor of `ProfileOn`
pub use engine::tax_profile::profile_on;
// surface: What the month `period` is for the VAT return of `org` (`ReturnOfMonth`)
pub use engine::tax_profile::vat_return_of_month;
// surface: The VAT return period of `org` that is requested by the month `year`-`month`, if any
pub use engine::tax_profile::vat_return_period_ending_in;
// surface: The first period of a VAT payer registered not on the first day of a month, and what
// becomes of a return of that month filed apart
pub use engine::tax_profile::{FiledMonth, FirstMonthReturn, FirstMonths, vat_first_months};
// surface: The day of the registration whose first return is that of the period
pub use engine::tax_profile::vat_first_return;
// surface: The VAT return periods of `org` that touch a range of dates, in order
pub use engine::tax_profile::vat_return_periods;
// surface: The VAT return period that holds `date`
pub use engine::tax_profile::vat_return_period_holding;
// surface: The VAT return period requested by the month `period` (the key of a return, its file and
// its journal), by `vat_return_of_month`
pub use engine::tax_profile::vat_return_period_of_month;
// surface: The VAT return period of `org` that holds `date`; `None` if not a VAT payer on `date`
// (or there is no status)
pub use engine::tax_profile::vat_return_period_on;
// surface: The VAT return period that a VAT payment on `date` is for: the last period that ended
// before `date` (a month, or the quarter of a ФОП, п. 202.3 ПКУ)
pub use engine::tax_profile::vat_return_period_paid_on;
// surface: The rate of the single tax of the 3rd group that the payer chose (п. 293.3 ПКУ)
pub use engine::tax_profile::Rate3;
// surface: What a month means for the VAT return of an organization: the key month of a return
// period, a month inside a payer's period whose return is requested by another month, or the month
// of the registration filed apart and taken in by the return of the first period
pub use engine::tax_profile::ReturnOfMonth;
// surface: The kind of a VAT return period, a value for its readers (the XML, the deadlines)
pub use engine::tax_profile::VatPeriodKind;
// surface: A VAT return period: the dates of one return (п. 202.1, 202.3 ПКУ) and its kind
pub use engine::tax_profile::VatReturnPeriod;

/// The core document «Податковий статус» for every organization
pub mod status_doc {
    // surface: Whether `org` is a large taxpayer for the reporting period that ends on `period_end`
    // (a fact of the status, not an option of the accounting policy)
    pub use engine::tax_profile::status_doc::large_taxpayer_on;
    // surface: The first status of 3 % without the VAT that is in force past its window on a day of
    // `from..=to`
    pub use engine::tax_profile::status_doc::overdue_rate3;
    // surface: The date of the registration as a VAT payer of `org` in force on `date`, and its
    // only source (the СЕА ПДВ reads it, п. 200¹.3 ПКУ)
    pub use engine::tax_profile::status_doc::vat_registered_on;
    // surface: Group of the single tax (п. 291.4 ПКУ)
    pub use engine::tax_profile::status_doc::Group;
    // surface: The reason of a document «Податковий статус»
    pub use engine::tax_profile::status_doc::StatusReason;
    // surface: Taxation system (the field `system` of «Податковий статус»)
    pub use engine::tax_profile::status_doc::System;
    // surface: «Податковий статус» of every organization
    pub use engine::tax_profile::status_doc::TaxStatus;
    // surface: A document with `TAX_STATUS_CAP`: an extension reads its core header
    pub use engine::tax_profile::status_doc::TaxStatusDocs;
    // surface: The header of «Податковий статус»: the status from the document date
    pub use engine::tax_profile::status_doc::TaxStatusHeader;
    // surface: The rate of the single tax of the 3rd group that the payer chose (пп. 1, 2 п. 293.3
    // ПКУ): with the VAT paid separately or with the VAT included in the single tax
    pub use engine::tax_profile::status_doc::ThirdGroupRate;
}

/// The kinds of economic activity of an organization on a date.
pub mod activities {
    // surface: The activities of a date, by the dated tax status or the card, for a form or a file
    // of a module
    pub use engine::tax_profile::activities::with_activities_on;
}
