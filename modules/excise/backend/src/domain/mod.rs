//! The arithmetic of the report № 1-ОП, without the books: the volumes ([`volume`]), the columns of
//! section I with the formula of its balance ([`columns`]) and the difference a rounding leaves
//! ([`rounding`]), the codes of УКТ ЗЕД ([`uktzed`]) and the rule of the own shops ([`own_shops`]).

pub mod columns;
pub mod own_shops;
pub mod rounding;
pub mod uktzed;
pub mod volume;
