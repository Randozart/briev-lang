---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T09:15:41+01:00"
timezone: "Europe/Amsterdam"
status: "in-progress"
baseline_commit: "f5fb1586e63d8e543341aca97b52dfdae3f58564"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md"]
---

# HIR corpus coverage and cast integrity

## Purpose

Begin M0, M1 and the M3 execution controls on the published parent.

## Approach and alternatives

Retain the existing audit and graph resolver. Pin root counts and known paths, check typed routes for known sources and observe aggregate field values after execution.

- A count misses replacement files. A presence check accepts corrupted steps. Register names alone cannot establish the value crossing an ABI.

## Scope and documentation

Check corpus membership and parsing, compare stored cast routes to current graph steps and replay #314 through two wasm32 calls. Update backend contracts and BUGS. Preserve the existing rationale and syntax.

## Verification

- Run corruption and omission controls, focused Rust tests in both emitter modes, build, quick, complementary conformance, Praetor and cross-target IR checks. Keep logs outside the source tree in briev-stage.SWp7PTy4.

## Results and evidence

Parent f5fb1586e passed 5,421 full tests with 22 skipped. The baseline
audit parsed 168 Tier 1 and 107 library files. DeepSeek V4.1 Flash drafted
the audit, verifier and wasm32 execution test. A separate worker proposed
the corruption controls. Integration shared the mutation helper and
simplified manifest handling.

On the parent all three corruptions returned success. The candidate
audit rejected a renamed lib/std/array.bv despite the same count and
reported the parse error in an extra malformed file. The wasm32 fixture
returned 49. Changing the second call's last argument from 4 to 5 yielded
57 and failed the assertion. The project still needs coverage of unknown
sources, unvisited expression positions and actual cast consumption.
See the [priority plan](2026-12-21-085316-compiler-correctness-by-stage.md).
Final logs belong to the external evidence directory above.

## Change history

- 2026-12-21T09:15:41+01:00 — Plan created before implementation.

## 2026-12-21 · Cross-target amendment

The first sweep checked 211 programs per target. AArch64 passed all.
Wasm32 refused two additional fixtures beyond the existing physical
register refusal. The explicit literal domain check from a6fcdfd03
correctly rejects 1000000000000 and 4294967295 as signed 32-bit words.
Two additional DeepSeek workers proposed exact Int64 references.
Use the wide float reference directly. For the four-byte load, convert
the already wide mask to the native result width. Preserve every byte
assertion, both golden files, IR skeleton and target baselines.
The isolated native runs matched both goldens byte for byte and the
wasm32 builds emitted verified IR. Repeat the sweeps and local gates on
the integrated inputs. Uncast library constants remain a separate issue.

## 2026-12-21 · Reclamation amendment

The native skeleton control caught an entry region becoming a barrier
after an explicit signed width refinement. The pre-change and candidate
IR differ in region management and the corresponding function attribute.
BRIEV_DIAG_RECLAMATION identified the unsupported cast. Preserve the
skeleton. Classify only proven scalar width changes in the shared
reclamation analysis, preserving the copied alias and retaining registered
conversions, user operators and unknown cases. Test AST and HIR agreement,
the existing skeleton, escape controls, the bounded ownership harnesses
and the complete local gates. Reject if a genuinely unknown effect becomes
eligible for a region. Document the invariant in the ownership notes.
