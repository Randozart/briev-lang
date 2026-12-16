---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T09:38:16+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0a0ec2bcb986783a98abb7e05b2f1506a21f0ef3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093604-open-issue-roadmap.md"]
---

# open-issue-execution

## Purpose

Start every open Briev issue and the integer foreach follow-up through bounded parallel work packages.

## Approach and alternatives

Give each issue a first action and delivery gate, use disjoint implementation ownership, and merge tested slices locally.

- Keep prerequisite and acceptance evidence in the individual plans. Use read-only probes for work that shares compiler files or still needs a language decision.

## Scope and documentation

All 31 issues from the verified roadmap, plus integer-bound foreach, cumulative local verification, and upstream reconciliation.

## Verification

- Check complete issue coverage, collect worker results, and exercise each landed slice through its normal CLI and project gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T09:38:16+01:00 — Plan created before implementation.

## Work packages

The [roadmap ledger](2026-12-16-093604-open-issue-roadmap.md) remains the
status inventory. The packages below give each item an initial action and
a condition for considering it delivered. Capture the current main
revision and keep separate evidence paths for each worker. The coordinator
owns the index, commits, full gate, and GitHub reconciliation.

| Package | First action | Delivery evidence |
| --- | --- | --- |
| Native A, #259, #260, #264–266, #271 | Review the existing fixes against issue acceptance before proposing any closure. | Explicit entry runs; PTX diagnostic points to a supported import; bundled, split and reactive browser cases; prepared CUDA parity on both cards. |
| Native B, #261, #270, #273 | Probe explicit sync groups through analysis and native dispatch, including worker zero. Compare one inference stage with the ordinary completion-node shape. | Join fired members, publish only after completion, reject a true overlap, validate Q15–Q18 goldens and retain an independent-worker control. |
| Native C, #254 | Trace the initializer allocation, last use, and hosted exit in both emitters. | No leak on normal and early managed exit, retained alias survives, old compiler fails the leak control, per-iteration memory remains bounded. |
| Data A, #262, #274, #275 | Inventory existing pointer indexing and slice operations, then derive a read/write interval carried through a txn call. | Prove adjacent slices and reject overlap, escapes and unknown bounds; compare one inference stage with its gather-based control. |
| Data B, #276 | Run a lowering matrix for the existing atomic names and address forms. | Check width and ordering in LLVM, run a producer/consumer test, diagnose shared ordinary and atomic accesses when aliasing is proved. |
| Data C, #277, #285 | Reproduce the linked leaf-accessor overhead and the separate-rounding case. | Matched geometry and output before timing; show why the existing call survives; compare exact and approximate arithmetic across calls. |
| Tooling A, #278, #282 | Trace the analysis reasons retained for thread, acceleration and reclaim, then identify the runtime hooks for sample, fire, and join. | Explain the original source decision, preserve exit statuses, diagnose no eligible guard versus an unfinished worker, keep default output and cost. |
| Tooling B, #279, #283 | Find the current flush path and test process configuration; prototype compatible test directives in the existing harness. | Verify pipe visibility and default buffering; isolate each test environment, preserve golden output, bound timeouts, retain diagnostic output. |
| GPU A, #272, #281 | Reproduce the rejected GPU partition and inventory byte-port type/width handling. | Separate affine alias proof from unique guarded writer proof, reject collisions, validate exact bytes and tail behavior on device. |
| GPU B, #280, #284 | Measure a prepared GEMV with transfer tracing and audit the existing .abv guide. | Same-geometry correctness for 100 launches, confirm resident weights and transfer counts, document the qualified geometry and remaining API gap. |
| Library, #286 | Audit the byte protocol, UTF-8 conversion and string builder. | Character and byte values remain distinct, invalid UTF-8 policy is exercised, building a 512-byte input scales linearly. |
| RBV A, #267–269 | Probe existing document blocks and dependency plumbing, then implement the authored head first. | Escaped bundled/split metadata, build-time Markdown with source origins, deterministic staged static publishing that preserves prior output on failure. |
| RBV B, #288 | Try existing imports using two independent pages and one shared definition before adding syntax. | Browser handles independent named instances, source-local binding errors, and bundled/split HTTP loading. |
| RBV C, #289 | Identify an existing browser-capable Briev engine and define a bounded script subset. | Two isolated editor instances, valid and invalid formatted/unformatted examples, stop/restart, lazy loading, fallback code, and isolation from page data and host capabilities. |
| Language follow-up, integer foreach | Pin the native lowering failure and find the common checked-AST/HIR lowering point. | Single evaluation of the integer bound, equivalent explicit range, empty and negative inputs, retained proof facts and collection iteration parity. |
| Coordination, #287 | Use the roadmap ledger to review all child evidence and keep publication separate from verification. | Every open issue has a result, a concrete remaining gate, or a decision it needs. |

## Ownership and merge order

- Native worker owns analysis and runtime phase probes. Treat ownership
  reclamation as a separate patch surface. Gather both proofs before touching
  shared LLVM emission from two places.
