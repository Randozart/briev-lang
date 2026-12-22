// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Index the call edges actually resolved in one ownership root. Specializations
//! can differ between roots. Share a component only when its members and its
//! already-interned successors are identical.
use super::graph::Graph;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Hash, PartialEq, Eq)]
struct Component {
    members: Vec<String>,
    callees: Vec<usize>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Reach {
    pub recursive: bool,
    pub mutual: bool,
    pub unsupported: bool,
    pub allocates: bool,
}

pub(super) struct RootCalls<'a> {
    components: Vec<Component>,
    facts: HashMap<&'a str, Reach>,
}

struct RootEdges<'a> {
    names: Vec<&'a str>,
    edges: Vec<Vec<usize>>,
}

impl<'a> RootEdges<'a> {
    fn new(graph: &'a Graph) -> Self {
        let mut names: BTreeSet<&str> = graph.built.iter().map(String::as_str).collect();
        // 2026-12-22: registration creates return images before building
        // any owner. A vertex with no edges and no built member contributes
        // no mutating dependency. Preserve its allocation in reach() below.
        for (name, calls) in &graph.calls {
            names.insert(name);
            names.extend(calls.iter().map(String::as_str));
        }
        let names: Vec<_> = names.into_iter().collect();
        let indices: HashMap<_, _> = names
            .iter()
            .enumerate()
            .map(|(i, &name)| (name, i))
            .collect();
        let edges: Vec<Vec<usize>> = names
            .iter()
            .map(|name| {
                graph
                    .calls
                    .get(*name)
                    .into_iter()
                    .flatten()
                    .map(|next| indices[next.as_str()])
                    .collect()
            })
            .collect();
        Self { names, edges }
    }

    fn summarize(
        &self,
        vertices: &[usize],
        component_of: &[usize],
        summaries: &[Reach],
        graph: &Graph,
    ) -> (Reach, BTreeSet<usize>) {
        let mut successors = BTreeSet::new();
        let mutual = vertices.len() > 1;
        let mut reach = Reach {
            mutual,
            recursive: mutual,
            ..Default::default()
        };
        for &v in vertices {
            reach.unsupported |= graph.unsupported.contains(self.names[v]);
            reach.allocates |= graph.owner_allocations.contains_key(self.names[v]);
            for &w in &self.edges[v] {
                reach.recursive |= v == w;
                if component_of[w] != component_of[v] {
                    successors.insert(component_of[w]);
                }
            }
        }
        for &callee in &successors {
            reach.unsupported |= summaries[callee].unsupported;
            reach.allocates |= summaries[callee].allocates;
        }
        (reach, successors)
    }
}

impl<'a> RootCalls<'a> {
    pub fn new(graph: &'a Graph) -> Self {
        let edges = RootEdges::new(graph);
        let mut component_of = vec![usize::MAX; edges.names.len()];
        let mut components = Vec::new();
        let mut summaries: Vec<Reach> = Vec::new();
        let mut facts = HashMap::new();
        // Tarjan emits a component after all its external callees.
        for vertices in crate::analysis::causality::tarjan_scc(edges.names.len(), &edges.edges) {
            let id = components.len();
            for &v in &vertices {
                component_of[v] = id;
            }
            let (reach, successors) = edges.summarize(&vertices, &component_of, &summaries, graph);
            let mut members = Vec::with_capacity(vertices.len());
            for v in vertices {
                facts.insert(edges.names[v], reach);
                members.push(edges.names[v].to_owned());
            }
            members.sort_unstable();
            components.push(Component {
                members,
                callees: successors.into_iter().collect(),
            });
            summaries.push(reach);
        }
        Self { components, facts }
    }

    pub fn reach(&self, name: &str, graph: &Graph) -> Reach {
        self.facts.get(name).copied().unwrap_or_else(|| Reach {
            unsupported: graph.unsupported.contains(name),
            allocates: graph.owner_allocations.contains_key(name),
            ..Default::default()
        })
    }

    pub fn dependencies(self) -> RootDependencies {
        RootDependencies(self.components)
    }
}

pub(super) struct RootDependencies(Vec<Component>);

