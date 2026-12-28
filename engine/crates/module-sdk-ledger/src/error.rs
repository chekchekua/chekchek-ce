//! Engine error type and its JSON-RPC mapping

// surface: Engine error
pub use engine::error::Error;
// surface: An error of a data field of a card, bound to `data.<field>` as the save reports it
pub use engine::error::FieldError;
// surface: The result of the trace differs from the result of its item
pub use engine::error::Result;
