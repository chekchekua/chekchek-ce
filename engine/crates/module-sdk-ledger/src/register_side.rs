//! The register movement of one side of an entry on an account whose analytics a register keeps,
//! derived from the ledger mirrors that the registers declare (`Mirror`)

// surface: Fills a blank contract of a settlement side whose counterparty is chosen
// (`default_contract`)
pub use engine::register_side::fill_contract;
// surface: Fills a blank contract on an account kept by counterparty and contract without the
// settlement register (377 with the customs, 685, …) with the only contract of the counterparty
// with the organization, whatever its kind
pub use engine::register_side::fill_only_contract;
// surface: The movements of the register that the side moves (see the module documentation): none
// for an account without a register or for a zero side (`Mirror::side_movement`)
pub use engine::register_side::register_movement;
// surface: The subconto of a row by a prefix: `[prefix1, prefix2, prefix3]`
pub use engine::register_side::row_subs;
// surface: The rules of a side typed by the accountant (see the module documentation)
pub use engine::register_side::side_problems;
// surface: The other side of an entry whose one side moves a register: its account and subconto
pub use engine::register_side::OtherSide;
// surface: Where a side is typed: the rules differ in the texts and in what a credit means
pub use engine::register_side::Place;
// surface: The accounts whose analytics the registers keep, for an organization on a date (the
// mirrors that apply in the application, with the accounts of every group)
pub use engine::register_side::RegisterAccounts;
// surface: One side of an entry: a chart account with the stored values of its analytics, either
// typed by the constant (`ChartAccount::with`, `ChartAccount::side`) or placed by kind on an
// account read from data (`Side::by_kind`)
pub use engine::register_side::Side;
// surface: The currency amount of a `Side`
pub use engine::register_side::SideCur;
// surface: How the fields of a typed side are named in the row
pub use engine::register_side::SideFields;
