//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Small bounded, ordered parallel map shared by the integration sweeps.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Resolve a worker-count setting against `default` and `available` CPUs.
///
/// A missing, empty, non-numeric, or zero setting selects `default`. The result
/// is always between one and `available.max(1)`.
pub fn resolve_jobs(raw: Option<&str>, default: usize, available: usize) -> usize {
    let requested = raw
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|jobs| *jobs > 0)
        .unwrap_or(default);
    requested.clamp(1, available.max(1))
}

/// Worker count from `var`, capped at available parallelism.
///
/// A missing, empty, non-numeric, or zero setting selects `default`. The
/// result is always at least one.
pub fn configured_jobs(var: &str, default: usize) -> usize {
    let available = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let raw = std::env::var(var).ok();
    resolve_jobs(raw.as_deref(), default, available)
}

fn run_worker<T, R, F>(
    items: &[T],
    next: &AtomicUsize,
    slots: &Mutex<Vec<Option<Result<R, ()>>>>,
    f: &F,
) where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= items.len() {
            break;
        }
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&items[i]))).map_err(|_| ());
        let mut slots = match slots.lock() {
            Ok(slots) => slots,
            Err(poisoned) => poisoned.into_inner(),
        };
        slots[i] = Some(result);
    }
}

/// Run `f` over `items` with at most `jobs` workers, returning results in
/// input order. A panic in one item is reported as that slot's `Err(())` and
/// does not stop the other items.
pub fn ordered_map<T, R, F>(items: &[T], jobs: usize, f: F) -> Vec<Result<R, ()>>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    if items.is_empty() {
        return Vec::new();
    }

    let workers = jobs.max(1).min(items.len());
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<Result<R, ()>>>> =
        Mutex::new((0..items.len()).map(|_| None).collect());

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| run_worker(items, &next, &slots, &f));
        }
    });

    slots
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .into_iter()
        .map(|slot| slot.expect("every ordered-map slot is filled"))
        .collect()
}
