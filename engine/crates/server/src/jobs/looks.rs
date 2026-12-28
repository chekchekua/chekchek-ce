//! The looks of a periodic job at the open databases: a database is looked at after a write in it,
//! or at the moment the last look named, so an idle database costs nothing.

use std::collections::HashMap;

use engine::Stamp;

use crate::pool::BasePool;

/// What the last look at a database left.
struct Look {
    /// The writes of the database ended by then ([`BasePool::writes_ended`]).
    writes: u64,
    /// When to look again without a new write.
    again: Option<Stamp>,
}

/// The last look at every open database, by its id.
#[derive(Default)]
pub struct Looks(HashMap<String, Look>);

impl Looks {
    /// The open databases of `pool` to look at now, each with its ended writes: to be given back to
    /// [`Self::note`], so a write during the look asks for another one.
    pub fn due(&mut self, pool: &BasePool, now: Stamp) -> Vec<(String, u64)> {
        let open = pool.open_bases();
        self.0.retain(|id, _| open.contains(id));

        open.into_iter()
            .filter_map(|id| pool.writes_ended(&id).map(|writes| (id, writes)))
            .filter(|(id, writes)| {
                self.0.get(id).is_none_or(|last| {
                    last.writes != *writes || last.again.is_some_and(|at| at <= now)
                })
            })
            .collect()
    }

    /// The database `id` with `writes` ended writes was looked at; without a new write the next look
    /// comes at `again`.
    pub fn note(&mut self, id: String, writes: u64, again: Option<Stamp>) {
        self.0.insert(id, Look { writes, again });
    }
}
