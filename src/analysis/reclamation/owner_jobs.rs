// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Each root is solved from an independent copy of the registered graph.
//! Consume solutions in declaration-key order: the first diagnostic wins.
use std::collections::{BTreeMap, BTreeSet};
use std::{sync::mpsc, thread};

/// Only these graph facts survive a root. Drop its working graph on the
/// worker that allocated it before publishing the result to the reducer.
pub(crate) struct RootFacts<D = Vec<(String, BTreeSet<String>)>> {
    pub allocating: Vec<String>,
    pub dependencies: D,
    pub default_encoding_targets: BTreeSet<String>,
    pub publish_exports: BTreeMap<String, BTreeSet<usize>>,
    pub publish_uncovered: BTreeSet<String>,
}

pub(crate) fn for_each_ordered<T: Send>(
    owners: &[String],
    solve: impl Fn(&str) -> T + Sync,
    mut absorb: impl FnMut(&str, T),
) {
    // Limit simultaneously live graphs on high-core-count hosts. Small
    // modules and diagnostic traces use the original sequential order.
    let workers = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(4);
    if workers == 1
        || owners.len() < workers * 8
        || std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some()
        || std::env::var_os("BRIEV_DRIFT_DIR").is_some()
    {
        for owner in owners {
            absorb(owner, solve(owner));
        }
        return;
    }
    thread::scope(|scope| {
        let mut results = Vec::with_capacity(workers);
        for lane in 0..workers {
            let (send, receive) = mpsc::sync_channel(4);
            let solve = &solve;
            // The walk is recursive. Match the compiler's configured stack
            // size even on hosts where new Rust threads default to 2 MiB.
            let worker = thread::Builder::new().stack_size(32 * 1024 * 1024);
            let started = worker.spawn_scoped(scope, move || {
                // A disconnected reducer has stopped consuming this lane.
                let _ = owners
                    .iter()
                    .skip(lane)
                    .step_by(workers)
                    .try_for_each(|owner| send.send(solve(owner)));
            });
            results.push(started.ok().map(|_| receive));
        }
        for (i, owner) in owners.iter().enumerate() {
            // If the host cannot start a lane, run its roots on this thread.
            let result = match &results[i % workers] {
                Some(receive) => receive.recv().expect("owner worker stopped"),
                None => solve(owner),
            };
            absorb(owner, result);
        }
    });
}
