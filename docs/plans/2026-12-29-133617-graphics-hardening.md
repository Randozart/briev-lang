---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T13:36:17+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8659d1be6abb8cc9029646abcc65800174747383"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-113438-control-liveness.md", "docs/plans/2026-12-29-115005-conformance-roots.md"]
---

# Briev first — reliable control flow and browser graphics

## Purpose

Prioritise compiler reliability over new Ars Mutandi gameplay. Make ordinary branching and shared calculations safe and predictable in browser graphics.

## Approach and alternatives

Reconcile the current fixes, qualify a reference path, extend the shared graphics plan, then enable each optimisation independently on evidence.

- A hand-tuned Hall can ship faster but hides compiler gaps. Keep it as a control. New stage annotations and eager evaluation would transfer semantic obligations to every author.

## Scope and documentation

Briev control dependencies, accelerated graphics, WebGL2 emission, browser ABI, verification and downstream qualification. This plan sets the order for the Ars workstream only.

## Verification

- Use the positive and negative gates below. Keep evidence outside the checkout and link dated results to this plan.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T13:36:17+01:00 — Plan created before implementation.

## What would let us trust the compiler?

A programmer can write a natural helper that chooses whether a fragment
needs an expensive result. The selected arm agrees with ordinary Briev.
A legal draw has predictable costs, an unsupported one points to the exact
choice and a practical repair. No hand-maintained GLSL, JavaScript patch,
invented state variable or explicit stage label should be necessary to
make the acceptance examples work.

Pause new dungeon features. Use isolated copies of the game for qualification.
Production incidents can still be fixed. This is a local priority within the
[compiler roadmap](../ROADMAP.md). Preserve its independent native, proof
and metaprogramming work. At integration, reconcile the queue with its owner.

## Starting evidence and limits

- Main advanced to ad71a39bb while the control and browser fixes were on
  8659d1be6, based on 1884fd927. The latter passed 5,112 quick selections,
  complementary conformance, 375 parity cases, 13 deterministic modules
  and browser replays. The aggregate runner failed Rust, Praetor and Clippy
  diagnostics without a compatible full baseline. Requalify after integration.
