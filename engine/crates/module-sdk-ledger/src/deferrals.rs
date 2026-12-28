//! «Розподіл у часі»: the object of a deferred expense or deferred income, the subconto of 39
//! «Витрати майбутніх періодів» and of 69 «Доходи майбутніх періодів»

// surface: The card of a deferral object (`deferral.data`): its schedule and the
// account of the shares
pub use engine::accounting::deferrals::DeferralData;
// surface: An even schedule by months or by calendar days: what is still ahead on a date
pub use engine::accounting::deferrals::WriteOffSchedule;
// surface: The code of the catalog of deferral objects (also the subconto kind of 39 and 69)
pub use engine::accounting::deferrals::DEFERRAL;
// surface: The kind of a reference to an object of the distribution in time (the subconto of 39, 69)
pub use engine::accounting::deferrals::Deferral;
