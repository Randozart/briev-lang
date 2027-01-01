# Dynamic range execution

Created 2027-01-01T14:32:18+01:00 Europe/Amsterdam on d5def590d.
Follow [range proofs](2027-01-01-120814-range-proofs-and-read-costs.md)
and [SPEC §11.3.1](../../spec/SPEC.md#1131-dynamic-range-patterns).

Reproduce variable lower rejection and upper-bound interpreter drift.
Parse full endpoint expressions without changing iterable precedence or
pattern alternatives. Check compatible comparisons, record HIR reads
before pattern bindings, evaluate only reached bounds in order, and
preserve early exits. Keep existing literal proofs. Only omit fallback
with stable unguarded coverage evidence. Avoid relying on mutable names
or rewriting guards as unconditional promises. Test endpoints, effects,
overlap, scope and negative coverage in interpreter, LLVM and checker.
No performance changes. Keep rationale, update spec status, tutorial,
architecture, bugs and roadmap. Verify focused cases, optimized IR,
build warnings, Praetor delta, links, quick, complementary conformance
and full workspace. Evidence in ~/.cache/briev-dyn-1431.

## 2027-01-01 14:45 CET · implementation and validation

Five DeepSeek V4.1 Flash workers proposed parser, runtime, coverage,
LLVM and test changes. Two additional reviews identified a shadowed
parameter counterexample and an ambiguous test exit code. The integrated
checker uses existing comparison admission and callgate facts, without
re-inferring the subject. Interval misses add only the complementary
upper comparison after establishing the lower test. It stops before
a guard, unstable expression or unhandled alternative. HIR visits both
bounds before binding. No new tokens or highlighting rules are needed.
The quick reference holds the live example. The tutorial is archived.

The old compiler failed both initial regression tests. The interpreter
returned 0 instead of 7 and parsing failed on the negative lower bound.
A reached exit then produced interpreter equilibrium and an undefined
LLVM register. The reactor now propagates expression exits. Both LLVM
routes branch around subsequent alternatives and avoid comparing the
result of a terminated block. The focused run passed 12 parity tests
and a separate HIR effect test. Nine programs returned the expected
codes with optimized IR in each emission mode. Repeat against the final
tree. Nested payload ranges currently receive a diagnostic because the
native payload test cannot yet dispatch on a range. Keep field contract
projection literal-only until the checked bounds are demonstrably stable.

Final evidence in the directory above includes the frozen tree and
hashes, build, diagnostics, links, optimized IR probes, quick, conformance
and full logs. Compare Praetor against d5def590d with the same project
configuration. The root baseline has 2,133 unproven diagnostics. Use
`cargo build`, `bash scripts/gate.sh quick`,
`cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`
and `bash scripts/gate.sh full`. No kernel addressing changes or new
bounded proof claims.

## 2027-01-01 15:13 CET · width budget

The first workspace run passed 6,225 tests and failed the width budget
check. Lazy alternative control flow removed two hardcoded i64 comparisons.
Lower the emit_expr.rs budget from 416 to the measured 414 and rerun all
gates. Preserve the failing full log as full-first.
