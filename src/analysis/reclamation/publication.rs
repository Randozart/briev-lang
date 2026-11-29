//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-11-29: track which incoming parameters receive published storage.
//! Forwarding an unrelated argument cannot publish into it. Solve receiver
//! positions after body discovery so recursive and forward calls see all stores.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone)]
pub(crate) struct Argument {
    pub parameter: Option<usize>,
    pub local: Option<usize>,
}

#[derive(Clone, Default)]
pub(crate) struct Publication {
    receivers: BTreeMap<String, BTreeSet<usize>>,
    callers: BTreeMap<String, Vec<(String, Vec<Argument>)>>,
}

impl Publication {
    pub fn store(&mut self, owner: &str, index: usize) {
        self.receivers
            .entry(owner.into())
            .or_default()
            .insert(index);
    }

    pub fn call(&mut self, owner: &str, callee: &str, args: Vec<Argument>) {
        self.callers
            .entry(callee.into())
            .or_default()
            .push((owner.into(), args));
    }

    pub fn resolve(
        &mut self,
        owners: &mut BTreeSet<String>,
        sites: &mut BTreeMap<String, Vec<(String, Option<usize>)>>,
    ) {
        let mut pending: Vec<_> = self
            .receivers
            .iter()
            .flat_map(|(name, positions)| positions.iter().map(|&i| (name.clone(), i)))
            .collect();
        while let Some((callee, position)) = pending.pop() {
            owners.insert(callee.clone());
            let Some(callers) = self.callers.get(&callee) else {
                continue;
            };
            let sites = sites.entry(callee).or_default();
            pending.extend(callers.iter().filter_map(|(caller, args)| {
                let arg = args.get(position);
                sites.push((caller.clone(), arg.and_then(|arg| arg.local)));
                let index = arg?.parameter?;
                self.receivers
                    .entry(caller.clone())
                    .or_default()
                    .insert(index)
                    .then(|| (caller.clone(), index))
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_forwarding_preserves_each_receivers_position() {
        fn param(index: usize) -> Argument {
            Argument {
                parameter: Some(index),
                local: None,
            }
        }
        fn local(id: usize) -> Argument {
            Argument {
                parameter: None,
                local: Some(id),
            }
        }
        let mut effects = Publication::default();
        effects.call("owner", "wrapper", vec![local(4), param(0), local(7)]);
        effects.call("wrapper", "recurse", vec![param(2), param(0), param(1)]);
        effects.call("recurse", "wrapper", vec![param(1), param(2), param(0)]);
        effects.store("recurse", 0);
        effects.store("recurse", 1);
        let mut owners = BTreeSet::new();
        let mut sites = BTreeMap::new();
        effects.resolve(&mut owners, &mut sites);
        assert_eq!(owners, BTreeSet::from(["wrapper".into(), "recurse".into()]));
        let mut args: Vec<_> = sites["wrapper"]
            .iter()
            .filter(|(caller, _)| caller == "owner")
            .map(|(_, slot)| *slot)
            .collect();
        args.sort();
        assert_eq!(args, [Some(4), Some(7)]);
    }
}
