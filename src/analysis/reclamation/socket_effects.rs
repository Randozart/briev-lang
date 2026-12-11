//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Platform-configured synchronous borrowing, including flag-dependent calls.
use super::{Graph, Node};
use crate::ast::BinaryOpKind;
use std::collections::BTreeSet;

#[derive(serde::Deserialize)]
struct Effects {
    synchronous_borrowing: BTreeSet<i64>,
    #[serde(default)]
    conditional_borrowing: Vec<Conditional>,
}

/// 2026-12-04 (#218 generalised): intrinsics that observe (write) their
/// arguments without retaining them. The registry is data, not a Rust name
/// match — add a sink here, not in the walkers.
#[derive(serde::Deserialize)]
struct WriteSinks {
    intrinsics: BTreeSet<String>,
}

fn write_sinks() -> &'static WriteSinks {
    static TABLE: std::sync::OnceLock<WriteSinks> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let config: toml::Value =
            toml::from_str(include_str!("../../../config/memory-effects.toml"))
                .expect("bundled memory-effect table");
        // A missing section means "no configured sinks" — the walkers keep
        // the conservative argument-copy behaviour for every intrinsic.
        config
            .get("write_sinks")
            .cloned()
            .and_then(|value| value.try_into().ok())
            .unwrap_or(WriteSinks {
                intrinsics: BTreeSet::new(),
            })
    })
}

#[derive(serde::Deserialize)]
struct Conditional {
    number: i64,
    argument: usize,
    absent_mask: i64,
}

fn effects() -> &'static Effects {
    static TABLE: std::sync::OnceLock<Effects> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let config: toml::Value =
            toml::from_str(include_str!("../../../config/memory-effects.toml"))
                .expect("bundled memory-effect table");
        config["linux_x86_64"]
            .clone()
            .try_into()
            .expect("platform memory effects")
    })
}

/// 2026-12-11: named ops whose buffers are borrowed. `#[serde(transparent)]`
/// keeps the file shape a plain list, following the `[write_sinks]` precedent.
#[derive(serde::Deserialize)]
#[serde(transparent)]
struct BorrowingOps(BTreeSet<String>);

fn borrowing_ops() -> &'static BorrowingOps {
    static TABLE: std::sync::OnceLock<BorrowingOps> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let config: toml::Value =
            toml::from_str(include_str!("../../../config/memory-effects.toml"))
                .expect("bundled memory-effect table");
        config
            .get("borrowing_ops")
            .cloned()
            .and_then(|value| value.try_into().ok())
            .unwrap_or(BorrowingOps(BTreeSet::new()))
    })
}

/// The named form of [`syscall_borrows`]: an op listed here copies or reads its
/// buffers during the call and retains nothing, so the caller's region may
/// reclaim them. An unlisted op, or a dynamic op name, stays capturing —
/// ignorance must never license reclamation.
///
/// The verdict is deliberately taken from the op NAME: keying it by number would
/// force this analysis to carry per-arch tables, re-creating the duplication
/// `config/syscall-table.toml` removed from the backend.
pub(crate) fn op_borrows(op: &str) -> bool {
    borrowing_ops().0.contains(op)
}

/// 2026-12-11: a named op whose borrowing depends on an absent flag bit.
/// Mirrors `conditional_borrowing` (which is number-keyed and therefore cannot
/// reach the portable spelling): `SysCall#("SendTo", …)` retains the buffer when
/// MSG_ZEROCOPY is set, and the analysis cannot prove the flags at the walk site
/// — only the constant lattice in the solver can.
/// `[[conditional_borrowing_ops]]` is an ARRAY of tables, so the loader is a
/// transparent newtype over the array — not a struct with a `rules` field, which
/// silently parsed nothing and left every named conditional op capturing.
#[derive(serde::Deserialize)]
#[serde(transparent)]
struct ConditionalOps(Vec<ConditionalOpRule>);

#[derive(serde::Deserialize)]
struct ConditionalOpRule {
    op: String,
    argument: usize,
    absent_mask: i64,
}

fn conditional_ops() -> &'static ConditionalOps {
    static TABLE: std::sync::OnceLock<ConditionalOps> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let config: toml::Value =
            toml::from_str(include_str!("../../../config/memory-effects.toml"))
                .expect("bundled memory-effect table");
        config
            .get("conditional_borrowing_ops")
            .cloned()
            .and_then(|value| value.try_into().ok())
            .unwrap_or(ConditionalOps(Vec::new()))
    })
}