- Tooling worker owns the harness first, then probes diagnostics and library
  entry points. Compiler explain and runtime instrumentation follow the
  phase and GPU proof seams.
- RBV worker owns parser/view and publishing probes. Land component import
  evidence early and gate playground integration on a qualified browser
  execution boundary.
- The coordinator tracks the remaining data and GPU probes, validates
  architecture decisions, and lands independent verified slices. Do not mix
  unfinished worker edits into a commit or push through another session.

Read the linked per-issue plans before editing. A package that changes code
adds or extends its own dated work plan and preserves the repository gates.
Use the normal native entry, HIR and AST comparison when applicable, LLVM
verification and device checks at matched geometry. Compare performance
only against a qualified baseline. Record vendor/model advice separately
from executed evidence.

## 2026-12-16T09:40:06+01:00 — Architecture scope

Record the author's syntax and semantics decisions in the architecture
reference. Keep designed behavior and current compiler coverage explicit.
Link the record from the language reference and concurrency architecture.
Verify source examples against the current compiler where supported and
check the affected Markdown links and diff before committing. Reuse existing
syntax where it expresses the requirement. Keep unresolved design and
implementation questions in the relevant work packages.

## 2026-12-16T09:41:34+01:00 — Delegation preference

The author requested that the Codex VITRIOL delegation skill record DeepSeek
4.1 Flash as the default for eligible non-GPT Briev delegation, with early
and parallel use where practical. Keep local Kintsugi for private or
explicitly local tasks. Retain the current provider adapter and verify the
skill's metadata and text after updating it. The skill is maintained outside
this repository.

## 2026-12-16T09:43:00+01:00 — First evidence

- Native A replayed explicit entry and PTX diagnostics. Existing browser and
  two-device CUDA records remain relevant. Fresh browser coverage was
  obtained separately for #288. Fresh prepared CUDA replay was unavailable
  from the worker environment.
- Native B isolated a missing wrapped-node resource summary. Collect
  `SyncGroup` effects before adding threaded group dispatch. Check ordinary
  publication after the barrier and preserve the overlapping-writer check.
- Native C measured 152 more live bytes for global versus local initialization
  across both emitters and managed exits in a matched allocation-count probe.
  Begin with ownership derivation for top-level initializers.
- RBV B replayed two pages in bundled and split Chromium builds. Shared
  instances update independently. Imported binding errors lose source
  provenance, and explicit IDs can collide across instances. RBV A isolated
  the authored-head parser seam, inert Markdown attribute and missing staged
  publish path. RBV C confirmed that an offline browser-target compiler
  build stops at the randomness dependency.
- Local Kintsugi and DeepSeek 4.1 Flash proposed controls for Data A–C and
  GPU A–B. Keep performance A/B at identical work and output. Use separately
  rounded inputs that distinguish contraction, and use forced re-upload and
  stale scheduler state as distinct prepared-session controls. A device
  buffer written by a kernel may legitimately remain resident.
- Data B baseline at `0a0ec2bcb`: the normalizer rejects `AtomicAddAt#`
  before its existing backend handler can run. `AtomicAdd#` with omitted
  ordering emits verified `seq_cst`; with `relaxed`, it emits `unordered`
  and LLVM rejects the RMW. Explicit `seq` fails parsing. Pin these
  independent failures before changing lowering.
- Tooling B implemented fixture-local `ENV` for #283. Timeout remains
  pending. See the [fixture ENV plan](2026-12-16-094027-test-runner-fixture-env.md).

## 2026-12-16T09:51:05+01:00 — Follow-up probes and work-set design

- #262 reproduces on the current compiler. The native thread gate rejects
  adjacent `0..8` and `8..16` writes to the same array by name. Start by
  carrying the existing loop bounds into an access interval proof.
- #272 has two independent proof gaps. An inline affine write can compile
  while a write through an equivalent body-local alias is rejected.
  Inlining the guarded row index still rejects. Debug also exposed an
  order-only HIR/AST discrepancy in G002 diagnostics. Sort the per-field
  AST diagnostics and preserve the exact comparison before fixing proofs.
- #277 linked evidence pins the false ownership region to `PtrAdd#`
  producing a fictitious allocation in both reclamation walkers. Model
  pointer derivation with provenance and retain genuine allocation
  behavior. The scratch A/B preserved the checksum and eliminated the
  accessor calls.
- #285 already has `exact defn` and `approx defn`. The native link's
  global fast-math startup mode flushes subnormals even on the exact
  path. Relinking without that global mode preserved the subnormal
  and retained FMA for the approximate control.
- #280 prepared reduction executes successfully on both RTX 3060s.
  An Nsight graph-node trace shows 200 kernel invocations across 100
  checked executions, one 8,672-byte projection upload, 200 eight-byte
  HtoD copies, and 100 eight-byte readbacks. Measure a representative GEMV
  and qualify its per-launch timing before calling the issue delivered.
- Explore runtime-sized, strided and filtered logical work sets after
  the #262 and #272 proof foundations. Keep physical affinity explicit.
  [Architecture proposal](../architecture/language-decisions-2026-12-16.md#variable-work-sets-and-worker-affinity)