- The [graphics plan](../../src/graphics/plan.rs) already models constant,
  draw, instance, vertex and fragment rates. The [checker](../../src/graphics/mod.rs)
  accepts straight-line helpers. Extend that representation and the
  [graphics contract](../architecture/graphics-pipeline.md) under
  [SPEC §9.9](../../spec/SPEC.md#99-graphics-evaluation-and-rasterisation-staged).
  A value shared by a draw can still be recomputed at every fragment.
- Pin Ars Mutandi 62e4a52 and its audio dependency. The measured desktop
  GPU change at fixed resolution was roughly 2.33 to 2.07–2.12 ms. Reducing
  resolution also contributed to the larger phone-profile gain. Neither
  measures a compiler optimisation or a physical phone. Software rendering
  had intermittent sound timeouts on both builds. Keep first failures.

## Sequence and acceptance

Each numbered change gets its own regression, review and reversible commit.
Begin fixture capture alongside G0. G2 and G3 share one representation.
G4 depends on both. Only then experiment with G5 and G6 independently.

### G0 — Recover a trustworthy baseline

1. Inspect the current main checkout and branch ancestry. Start a clean
   integration worktree from committed main. Preserve concurrent edits.
   Capture the all-scope diagnostic baseline with matching tools, path and
   environment before applying the fixes. Record skipped and unavailable gates.
2. Reconcile the branch with new frontend work, especially pipeline roots,
   SPEC and BUGS. Replay guard-only reads, match guards, shadowing, loop
   bounds, unused controls and checkout-name filtering. Check event arguments
   after mutation, aligned Bool/Int/Float/String fields, memory growth, nested
   host calls, lifecycle replay, item scope, inline and split output.
3. Rebuild the untouched Hall. On a separate copy replace the wake sentinel
   with the real scalar field. A changed delay must reach the transaction
   on the next click. Demonstrate a deliberately stale value fails the test.
   Resolve any new diagnostic or miscompile before merging. Keep independent
   warning debt visible with owners and reproductions.

### G1 — Establish the reference before touching code generation

Extend [plan tests](../../tests/graphics_plan.rs) and the
[WebGL harness](../../tests/graphics_webgl.mjs). Pair small pure helpers
with ordinary Briev reference evaluations and expected pixels. Capture
current refusals. Include a draw switch, neighbouring pixels taking opposite
arms, nested choices, an expensive unused arm, and two visually distinct
outputs with identical input types. Mutate the predicate and confirm failure.
Freeze exact source, compiler, library, driver, browser, geometry, uniforms,
time, random seeds and precision tolerance before comparison. Assert
nonzero fixture, draw, pixel and timing counts.

### G2 — Express the decision once

Specify existing ordered guards, early term, match evaluation once, guarded
arms, exhaustiveness, fall-through, lexical scope and result types by
reference to ordinary Briev. First support pure, typed, total helpers with
one compatible result at every exit. Keep effects, recursion, loops and
conditional raster boundaries outside this slice with precise diagnostics.
Preserve later arms when an earlier guard fails. Do not equate independent
when statements with a first-match chain. Async describes scheduling.
It supplies neither a predicate nor a shader execution stage.

Represent structured choices, arm-local values and explicit result joins
with source spans and declaration identities in the shared plan. Retain
predicates as live inputs and prevent arm-local values escaping their scope.
Check renamed and shadowed bindings, missing results, wrong shapes and
unreachable arms. Keep every previously accepted straight-line draw valid.
Update SPEC and architecture with the first supported subset.

### G3 — Propagate control dependencies and legal placement

Track variability, permitted stages and control uniformity separately.
A varying predicate choosing two constants can produce a varying result.
Carry that fact through calls and joins. Check transfers, interpolation,
precision and uniform-control requirements before emission. Initially keep
raster crossings unconditional. Reject unsupported derivative operations
and illegal barriers. When derivatives are supported, require a uniform
positive case and a divergent negative case. Report the source span,
dependency chain, target constraint and a legal repair in diagnostics.
Extend explain graphics to show why a decision stays in a stage.
Test rebinding the same input from draw to vertex with no source rewrite.

### G4 — Lower a conservative WebGL2 reference

Emit structured GLSL ES decisions with local temporaries and a single
joined value. Evaluate the selector once. Keep operations inside the
chosen region unless speculation has been proved legal. Do not substitute
an eager blend for a conditional. Check both outcomes, edge pixels,
nested helpers, signed zero and other values within the declared numeric
contract. Inspect emitted code as well as readback. A driver may flatten a
branch. Correct pixels alone cannot establish avoided work. Keep a test
path with optional optimisations disabled for later comparisons.

### G5 — Remove redundant work in small, reversible steps

| Order | Candidate | Proof and counterexample |
|---|---|---|
| 1 | Fold known predicates and remove dead pure values | Preserve required diagnostics and observable failures. An unknown predicate keeps both arms. |
| 2 | Reuse a dominating pure expression | Match typed operands, precision, stage and control region. Sibling arms do not dominate each other. |
| 3 | Hoist invariant arithmetic | Require unchanged evaluation semantics, legal resources and an actual cheaper placement. A draw input alone provides no once-per-draw execution site. |
| 4 | Choose a branch or equivalent select | Require safe evaluation of both operands for an eager select. Compare coherent and alternating masks at several coverages. |

Start within a stage. Moving nonlinear lighting across interpolation changes
the picture. Host precomputation needs an explicit binding and update
contract, invalidation tests and a measured win after upload cost. Defer
it until those conditions hold. Keep deterministic traversal and record
why each opportunity was taken or declined. Disable an unproven rewrite.

### G6 — Make the Hall a falsifiable application test

Compare the pinned compiler and source, candidate compiler with unchanged
source, and candidate with idiomatic guarded helpers, each at identical
settings. Also compare candidate optimisations off and on for identical
guarded source. Trial a conservative footprint around flame work and an
inactive invocation. Check zero fuel, edge flicker, overlapping lamps,
occlusion, crystal transmission, moving camera, resize and cue expiry.
Never discard partial glow at the mask boundary.

Use warmed interleaved runs with GPU timer disjoint samples discarded
and counted. Record distributions of GPU time, frame intervals, input
to visible response, stalls, CPU work, shader startup and bundle size.
Measure idle and sustained movement separately. Include a physical phone,
desktop GPU and software correctness run. Compare Sharp and Balanced
separately. Investigate sound timeouts with a recorded event timeline.
Keep real-time assertions and repeat against the control under equal load.

Predeclare acceptable image error, device frame budget, measurement noise
and regression limits from repeated baseline runs. A speed claim fails if
the win disappears at fixed resolution, falls inside noise, worsens tail
latency beyond the agreed limit or changes observable behaviour. A correct
neutral implementation can ship with the optimisation disabled. Record
missing hardware as unverified. Never infer phone latency from desktop FPS.

## Release discipline and return to gameplay

For compiler changes run the repository checklist on frozen inputs,
including quick plus complementary conformance, focused browser and
graphics fixtures, build warning comparison, changed-directory Praetor,
optimised IR and applicable determinism, toolchain, proof and device gates.
Run the full gate before pushing shared analysis. Record compiler and
stdlib revisions together. Keep manifests, first failures, images and
traces in private evidence storage. Link results through dated follow-ups.
Update the bug ledger, architecture, reference examples and roadmap as
coverage actually changes.

Resume gameplay when G0–G4 are integrated, G5 candidates have explicit
enable or defer decisions, and G6 demonstrates a qualified compiler on
the target devices. Require two clean rebuilds, a second unrelated draw
using the same facilities, no unexplained wrong results, crashes or new
diagnostics, and a tested rollback to the pinned release. Reopen the
smallest failing gate whenever an application needs a compiler workaround.
A missing phone run leaves mobile qualification open. Future WebGPU,
native graphics, arbitrary loops and global warning cleanup have separate
acceptance criteria and do not hold this milestone open.
