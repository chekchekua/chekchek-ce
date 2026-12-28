//! Remembered verdicts, the derived data of the kind **Memo**

#[cfg(feature = "test-stubs")]
// surface: The kept verdicts of the database as they are (the runner reads «the first click» after
// a step and puts the verdicts back, so the next step of the case measures its own first click)
pub use engine::verdict::kept;
// surface: Sets the counters of this thread to zero
pub use engine::verdict::reset_stats;
#[cfg(feature = "test-stubs")]
// surface: Puts back the kept verdicts of `kept`
pub use engine::verdict::restore_kept;
// surface: The counters of this thread since `reset_stats`
pub use engine::verdict::stats;

/// The two phases of a read of the class `ReadClass::Escalating`
pub mod escalation {
    // surface: The answer of a `FAST_OR_COMPUTES` query that reads remembered verdicts
    // (`closing.month.list`, `closing.month.get`, `doc.get`)
    pub use engine::verdict::escalation::fast_or_computes;
}

/// Remembered reads, what «reads ready»
pub mod memo {
    // surface: The JSON of a value, for `MemoKind::recompute`
    pub use engine::verdict::memo::json_of;
    // surface: The value of `unit`: the stored one while it holds, otherwise computed now by
    // `compute` and remembered by a snapshot read (module docs)
    pub use engine::verdict::memo::remembered;
    // surface: The typed slot of a stored unit (`None` for a slot of another shape, which is not
    // from this build)
    pub use engine::verdict::memo::slot_of;
    // surface: A kind of remembered reads: its code (`review.deadlines`, `vat.deadline_lines`, in
    // its owner's namespace) and how a stored slot is computed again
    pub use engine::verdict::memo::MemoKind;
    // surface: What a read does when the stored value of a unit does not hold
    pub use engine::verdict::memo::Miss;
    // surface: The arguments of a unit of the business date: the day its value is of (the first
    // read of a day computes it again)
    pub use engine::verdict::memo::OfDay;
    // surface: One remembered unit of a read: the organization, the kind, the slot and the
    // arguments
    pub use engine::verdict::memo::Unit;
}
