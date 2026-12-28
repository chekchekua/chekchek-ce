//! Document lifecycle and the posting pipeline

// surface: The bounded reads (`BoundedReads`)
pub use engine::posting::BoundedReads;
// surface: The reads a posting may do (module docs): the bounded reads plus scans of the books and
// documents
pub use engine::posting::PostingReads;

/// The memo of one read pass of a call (`CallMemo`)
pub mod memo {
    // surface: The value of `key`, computed by `compute` once per scope of the memo (`CallMemo`) on
    // the connection of `reads`, or every time without a scope
    pub use engine::posting::memo::remember;
    // surface: The memo scope of one read pass (module docs): `remember` computes a value once per
    // key until the guard is dropped
    pub use engine::posting::memo::CallMemo;
}
