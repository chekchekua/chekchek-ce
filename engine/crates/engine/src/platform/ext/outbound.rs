//! The boundary between the books and the calls to external services: **no call to a service from
//! inside a transaction of a database**. A posting, a repost and a step of the closing run only
//! inside one, so they never wait for a service and never give another result because it is gone.
//!
//! The dispatcher marks the thread for the time of every transaction it opens ([`enter`]: the
//! transaction of a call, of a service write and the build of a posting). The server has one
//! function that sends a request to a service (`server::webhooks::door`); it starts with
//! [`refuse_inside_transaction`]. The engine and the modules have no HTTP client at all: nothing
//! below the server can open a connection.

use std::cell::Cell;

use crate::error::{Error, Result};

thread_local! {
    /// How many transactions are open on this thread, one inside another.
    static OPEN: Cell<u32> = const { Cell::new(0) };
}

/// While alive, the thread is inside a transaction.
pub(crate) struct InTransaction {
    /// Not `Send`: the mark belongs to the thread that set it.
    _thread: std::marker::PhantomData<*const ()>,
}

/// Marks the thread as inside a transaction until the value is dropped (also by a panic).
pub(crate) fn enter() -> InTransaction {
    OPEN.with(|n| n.set(n.get().saturating_add(1)));
    InTransaction {
        _thread: std::marker::PhantomData,
    }
}

impl Drop for InTransaction {
    fn drop(&mut self) {
        OPEN.with(|n| n.set(n.get().saturating_sub(1)));
    }
}

/// Whether a transaction is open on this thread.
pub fn inside_transaction() -> bool {
    OPEN.with(Cell::get) > 0
}

/// Refuses a call to a service inside a transaction (an internal error: a defect of the program,
/// not of the data).
pub fn refuse_inside_transaction() -> Result<()> {
    if inside_transaction() {
        return Err(Error::internal(
            "виклик зовнішнього сервісу з транзакції бази заборонено: проведення й закриття не \
             залежать від сервісу",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_lives_as_long_as_the_outermost_transaction() {
        refuse_inside_transaction().unwrap();
        let outer = enter();
        {
            let _inner = enter();
            assert!(refuse_inside_transaction().is_err());
        }
        assert!(refuse_inside_transaction().is_err());
        drop(outer);
        refuse_inside_transaction().unwrap();
    }

    #[test]
    fn a_panic_inside_a_transaction_leaves_no_mark() {
        let unwound = std::panic::catch_unwind(|| {
            let _tx = enter();
            panic!("a handler failed");
        });
        assert!(unwound.is_err());
        assert!(!inside_transaction());
    }
}