/// The `(argument, absent_mask)` rule for a named op, if it has one.
pub(crate) fn conditional_op_rule(op: &str) -> Option<(usize, i64)> {
    conditional_ops()
        .0
        .iter()
        .find(|rule| rule.op == op)
        .map(|rule| (rule.argument, rule.absent_mask))
}

/// The walk site's question, answered in one place: `None` means the op is not a
/// borrowing op; `Some(None)` is unconditional borrowing; `Some(Some(rule))` is
/// conditional and needs the solver's constant lattice to decide.
pub(crate) fn op_borrowing_rule(op: &str) -> Option<Option<(usize, i64)>> {
    if borrowing_ops().0.contains(op) {
        return Some(None);
    }
    conditional_op_rule(op).map(Some)
}

/// Does the constant lattice prove that `argument` cannot carry any bit of
/// `absent_mask`? Shared by the numeric rule and the named rule so the proof
/// cannot drift between them. Ignorance — an inexact register, an empty
/// constant set — never satisfies it.
pub(crate) fn mask_proves_absent(
    argument: Node,
    absent_mask: i64,
    constants: &[BTreeSet<i64>],
    inexact_constants: &BTreeSet<Node>,
) -> bool {
    !inexact_constants.contains(&argument)
        && !constants[argument].is_empty()
        && constants[argument]
            .iter()
            .all(|value| value & absent_mask == 0)
}

/// 2026-12-11: one verdict for both reclamation lanes. The AST graph and the HIR
/// graph hold the same `constants` / `inexact_constants` shapes, so the table
/// lives here once instead of in two hand-maintained `impl` bodies. A syscall
/// borrows its buffers when the platform table lists its number, or when a
/// conditional rule's mask proves the flags cannot retain the pointer. Unknown
/// numbers and unknown ops stay capturing.
pub(crate) fn syscall_borrows(
    number: i64,
    args: &[Node],
    constants: &[BTreeSet<i64>],
    inexact_constants: &BTreeSet<Node>,
) -> bool {
    let table = effects();
    if table.synchronous_borrowing.contains(&number) {
        return true;
    }
    table.conditional_borrowing.iter().any(|rule| {
        let Some(argument) = args.get(rule.argument) else {
            return false;
        };
        rule.number == number
            && mask_proves_absent(*argument, rule.absent_mask, constants, inexact_constants)
    })
}

impl Graph {
    /// 2026-12-04: a write sink is observable but retains nothing; its
    /// helper family must root liveness without modelling argument escape.
    pub(super) fn is_write_sink(&self, intrinsic: &str) -> bool {
        write_sinks().intrinsics.contains(intrinsic)
    }

    /// 2026-12-11: delegate to the shared table so the two lanes cannot diverge.
    pub(super) fn syscall_borrows(&self, number: i64, args: &[Node]) -> bool {
        syscall_borrows(number, args, &self.constants, &self.inexact_constants)
    }

    /// 2026-11-05: prove composed flags without dropping pointer provenance.
    /// Bound the lattice so loops cannot grow it indefinitely; saturation is
    /// unknown, never a proof. Retire with the general scalar fact engine.
    pub(super) fn bitwise_facts(
        &mut self,
        operator: BinaryOpKind,
        left: Node,
        right: Node,
        result: Node,
    ) -> bool {
        let before = (
            self.points[result].len(),
            self.constants[result].len(),
            self.inexact_constants.contains(&result),
        );
        let mut references = self.points[left].clone();
        references.union_with(&self.points[right]);
        self.points[result].union_with(&references);
        if self.inexact_constants.contains(&left) || self.inexact_constants.contains(&right) {
            self.inexact_constants.insert(result);
        }
        self.extend_bitwise_constants(operator, left, right, result);
        before
            != (
                self.points[result].len(),
                self.constants[result].len(),
                self.inexact_constants.contains(&result),
            )
    }

    fn extend_bitwise_constants(
        &mut self,
        operator: BinaryOpKind,
        left: Node,
        right: Node,
        result: Node,
    ) {
        if self.inexact_constants.contains(&result) {
            return;
        }
        let values: BTreeSet<_> = self.constants[left]
            .iter()
            .flat_map(|lhs| {
                self.constants[right]
                    .iter()
                    .map(move |rhs| bitwise(operator, *lhs, *rhs))
            })
            .collect();
        if values.len() + self.constants[result].len() > 64 {
            self.inexact_constants.insert(result);
            return;
        }
        self.constants[result].extend(values);
    }
}

fn bitwise(operator: BinaryOpKind, lhs: i64, rhs: i64) -> i64 {
    match operator {
        BinaryOpKind::BitAnd => lhs & rhs,
        BinaryOpKind::BitOr => lhs | rhs,
        BinaryOpKind::BitXor => lhs ^ rhs,
        _ => panic!("bitwise constraint requires a bitwise operator"),
    }
}

