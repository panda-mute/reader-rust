use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

type LockMap = Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>;

/// Async mutexes addressed by key. Work on different keys never waits on each
/// other, and an entry is dropped as soon as nobody uses it.
#[derive(Clone, Default)]
pub struct KeyedLocks {
    locks: LockMap,
}

pub struct KeyedGuard {
    locks: LockMap,
    key: String,
    // `Option` so that `drop` can release it before checking for other users.
    guard: Option<OwnedMutexGuard<()>>,
}

impl KeyedLocks {
    pub async fn lock(&self, key: impl Into<String>) -> KeyedGuard {
        let key = key.into();
        let lock = {
            let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
            locks.entry(key.clone()).or_default().clone()
        };
        // Built before waiting, so a cancelled waiter also cleans up its entry.
        let mut entry = KeyedGuard {
            locks: self.locks.clone(),
            key,
            guard: None,
        };
        entry.guard = Some(lock.lock_owned().await);
        entry
    }
}

impl Drop for KeyedGuard {
    fn drop(&mut self) {
        let mut locks = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        self.guard.take();
        // Holders and waiters each keep a clone; a count of one is the map itself.
        if locks
            .get(&self.key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            locks.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn same_key_waits_and_other_keys_do_not() {
        let locks = KeyedLocks::default();
        let held = locks.lock("a").await;

        assert!(timeout(Duration::from_millis(20), locks.lock("a"))
            .await
            .is_err());
        assert!(timeout(Duration::from_millis(20), locks.lock("b"))
            .await
            .is_ok());

        drop(held);
        drop(locks.lock("a").await);
        assert!(locks.locks.lock().unwrap().is_empty());
    }
}
