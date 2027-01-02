# Checked immutable text observations (#348)

Created 2027-01-02T16:26:11+01:00 Europe/Amsterdam at 931935492. Builds on
[sequence versions](2027-01-02-115435-collection-count-integration.md).

Extend the body verifier's checked HIR sequence flow. Test literal UTF-8
and zero bytes, concatenation, empty and nonempty slices, byte reads via
StringData#, bounded prefix and suffix comparisons, and concrete false
claims. Retain the checked helper effect and alias rules. Refuse uncertain
writes, casts, bounds, overflow and excessive work. A length comparison
cannot establish equal contents. Avoid library function name recognition
and unbounded compile-time materialization. A mismatch with either execution
mode or an invalidated fact reaching a proof falsifies this design.

Capture baseline CLI verdicts before Rust changes. Verify observations with
native code and the interpreter. Run body, verifier, report and solver tests,
build and Praetor deltas, link checks, quick, conformance and full. Update
projection rationale, verifier architecture, SPEC verification status and
roadmap. No language syntax change. Evidence in ~/.cache/briev-348-1542.

## 2027-01-02 16:33 CET · HIR amendment

Only two of the first 24 declarations proved on the parent. The first
candidate still skipped all three concatenation cases. The CLI's checked
HIR uses Concat after rewriting Add and had no result type, even with
two typed string operands. Preserve the result centrally for matching
standard text operands using the protocol binding. Do not infer it from
the expected local annotation. Check unsupported operands and rerun the
HIR tests. A combined execution probe returned 32 in the interpreter and
both optimized native emitters.

## 2027-01-02 16:38 CET · Disproof and acceptance

Run `brievc build tests/fixtures/verification_text.bv --llvm --out "$out" --verify-bodies --verify-report "$out/report.json"`
with an existing temporary output directory. Count declarations belonging
to that fixture separately from imported code. On 931935492 the original
24 controls gave two independent proofs (empty and embedded-zero lengths)
and 22 skips, including the true prefix and its false negation. On the
expanded fixture the development run gave 17 independent proofs, 16 skips
and two violations. Exit 1 is deliberate. The false prefix claim returns
1 and unequal contents of equal length return 0. An alias write, unknown
call, split scalar, overflowing offset and out-of-bounds load must stay
unproved. The doubling test pairs four successful doublings with 64 that
must stop. This is a fixture comparison, with no corpus gain inferred.

Replay with `cargo test -p briev-compiler --test verify_report` and
`cargo test -p briev-compiler --test interpreter_corpus_parity`. Also run
`cargo test -p briev-compiler --lib analysis::verify_bodies`,
`cargo test -p briev-compiler --lib hir::typing`,
`cargo test -p briev-verify`, the ignored solver boundary tests,
`bash scripts/gate.sh quick`, the conformance sweep and
`bash scripts/gate.sh full`. Keep final logs outside the source tree
in the evidence directory above and record summaries with the commit.
