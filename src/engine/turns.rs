//! Whose page is read next. Every sweep and baseline reads a page at a time,
//! and waits for its turn before each: an owner with much to read delays
//! another by the pages in hand, never by all it has. So does whatever else
//! reads a rule's rows: none is read without a turn, and a process never has
//! the database read more at once than it has slots.

use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many pages are read at once, at most: each holds a connection of the
/// application's pool, and they leave it half of a smaller one.
const AT_ONCE: u32 = 4;

/// How many reads for an event, a request or a job there are at once, at
/// most, and a quarter of a smaller pool's connections: beside the pages, for
/// a long sweep not to hold back what just happened.
const AT_ONCE_NAMED: u32 = 2;

/// Whose page is read next: one owner after another, whatever each has to
/// read.
pub(crate) struct Turns {
    /// How many slots there are, at most, and for how many connections of
    /// the pool there is one.
    most: u32,
    per: u32,
    slots: OnceLock<Arc<Semaphore>>,
    /// The turn of each owner that holds it or waits for it.
    owners: Mutex<HashMap<String, Weak<Semaphore>>>,
}

/// An owner's only turn and one of the engine's slots: whoever holds it may
/// use one connection.
#[derive(Debug)]
pub(crate) struct Turn {
    // Dropped in this order: what waits for the owner's turn finds a slot.
    _slot: OwnedSemaphorePermit,
    _owner: OwnedSemaphorePermit,
}

impl Turns {
    /// Those of what reads a page at a time.
    pub(crate) fn of_pages() -> Turns {
        Turns::new(AT_ONCE, 2)
    }

    /// Those of what reads the rows it is told of.
    pub(crate) fn of_named() -> Turns {
        Turns::new(AT_ONCE_NAMED, 4)
    }

    fn new(most: u32, per: u32) -> Turns {
        Turns {
            most,
            per,
            slots: OnceLock::new(),
            owners: Mutex::default(),
        }
    }

    /// Waits for `owner`'s turn, then for a slot: first come, first served.
    pub(crate) async fn of(&self, pool: &PgPool, owner: &str) -> Turn {
        let owner = acquired(self.owner(owner)).await;
        Turn {
            _slot: self.slot(pool).await,
            _owner: owner,
        }
    }

    /// Waits for a slot alone: a baseline's page, a batch of notes.
    pub(crate) async fn slot(&self, pool: &PgPool) -> OwnedSemaphorePermit {
        let slots = self.slots.get_or_init(|| {
            let share = pool.options().get_max_connections() / self.per;
            Arc::new(Semaphore::new(share.clamp(1, self.most) as usize))
        });
        acquired(Arc::clone(slots)).await
    }

    fn owner(&self, owner: &str) -> Arc<Semaphore> {
        let mut owners = self.owners.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(turn) = owners.get(owner).and_then(Weak::upgrade) {
            return turn;
        }
        // Whoever holds a turn, or waits for it, keeps it here.
        owners.retain(|_, turn| turn.strong_count() > 0);
        let turn = Arc::new(Semaphore::new(1));
        owners.insert(owner.to_owned(), Arc::downgrade(&turn));
        turn
    }
}

async fn acquired(semaphore: Arc<Semaphore>) -> OwnedSemaphorePermit {
    let permit = semaphore.acquire_owned().await;
    permit.expect("a semaphore nobody closes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::postgres::PgPoolOptions;
    use std::time::Duration;
    use tokio::time::timeout;

    /// A pool that connects to nothing until asked, of `most` connections.
    fn pool(most: u32) -> PgPool {
        let options = PgPoolOptions::new().max_connections(most);
        options.connect_lazy("postgres://localhost/none").unwrap()
    }

    async fn waits(turns: &Turns, pool: &PgPool, owner: &str) -> bool {
        let soon = Duration::from_millis(20);
        timeout(soon, turns.of(pool, owner)).await.is_err()
    }

    #[tokio::test]
    async fn an_owner_has_one_turn_and_leaves_the_other_slots() {
        let (turns, pool) = (Turns::of_pages(), pool(4));
        let one = turns.of(&pool, "acme").await;
        assert!(waits(&turns, &pool, "acme").await, "its turn is taken");
        // One that waits for its owner's turn holds no slot.
        let other = turns.of(&pool, "zenith").await;
        assert!(waits(&turns, &pool, "apex").await, "two slots of four");
        drop(one);
        let again = turns.of(&pool, "acme").await;
        drop((other, again));
        assert!(!waits(&turns, &pool, "acme").await);
    }

    #[tokio::test]
    async fn a_pool_of_one_has_a_slot_and_a_large_one_four() {
        let pages = [(1, 1), (3, 1), (5, 2), (100, 4)].map(|of| (Turns::of_pages(), of));
        let named = [(1, 1), (7, 1), (8, 2), (100, 2)].map(|of| (Turns::of_named(), of));
        for (turns, (connections, slots)) in pages.into_iter().chain(named) {
            let pool = pool(connections);
            let mut held = Vec::new();
            for i in 0..slots {
                assert!(!waits(&turns, &pool, "free").await, "{connections}: {i}");
                held.push(turns.slot(&pool).await);
            }
            assert!(waits(&turns, &pool, "free").await, "{connections}");
        }
    }

    #[tokio::test]
    async fn an_owner_nobody_waits_for_is_forgotten() {
        let (turns, pool) = (Turns::of_pages(), pool(4));
        for owner in ["a", "b", "c"] {
            drop(turns.of(&pool, owner).await);
        }
        let held = turns.of(&pool, "d").await;
        assert_eq!(turns.owners.lock().unwrap().len(), 1);
        drop(held);
    }
}
