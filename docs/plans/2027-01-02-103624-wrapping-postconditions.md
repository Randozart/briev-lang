# Sound signed arithmetic in body postconditions

Created 2027-01-02T10:36:24+01:00 Europe/Amsterdam at 7307f6c28. Issue #353 blocks
the overflow control in #347. Reproduce the universal false proof,
explicit counterexample and bounded control before changing code.
Use wrapping 64-bit semantics for exact values and conservative checked
bounds for symbolic comparisons. Saturating bounds can exclude reachable
values. Reject any approach that accepts wraparound as monotonic or
breaks justified bounded proofs. Inspect adjacent arithmetic rules.

Preserve rationale, document arithmetic limits, update BUGS and roadmap.
Check both symbolic and explicit solver paths, CLI, boundary controls,
build warnings, Praetor deltas, links, focused suites, quick, complementary
conformance and full in ~/.cache/briev-wrap-1036 on an isolated matching
tree. No language or runtime semantics change.

## 10:41 CET · Red controls and first candidate

Three DeepSeek Flash briefs proposed checked endpoints, signed product
corners, counterexamples and solver controls. Baseline red.json falsely
proves eight claims, including the universal increment, unbounded
product, zero-capable multiplier and negative sum. Explicit MAX already
violates its contract. The first implementation rejected a valid #313
constant-shift proof because value_bound handled raw literals only.
Use the shared constant evaluator for both operands and retain the #313
gate. Keep the masked offset rationale and reuse interval classification.

## 10:44 CET · Updated candidate

With managed Z3 4.13.0 and again with no executable on PATH and an
empty XDG data root, all 14 CLI verdicts agreed. Eight false universal
claims remained unproven, two concrete contradictions were violations
and four bounded controls were independent proofs. The explicit witness
was -9223372036854775808. The direct SMT counterexample query was SAT
for n >= 0 and UNSAT with the strict upper bound. The #313 test passed.
A zero multiplier literal folds before comparison. The variable factor
in [0,1] independently exercises the multiplication rule.

Final validation includes explicit ignored solver_boundary tests,
issue313_const_shift_bounds, the signed-order CLI with Z3 unavailable
and a comparison of both complete fixture reports by name and verdict.

## 11:18 CET · Integrate concurrent PR #354

PR #354 at c1eb46f76 independently implemented checked bounds and
is the parent of #355. Integrate both histories to retain that
dependency. Preserve its signed minimum, mask boundary, ordering and
CLI cases, folded identifier comparisons and mask helper. Use the
local equivalent interval implementation, combined rationale, flipped
comparisons, solver tests and explicit negative controls. First tree
8a74f680a passed quick (5230), conformance and full (6239). Repeat
the gates on the merged tree before publishing.
