---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T14:30:34+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "44169c8c7e6cecd7b415e48ef533284b3bf65aeb"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-27-132331-guarded-bindings-and-parallel-qualification.md"]
---

# optout-proof-and-artifact-parity

## Purpose

Resolve eight AST opt-out regressions and same-source CI unpack freshness refusal recorded at 44169c8c7.

## Approach and alternatives

Share HIR ownership analysis, keep AST emission as a control, retain exact expression identities for proof consumers. Verify packaged inputs at producer and installation.

- Excluding tests, indiscriminate timestamp updates and matching by spelling would hide failures. Disprove with changed inputs and unproved sites.

## Scope and documentation

Backend analysis and LLVM routing, artifact workflow, regression tests. Preserve proof rationale. Update HIR authority, roadmap and BUGS. No syntax change.

## Verification

- Run prior failures in both modes, CI fixture tests and stale controls, quick, conformance, build, Praetor, full workspace and opt-out nightly. Reject identity mismatches or freshened stale binaries.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-27T14:30:34+01:00 — Plan created before implementation.

## 27 December 2026 — Implementation and disproof

The [previous integration](2026-12-27-132331-guarded-bindings-and-parallel-qualification.md)
reproduced eight failures with AST emission and an independent refusal after
unpacking an older compiler into a newer checkout.

* Ownership now uses one registered HIR solve. An opt-out previously
  manufactured empty placement and frame plans, and never ran the solver
  that supplies owner timings. Retain the independent AST audit and
  diagnostic comparison. Overwrite decisions use the same reclamation plan.
* Where the statement walk pairs a source initializer or assignment with
  final HIR, look through that expression for division, remainder or an
  allocation carrying explicit-free evidence. Route the paired value to
  the existing HIR operand emitter so the actual use carries its own ID.
  This selects the consumer. Only its normal checks may authorize a rewrite.
  Unsupported shapes keep their existing fallback. The default emitter
  returns immediately without the additional walk.
* The first version checked only the root operation. All 21 selected tests
  passed in each mode. A nested initializer and assignment then failed
  in AST mode with two signed divides and a signed remainder. After the
  walk, the one division with no premise stays signed and the nonnegative
  uses get shift and mask. All 22 controls passed separately in both modes.
* The nightly now follows the existing workspace order. Restore the
  revision and checksum verified artifact, build the compiler locally,
  run freshness and only then start nextest. This incurs a build on the
  runner but preserves rejection of changed sources. A cross-machine
  source manifest would avoid some rebuilds and would need to cover
  omitted, generated and extra inputs. The job-specific test failed
  before the fix because the nightly had no local release build. All
  12 CI controls passed after the change. Hosted execution remains
  separate from local reproduction.
* Free Agnes workers contributed workflow ordering checks and suggested
  arithmetic controls. The integration uses a single parameterized check
  and includes an unproved operand in the same function. The earlier
  proposal with only unproved operands would not detect a dropped proof.

## 14:42 CET — Release controls and remaining proof coverage

Release compiler SHA-256
`165482d03ac4513e2feebc1103f0bf41be03bb3440a047202e3077868cc33abe`
compiled the nested case with a runtime second parameter on both routes.
With x=17 and y=-17,0,17 both produced 3,5,7. LLVM verified before
and after O3. Transaction IR contained one logical shift, one mask and
one signed division. The corresponding defn produced the same answers
using two signed divisions and one signed remainder. The parameter range
producer [contract_param_intervals](../../src/hir/fact_layer.rs) accepts
transactions only. Before extending that producer, establish which
definition preconditions are discharged for every reachable call,
including foreign entry and fallback behavior. A declaration by itself
cannot establish that all callers satisfy a predicate. This is a missed
optimization opportunity, with no wrong value observed.

Praetor reported 843 outstanding findings across src/backend including
575 in LLVM, matching the clean worktree at 44169c8c7. The changed
driver's measured cyclomatic and cognitive complexity fell from 48 and
95 to 46 and 89. Both remain above the target. Workflow and script-test
directory scans reported no findings.

## 15:06 CET — Final local verification

Quick passed 4,699 compiler library tests, 245 integrations, 85 verifier
tests and the additional groups of three and six. The separate conformance
sweep, build and rustfmt checks passed. The full default workspace passed
5,839 tests with 24 skipped. The nightly AST selection passed 5,837 with
26 skipped, including the two existing HIR-only exclusions. Both used
258 binaries. No new exclusions. The release executable checksum still
matched after the suites. The hosted runner and its archive transfer have
not yet been exercised by the updated nightly.