#[derive(Default)]
pub(super) struct Dependencies {
    interned: HashMap<Component, usize>,
    built: BTreeMap<usize, BTreeSet<String>>,
}

impl Dependencies {
    pub fn absorb(&mut self, root: RootDependencies, built: &BTreeSet<String>) {
        let mut ids = Vec::with_capacity(root.0.len());
        for mut component in root.0 {
            for next in &mut component.callees {
                *next = ids[*next];
            }
            component.callees.sort_unstable();
            let next_id = self.interned.len();
            let entry = self.interned.entry(component);
            let id = match &entry {
                std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                std::collections::hash_map::Entry::Vacant(_) => next_id,
            };
            let owners = self.built.entry(id).or_default();
            owners.extend(
                entry
                    .key()
                    .members
                    .iter()
                    .filter(|name| built.contains(*name))
                    .cloned(),
            );
            entry.or_insert(id);
            ids.push(id);
        }
    }

    pub fn mutating(self, allocating: &BTreeSet<String>) -> BTreeSet<String> {
        let mut ordered: Vec<_> = self.interned.into_iter().collect();
        ordered.sort_unstable_by_key(|(_, id)| *id);
        let mut reached = vec![false; ordered.len()];
        for (component, id) in ordered {
            reached[id] = component
                .members
                .iter()
                .any(|name| allocating.contains(name))
                || component.callees.iter().any(|&next| reached[next]);
        }
        self.built
            .into_iter()
            .filter(|(id, _)| reached[*id])
            .flat_map(|(_, names)| names)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::reclamation::graph::Callable;

    fn graph(edges: &[(&str, &[&str])]) -> Graph {
        let mut graph = Graph::default();
        for &(name, calls) in edges {
            graph.built.insert(name.into());
            std::sync::Arc::make_mut(&mut graph.callables).insert(name.into(), Callable::default());
            graph.calls.insert(
                name.into(),
                calls.iter().copied().map(String::from).collect(),
            );
        }
        graph
    }

    #[test]
    fn resolving_edges_does_not_detach_or_mutate_sibling_declarations() {
        let index = graph(&[("a", &[]), ("b", &[])]);
        let mut root = index.clone();
        root.record_call("a", "b");
        assert!(std::sync::Arc::ptr_eq(&index.callables, &root.callables));
        assert_eq!(root.call_closure("a", &BTreeSet::new()).len(), 2);
        assert_eq!(index.call_closure("a", &BTreeSet::new()).len(), 1);
        std::sync::Arc::make_mut(&mut root.callables).insert("extra".into(), Callable::default());
        assert_eq!(root.callables.len(), 3);
        assert!(!index.callables.contains_key("extra"));
    }

    #[test]
    fn isolated_images_keep_allocation_facts_without_dependency_work() {
        let mut g = graph(&[("active", &[])]);
        for name in ["active", "inactive"] {
            let root = g.allocation(name);
            std::sync::Arc::make_mut(&mut g.image_nodes).insert(root);
        }
        let calls = RootCalls::new(&g);
        assert!(calls.reach("inactive", &g).allocates);
        assert!(calls.reach("active", &g).allocates);
        assert_eq!(calls.components.len(), 1);
        assert_eq!(calls.components[0].members, ["active"]);
    }

    #[test]
    fn specialization_edges_stay_with_their_own_root() {
        let a = graph(&[("a", &["shared"]), ("shared", &[])]);
        let mut b = graph(&[("shared", &["cycle"]), ("cycle", &["shared", "alloc"])]);
        b.allocation("alloc");
        b.unsupported.insert("alloc".into());
        let mut dependencies = Dependencies::default();
        let calls = RootCalls::new(&a);
        assert!(!calls.reach("a", &a).allocates);
        dependencies.absorb(calls.dependencies(), &a.built);
        let calls = RootCalls::new(&b);
        let summary = calls.reach("shared", &b);
        assert!(summary.recursive && summary.mutual && summary.allocates && summary.unsupported);
        dependencies.absorb(calls.dependencies(), &b.built);
        assert_eq!(
            dependencies.mutating(&BTreeSet::from(["alloc".into()])),
            BTreeSet::from(["cycle".into(), "shared".into()])
        );
    }
}