#[cfg(all(feature = "kani", feature = "kani_full"))]
mod proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(128)]
    fn retained_or_unknown_send_flags_never_license_reclamation() {
        let mut graph = Graph::default();
        let flags: i64 = kani::any();
        let unknown: bool = kani::any();
        let node = graph.node();
        graph.constants[node].insert(flags);
        if unknown {
            graph.inexact_constants.insert(node);
        }
        if graph.syscall_borrows(44, &[node; 4]) {
            assert!(!unknown && flags & 67108864 == 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-04: the write-sink registry is config data, not a Rust name
    /// match. Print# is the bundled sink; an unknown intrinsic is not.
    #[test]
    fn write_sink_registry_matches_config() {
        let graph = Graph::default();
        assert!(graph.is_write_sink("Print#"));
        assert!(!graph.is_write_sink("Alloc#"));
        assert!(!graph.is_write_sink("SysCall#"));
    }

    #[test]
    fn entropy_output_is_borrowed_even_with_dynamic_flags() {
        let mut graph = Graph::default();
        let unknown = graph.unknown_value();
        assert!(graph.syscall_borrows(318, &[unknown; 3]));
        assert!(!graph.syscall_borrows(999999, &[unknown; 3]));
        let source = r#"
            defn entropy(flags: Int) -> Int {
                let buffer: Ptr = Malloc#(16);
                term SysCall#(318, buffer, 16, flags);
            };
            defn unclassified(flags: Int) -> Int {
                let buffer: Ptr = Malloc#(16);
                term SysCall#(999999, buffer, 16, flags);
            };
        "#;
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = ["entropy", "unclassified"]
            .map(String::from)
            .into_iter()
            .collect();
        let plan = super::super::analyze(&items, &live, None);
        assert!(plan.regions.contains("entropy"), "{plan:?}");
        assert!(plan.barriers.contains("unclassified"), "{plan:?}");
    }

    #[test]
    fn a_borrowing_syscall_does_not_escape_its_buffer_contents() {
        // 2026-12-04 (#218): syscall 1 (write) is listed in
        // config/memory-effects.toml as synchronous_borrowing — it copies the
        // buffer during the call and retains nothing. Escaping the buffer's
        // contents made tracked storage unreclaimable (the region's contents
        // are non-empty, so it barriered even though nothing was retained). An
        // unclassified number remains capturing.
        let source = r#"
            defn borrowed() -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                term SysCall#(1,buffer,32);
            };
            defn capturing() -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                term SysCall#(999999,buffer,32);
            };
        "#;
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = ["borrowed", "capturing"]
            .map(String::from)
            .into_iter()
            .collect();
        let plan = super::super::analyze(&items, &live, None);
        assert!(
            plan.regions.contains("borrowed"),
            "a synchronously borrowing syscall retains nothing: {plan:?}"
        );
        assert!(
            !plan.barriers.contains("borrowed"),
            "write(2) must not escape its buffer contents: {plan:?}"
        );
        assert!(
            plan.barriers.contains("capturing"),
            "an unknown syscall must still capture its buffer: {plan:?}"
        );
    }

    fn constant(graph: &mut Graph, value: i64) -> Node {
        let node = graph.node();
        graph.constants[node].insert(value);
        node
    }

    #[test]
    fn borrowing_requires_complete_copying_flags() {
        let mut graph = Graph::default();
        let ordinary = constant(&mut graph, 64 | 16384);
        let zerocopy = constant(&mut graph, 67108864);
        let unknown = graph.unknown_value();
        assert!(graph.syscall_borrows(44, &[ordinary; 4]));
        assert!(!graph.syscall_borrows(44, &[zerocopy; 4]));
        assert!(!graph.syscall_borrows(44, &[unknown; 4]));
        assert!(!graph.syscall_borrows(44, &[]));
        graph.constants[ordinary].insert(67108864);
        assert!(!graph.syscall_borrows(44, &[ordinary; 4]));
        assert!(graph.syscall_borrows(53, &[]));
        assert!(!graph.syscall_borrows(46, &[]));
    }

    #[test]
    fn call_graph_proves_copying_sends_but_not_retained_or_dynamic_sends() {
        let source = r#"
            const NONBLOCK: Int = 64;
            const NOSIGNAL: Int = 16384;
            defn send_copy() -> Int {
                let bytes: Ptr = Malloc#(32);
                term SysCall#(44,-1,bytes,32,NONBLOCK | NOSIGNAL);
            };
            defn send_retained() -> Int {
                let bytes: Ptr = Malloc#(32);
                term SysCall#(44,-1,bytes,32,67108864 | NOSIGNAL);
            };
            defn send_dynamic(flags: Int) -> Int {
                let bytes: Ptr = Malloc#(32);
                term SysCall#(44,-1,bytes,32,flags | NOSIGNAL);
            };
        "#;
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = ["send_copy", "send_retained", "send_dynamic"]
            .map(String::from)
            .into_iter()
            .collect();
        let plan = super::super::analyze(&items, &live, None);
        assert!(plan.regions.contains("send_copy"), "{plan:?}");
        assert!(!plan.regions.contains("send_retained"), "{plan:?}");
        assert!(!plan.regions.contains("send_dynamic"), "{plan:?}");
    }

    #[test]
    fn composed_flags_retain_pointer_provenance_and_saturate_safely() {
        let mut graph = Graph::default();
        let left = constant(&mut graph, 64);
        let right = constant(&mut graph, 16384);
        let result = graph.node();
        graph.points[left].insert(left);
        assert!(graph.bitwise_facts(BinaryOpKind::BitOr, left, right, result));
        assert_eq!(graph.constants[result], [16448].into_iter().collect());
        assert!(graph.points[result].contains(&left));
        assert!(graph.syscall_borrows(44, &[result; 4]));
        graph.inexact_constants.insert(right);
        graph.bitwise_facts(BinaryOpKind::BitOr, left, right, result);
        assert!(!graph.syscall_borrows(44, &[result; 4]));
        let broad = graph.node();
        graph.constants[broad].extend(0..65);
        let capped = graph.node();
        graph.bitwise_facts(BinaryOpKind::BitXor, broad, left, capped);
        assert!(graph.inexact_constants.contains(&capped));
        assert!(!graph.syscall_borrows(44, &[capped; 4]));
        assert_eq!(bitwise(BinaryOpKind::BitAnd, 7, 3), 3);
    }

    #[test]
    fn explicit_receiver_methods_preserve_escape_and_shadowing() {
        let source = r#"
            obj Packet {
                storage: Ptr;
                defn read(packet: Packet) -> Int { term Load#(packet.storage,8); };
                defn keep(packet: Packet) -> Ptr { term packet.storage; };
                defn hidden() -> Ptr { term storage; };
            };
            defn hidden(packet: Packet) -> Int { term 0; };
            defn inspect() -> Int {
                let packet: Packet = Packet { storage: Malloc#(8) };
                term packet.read();
            };
            defn escaping() -> Ptr {
                let packet: Packet = Packet { storage: Malloc#(8) };
                term packet.keep();
            };
            defn shadowed() -> Ptr {
                let packet: Packet = Packet { storage: Malloc#(8) };
                term packet.hidden();
            };
        "#;
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = ["hidden", "inspect", "escaping", "shadowed"]
            .map(String::from)
            .into_iter()
            .collect();
        let plan = super::super::analyze(&items, &live, None);
        assert!(plan.regions.contains("inspect"), "{plan:?}");
        // 2026-12-04 (#221): `escaping` returns `packet.storage`, a fresh
        // allocation it owns. It is now a transfer region — it owns and frees
        // its internals and hands the result to the caller — rather than being
        // refused for having a returned allocation.
        assert!(
            plan.transfer_returns.contains("escaping"),
            "the returned allocation is transferred to the caller: {plan:?}"
        );
        // 2026-12-06: the implicit-receiver member `Packet::hidden` is modeled
        // (receiver = params[0], `storage` reads through it), so
        // `packet.hidden()` dispatches to the member — never to the same-named
        // free function — and `shadowed` returns the fresh storage it
        // allocated, exactly like `escaping`. Before the member was modeled,
        // the call captured every local and `shadowed` was conservatively a
        // barrier.
        assert!(plan.known.contains("Packet::hidden"), "{plan:?}");
        assert!(
            plan.transfer_returns.contains("shadowed"),
            "the member shadows the free function and transfers its result: {plan:?}"
        );
    }

    fn plan_of(source: &str, live: &[&str]) -> super::super::ReclamationPlan {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let live = live.iter().map(|name| name.to_string()).collect();
        super::super::analyze(&items, &live, None)
    }

    #[test]
    fn a_named_borrowing_syscall_does_not_escape_its_buffer_contents() {
        // 2026-12-11: the op-name form is the portable surface the syscall table
        // exists for, and it was never classified — the first argument is a
        // quoted literal, so the constraint's constant set stayed empty and the
        // solver treated every named syscall as retaining. The walker now decides
        // by op name, where the literal still exists.
        let source = r#"
            defn borrowed(fd: Int) -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                term SysCall#("Read",fd,buffer,32);
            };
            defn capturing(fd: Int) -> Int {
                let inner: Ptr = Malloc#(8);
                let buffer: Ptr = Malloc#(32);
                Store#(buffer,inner,8);
                term SysCall#("IoCtl",fd,buffer,32);
            };
        "#;
        let plan = plan_of(source, &["borrowed", "capturing"]);
        assert!(
            plan.regions.contains("borrowed"),
            "a named borrowing syscall retains nothing: {plan:?}"
        );
        assert!(
            plan.barriers.contains("capturing"),
            "an unlisted op name must stay capturing: {plan:?}"
        );
    }

    #[test]
    fn named_and_numeric_spellings_of_the_same_op_agree() {
        // The invariant that makes the named table safe: spellings of one op must
        // not disagree about retention.
        let source = r#"
            defn named(fd: Int) -> Int {
                let buffer: Ptr = Malloc#(32);
                term SysCall#("Read",fd,buffer,32);
            };
            defn numeric(fd: Int) -> Int {
                let buffer: Ptr = Malloc#(32);
                term SysCall#(0,fd,buffer,32);
            };
        "#;
        let plan = plan_of(source, &["named", "numeric"]);
        assert!(plan.regions.contains("named"), "{plan:?}");
        assert!(plan.regions.contains("numeric"), "{plan:?}");
    }

    #[test]
    fn named_sendto_borrows_only_when_zerocopy_is_proved_absent() {
        // 2026-12-11: the portable spelling of a CONDITIONAL borrowing op. The
        // mask proof needs the constant lattice, so the constraint carries the
        // rule and the solver decides -- the walk site cannot.
        // Each defn OWNS a buffer (Malloc#) so the verdict shows up as a region
        // (reclaimable) or a barrier (retained). A bare parameter would leave the
        // plan empty and the test would pass by inspecting nothing.
        let source = r#"
            defn copies(sock: Int) -> Int {
                let buffer: Ptr = Malloc#(16);
                term SysCall#("SendTo",sock,buffer,16,0);
            };
            defn zero_copy(sock: Int) -> Int {
                let buffer: Ptr = Malloc#(16);
                term SysCall#("SendTo",sock,buffer,16,67108864);
            };
            defn dynamic(sock: Int, flags: Int) -> Int {
                let buffer: Ptr = Malloc#(16);
                term SysCall#("SendTo",sock,buffer,16,flags);
            };
        "#;
        let plan = plan_of(source, &["copies", "zero_copy", "dynamic"]);
        assert!(
            plan.regions.contains("copies"),
            "flags without MSG_ZEROCOPY copy the buffer: {plan:?}"
        );
        assert!(
            plan.barriers.contains("zero_copy"),
            "MSG_ZEROCOPY retains the buffer until notification: {plan:?}"
        );
        assert!(
            plan.barriers.contains("dynamic"),
            "unproven flags must stay capturing: {plan:?}"
        );
    }

    #[test]
    fn borrowing_op_names_resolve_and_agree_with_the_numeric_table() {
        // Config hygiene with a floor: a name nobody can resolve, or a name whose
        // number the numeric table does not classify, is a silent classification
        // gap. `Openat` is the documented exception — it is the bug this list
        // fixed (257 was absent from the numeric list while `open` was present).
        let ops =
            toml::from_str::<toml::Value>(include_str!("../../../config/memory-effects.toml"))
                .unwrap();
        let table =
            toml::from_str::<toml::Value>(include_str!("../../../config/syscall-table.toml"))
                .unwrap();
        let x86 = table["x86_64"].as_table().expect("x86_64 section");
        let numeric: BTreeSet<i64> = ops["linux_x86_64"]["synchronous_borrowing"]
            .as_array()
            .expect("numeric borrowing list")
            .iter()
            .filter_map(|value| value.as_integer())
            .collect();
        let names = ops["borrowing_ops"]
            .as_array()
            .expect("named borrowing list");
        assert!(
            names.len() >= 20,
            "the named list must not be empty (found {})",
            names.len()
        );
        for entry in names {
            let op = entry.as_str().expect("op name");
            let number = x86
                .get(op)
                .and_then(|row| row.get("n"))
                .and_then(|n| n.as_integer())
                .unwrap_or_else(|| panic!("{op} has no row in config/syscall-table.toml"));
            assert!(
                numeric.contains(&number) || op == "Openat",
                "{op} = {number} is classified by name but not by number"
            );
        }
    }
}
