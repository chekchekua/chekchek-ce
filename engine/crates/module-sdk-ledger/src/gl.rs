//! General ledger: double entries (`led_core_gl_entries`) and account virtual tables

// surface: П1 for a table (`Amount::allocate_table`
pub use engine::gl::allocate_table_regulated;
// surface: The regulated rows of `rows` `(row, regulated row, weight)`, each with the summed weight
// of its rows, in the order of their first row
pub use engine::gl::regulated_groups;
// surface: П1: splits `amount`, the regulated amount of a key, between the balance rows of the key;
// Σ parts = `amount` to the kopeck. **The regulated rows first, the sets after**
// (`split_regulated`): the amount is split between the regulated rows of the key (the slots and the
// cost object, that is, the rows the same books would have without the sets), and each part between
// the rows of its sets
pub use engine::gl::split_by_rows;
// surface: `split_regulated_by` with the weights of a regulated row the sums of its rows
// (`regulated_groups`) and one rule `level` on both levels
pub use engine::gl::split_regulated;
// surface: П1: **the one split of an amount between rows that carry the values of R: the regulated
// rows first, the sets after.** `rows` holds `(row, its regulated row, weight)`; `groups` holds the
// regulated rows with their weights, as the same books without the types of R have them (the summed
// weights of their rows, see `split_regulated`; a caller whose regulated weight is not the total
// weight of the rows it splits passes its own)
pub use engine::gl::split_regulated_by;
// surface: A side as read: the slots of the account, the cost object and the set
pub use engine::gl::CarriedSide;
// surface: A row of `ReadCtx::corr_turnovers_by_subconto`
pub use engine::gl::CorrDetailRow;
// surface: Turnovers of an account against corresponding accounts, with the subconto of **both**
// sides and the source (`ReadCtx::corr_turnovers_by_subconto`)
pub use engine::gl::CorrQuery;
// surface: Filter of entry lists
pub use engine::gl::EntryQuery;
// surface: A double entry produced by posting
pub use engine::gl::GlEntry;
// surface: A balance row of an account by side (`ReadCtx::account_balance_by_side`)
pub use engine::gl::SideBalanceRow;
// surface: What the key of a cost object reads of a side (`cost_object_key`): its slots and its
// cost object, never its set
pub use engine::gl::SideRead;
// surface: The kind of an entry: a transfer within an account is not its turnover
pub use engine::gl::EntryKind;
// surface: A stored entry
pub use engine::gl::StoredGlEntry;
// surface: An account with the value of its **first** subconto, narrowed by the second and third if
// needed
pub use engine::gl::SubcontoKey;
