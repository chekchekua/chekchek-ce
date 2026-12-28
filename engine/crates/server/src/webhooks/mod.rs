//! The calls of the program to the external services (`engine::ext`): the buttons of a service on a
//! document (`webhook.action.run`), the address and the secret of its webhook (`webhook.set`,
//! `webhook.secret.create`) and a trial message (`webhook.check`).
//!
//! * [`door`]: the only function that sends a request, its signature and its limits.
//! * [`address`]: where a request may go (`https`, the public internet).
//! * [`seal`]: the secret of a webhook in the database.
//! * [`delivery`]: the events of the databases, sent in the background.
//!
//! A call happens only after the call of the method has given its connection back
//! (`crate::usecases::Deferred`), so a slow service holds neither a database nor its queue.

pub mod address;
pub mod delivery;
pub mod door;
pub mod seal;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use self::door::Door;
use self::seal::{KeyPlace, Sealer};

/// At most this many buttons wait for their services at a time: a service that hangs does not
/// take the threads of the server.
const MAX_WAITING: usize = 8;

/// The door and the key of a server.
#[derive(Debug, Default)]
pub struct Webhooks {
    door: RwLock<Arc<Door>>,
    sealer: RwLock<Arc<Sealer>>,
    waiting: Arc<AtomicUsize>,
}

/// A turn of a button ([`Webhooks::turn`]), given back when dropped.
#[derive(Debug)]
pub struct Turn(Arc<AtomicUsize>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Webhooks {
    pub fn door(&self) -> Arc<Door> {
        self.door.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Sends the requests through `door` (a test).
    #[cfg(any(test, feature = "test-clock"))]
    pub fn set_door(&self, door: Door) {
        *self.door.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(door);
    }

    pub fn sealer(&self) -> Arc<Sealer> {
        self.sealer
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The key lies next to `secrets_file` (`None`: a database in memory).
    pub fn set_secrets_file(&self, secrets_file: Option<&std::path::Path>) {
        let place = match secrets_file {
            Some(f) => KeyPlace::File(f.with_file_name(seal::KEY_FILE)),
            None => KeyPlace::Process,
        };
        *self.sealer.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(Sealer::new(place));
    }

    /// A turn to wait for a service, or 1006 when too many wait already.
    pub fn turn(&self) -> Result<Turn, engine::Error> {
        let taken = self
            .waiting
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_WAITING).then_some(n + 1)
            });
        match taken {
            Ok(_) => Ok(Turn(self.waiting.clone())),
            Err(_) => Err(engine::Error::business(
                "Надто багато запитів до сервісів одночасно. Спробуйте за кілька секунд",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_few_buttons_wait_at_a_time() {
        let w = Webhooks::default();
        let mut turns: Vec<Turn> = (0..MAX_WAITING).map(|_| w.turn().unwrap()).collect();
        assert!(w.turn().is_err());
        turns.pop();
        w.turn().unwrap();
    }
}
