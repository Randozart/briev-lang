//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31 (#343) Replay without synthetic gates. Never change call
//! atoms or source gates. Replace replay when the solver supplies proof cores.
use super::{BodyReport, Expr};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Trace {
    pub(super) induction: bool,
    capture: bool,
    next: usize,
    facts: Vec<(String, String)>,
    omit: BTreeSet<usize>,
}

impl Trace {
    pub(super) fn new(capture: bool) -> Self {
        Self {
            capture,
            ..Self::default()
        }
    }
    pub(super) fn include(&mut self, callee: &str, fact: &Expr) -> bool {
        let index = self.next;
        self.next += 1;
        if self.capture {
            self.facts.push((callee.into(), fact.to_string()));
        }
        !self.omit.contains(&index)
    }
}

struct Proof {
    induction: bool,
    index: usize,
    name: String,
    complete: bool,
    obligations: Vec<(String, &'static str)>,
    facts: Vec<(String, String, &'static str)>,
}

/// One checked unit. Names that do not resolve uniquely have no proof edge.
#[derive(Default)]
pub struct Evidence(Vec<Proof>);

fn complete(r: &BodyReport) -> bool {
    !r.proven.is_empty() && r.skipped.is_empty() && r.violated.is_empty() && r.unproven.is_empty()
}

impl Evidence {
    pub(super) fn record(
        &mut self,
        (index, name): (usize, &str),
        r: &BodyReport,
        trace: Trace,
        replay: impl Fn(&mut Trace) -> BodyReport,
    ) {
        let mut obligations = Vec::new();
        for (verdict, entries) in [
            ("proven", &r.proven),
            ("violated", &r.violated),
            ("skipped", &r.skipped),
            ("unproven", &r.unproven),
        ] {
            obligations.extend(
                entries
                    .iter()
                    .map(|line| (line.split(": ").next().unwrap_or(line).to_string(), verdict)),
            );
        }
        let mut omit = BTreeSet::new();
        let mut facts = Vec::new();
        for (i, (callee, fact)) in trace.facts.iter().enumerate() {
            let status = if complete(r) {
                necessity(i, &mut omit, &trace.facts, &replay)
            } else {
                "unknown"
            };
            facts.push((callee.clone(), fact.clone(), status));
        }
        self.0.push(Proof {
            induction: trace.induction,
            index,
            name: name.into(),
            complete: complete(r),
            obligations,
            facts,
        });
    }

    /// The caller supplies module provenance captured before AST rewriting.
    pub fn json(&self, modules: &BTreeMap<String, String>) -> Value {
        let mut targets = BTreeMap::new();
        for (i, p) in self.0.iter().enumerate() {
            targets
                .entry(p.name.clone())
                .and_modify(|slot| *slot = None)
                .or_insert(Some(i));
        }
        let graph = Graph {
            proofs: &self.0,
            modules,
            targets,
        };
        let reverse = graph.reverse_edges();
        Value::Array(
            self.0
                .iter()
                .enumerate()
                .map(|(i, p)| graph.entry(i, p, &reverse[i]))
                .collect(),
        )
    }
}

// Drop redundant facts cumulatively so duplicate facts cannot each be
// dismissed using the other. The retained set depends on evaluation order.
fn necessity(
    i: usize,
    omit: &mut BTreeSet<usize>,
    expected: &[(String, String)],
    replay: &impl Fn(&mut Trace) -> BodyReport,
) -> &'static str {
    omit.insert(i);
    let mut trace = Trace {
        capture: true,
        omit: omit.clone(),
        ..Trace::default()
    };
    let r = replay(&mut trace);
    if trace.facts != expected {
        omit.remove(&i);
        return "unknown";
    }
    if complete(&r) {
        return "unused";
    }
    omit.remove(&i);
    if !r.violated.is_empty() || !r.unproven.is_empty() {
        "retained"
    } else {
        "unknown"
    }
}

struct Graph<'a> {
    proofs: &'a [Proof],
    modules: &'a BTreeMap<String, String>,
    targets: BTreeMap<String, Option<usize>>,
}

