// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Stable HIR identity types. IDs are assigned once in source order.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ValueId(pub u32);

pub use crate::errors::Span;

/// 2026-12-29: bridge the immutable pre-guard check to its lowering.
/// Only live source occurrences can match. Addresses are never dereferenced,
/// persisted or used as HIR identities. Retire when checking runs on HIR.
#[derive(Debug, PartialEq, Clone)]
pub(crate) enum Dispatch {
    Member {
        owner: String,
        params: Vec<crate::ast::Type>,
        offset: usize,
    },
    Indirect(Vec<crate::ast::Type>),
    Ambiguous,
}

#[derive(Debug, Default)]
pub(crate) struct CheckedCalls(std::collections::HashMap<usize, Dispatch>);

impl CheckedCalls {
    pub fn record(&mut self, expr: &crate::ast::Expr, dispatch: Dispatch) {
        self.0
            .entry(std::ptr::from_ref(expr).addr())
            .and_modify(|prior| {
                if *prior != dispatch {
                    *prior = Dispatch::Ambiguous;
                }
            })
            .or_insert(dispatch);
    }
}

#[derive(Debug, Default)]
struct Projection {
    source: CheckedCalls,
    calls: std::collections::HashMap<NodeId, Dispatch>,
}

/// Monotonic ID source for one HIR lowering. Never reuse an ID across items.
#[derive(Debug, Default)]
pub struct IdSupply {
    projection: Option<Box<Projection>>,
    next_node: u32,
    next_item: u32,
    next_def: u32,
    next_value: u32,
}

impl IdSupply {
    pub(crate) fn checked(source: CheckedCalls) -> Self {
        Self {
            projection: Some(Box::new(Projection {
                source,
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    pub(crate) fn expression(&mut self, expr: &crate::ast::Expr) -> NodeId {
        let id = self.node();
        use crate::ast::Expr;
        if matches!(expr, Expr::Call(..) | Expr::MethodCall(..))
            && let Some(p) = &mut self.projection
            && let Some(dispatch) = p.source.0.get(&std::ptr::from_ref(expr).addr())
        {
            p.calls.insert(id, dispatch.clone());
        }
        id
    }

    pub(crate) fn dispatch(&self, id: NodeId) -> Option<&Dispatch> {
        self.projection.as_ref()?.calls.get(&id)
    }

    pub fn node(&mut self) -> NodeId {
        let id = NodeId(self.next_node);
        self.next_node += 1;
        id
    }

    pub fn item(&mut self) -> ItemId {
        let id = ItemId(self.next_item);
        self.next_item += 1;
        id
    }

    pub fn def(&mut self) -> DefId {
        let id = DefId(self.next_def);
        self.next_def += 1;
        id
    }

    pub fn value(&mut self) -> ValueId {
        let id = ValueId(self.next_value);
        self.next_value += 1;
        id
    }
}
