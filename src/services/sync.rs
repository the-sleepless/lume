//! Locks of state shared between threads.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// A thread that panicked while holding it left values that are still whole
/// enough to use, so the others go on instead of panicking too.
pub fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}