impl Graph<'_> {
    fn id(&self, p: &Proof) -> String {
        let module = self
            .modules
            .get(&p.name)
            .map(String::as_str)
            .unwrap_or("unknown");
        format!("{}:{module}:{}:{}", module.len(), p.index, p.name)
    }

    fn enqueue(&self, node: &Proof, stack: &mut Vec<(usize, bool)>) -> bool {
        let mut unknown = false;
        for (name, _, status) in &node.facts {
            if *status == "unused" {
                continue;
            }
            unknown |= *status == "unknown";
            match self.targets.get(name) {
                Some(Some(next)) => stack.push((*next, false)),
                _ => unknown = true,
            }
        }
        unknown
    }

    // 2027-01-01 #352: an unused assumption is not a dependency.
    // Unknown replay remains explicitly qualified. Retire this index
    // when the proof producer publishes direct dependency identities.
    fn reverse_edges(&self) -> Vec<Vec<Value>> {
        let mut edges = vec![Vec::new(); self.proofs.len()];
        for caller in self.proofs {
            self.index_facts(caller, &mut edges);
        }
        edges
    }

    fn index_facts(&self, caller: &Proof, edges: &mut [Vec<Value>]) {
        for (index, (callee, _, status)) in caller.facts.iter().enumerate() {
            let Some(Some(target)) = self.targets.get(callee) else {
                continue;
            };
            if *status == "unused" {
                continue;
            }
            edges[*target].push(json!({"from":self.id(caller),"fact_index":index,"replay":status}));
        }
    }

    fn entry(&self, i: usize, p: &Proof, reverse: &[Value]) -> Value {
        let id = self.id(p);
        let mut unresolved = BTreeSet::new();
        let mut unknown = false;
        let mut cycles = BTreeSet::new();
        let mut active = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stack = vec![(i, false)];
        while let Some((at, end)) = stack.pop() {
            if end {
                active.remove(&at);
                continue;
            }
            let node = &self.proofs[at];
            if active.contains(&at) || !node.complete {
                if active.contains(&at) {
                    cycles.insert(self.id(node));
                    unknown = true;
                }
                unresolved.insert(self.id(node));
                continue;
            }
            if !seen.insert(at) {
                continue;
            }
            active.insert(at);
            stack.push((at, true));
            unknown |= self.enqueue(node, &mut stack);
        }
        let class = match (p.complete, unknown, unresolved.is_empty()) {
            (true, false, true) => "independent",
            (true, false, false) => "conditional",
            _ => "unknown",
        };
        let facts: Vec<_> = p
            .facts
            .iter()
            .map(|(name, fact, status)| {
                let target = self
                    .targets
                    .get(name)
                    .copied()
                    .flatten()
                    .map(|j| self.id(&self.proofs[j]));
                json!({"callee":name,"target":target,"fact":fact,"replay":status})
            })
            .collect();
        let obligations: Vec<_> = p.obligations.iter().enumerate().map(|(j,(name,status))| {
            json!({"id":format!("{id}/{j}/{name}"),"name":name,"verdict":status})
        }).collect();
        let diagnostics: Vec<_> = cycles
            .into_iter()
            .map(|target| {
                json!({
                    "code":"proof.dependency_cycle","declaration_id":id,"target":target,
                    "status":"unknown"
                })
            })
            .collect();
        let mut entry = json!({"reverse_edges":reverse,"diagnostics":diagnostics,"id":id,"name":p.name,"module":self.modules.get(&p.name),"complete":p.complete,
            "obligations":obligations,"facts":facts,"proof":class,"unresolved":unresolved});
        if p.induction {
            entry["induction"] = json!({"partial_correctness":"proven","termination":"proven","order":"strict_signed_word"});
        }
        entry
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_replay_order_cannot_remove_an_assumption() {
        let expected = vec![("first".to_string(), "true".to_string())];
        let mut omit = BTreeSet::new();
        let status = necessity(0, &mut omit, &expected, &|trace| {
            assert!(!trace.include("second", &Expr::Bool(true)));
            BodyReport {
                proven: vec!["caller".into()],
                ..BodyReport::default()
            }
        });
        assert_eq!(status, "unknown");
        assert!(omit.is_empty());
    }
}
