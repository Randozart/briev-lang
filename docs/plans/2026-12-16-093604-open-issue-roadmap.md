---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T09:36:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2a9cf244765370f8daf081834fc5d52fae962650"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-225220-process-global-ownership.md", "docs/plans/2026-12-15-231249-rbv-document-publishing.md", "docs/plans/2026-12-16-073116-ordered-threaded-eligibility.md", "docs/plans/2026-12-16-093218-callable-return-and-iteration-docs.md"]
---

# open-issue-roadmap

## Purpose

Reconcile all 31 open GitHub issues with local and upstream evidence and sequence Briev's native, inference, and documentation work.

## Approach and alternatives

Land and qualify native correctness first, build on existing Briev syntax, and give independent publishing work its own track.

- Use the existing detailed plans as the implementation records. Keep the roadmap as their index and defer new syntax until an executable probe demonstrates a semantic need.

## Scope and documentation

GitHub issues #254–289 that are open, plus the agreed callable and foreach documentation follow-up.

## Verification

- Check every open issue is mapped exactly once in the issue ledger. Verify local references and validate each delivery against the existing detailed plan and repo gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T09:36:04+01:00 — Plan created before implementation.

## Baseline and decisions

GitHub reported 31 open issues and no open pull requests on December 16.
Remote main was `c9dfff0c3`, qualified by the 5,022-test full gate. The
local branch also contained the worker-zero fix `a051835fd`, native ordered
eligibility `9ce34f246`, and the return and iteration documentation
`2a9cf2447`. The latter changes need publication and CI verification.
Issue #287 is the inference roadmap index. Keep it linked to delivery
evidence for its child issues.

Use `sync<group>` to join the members that fired. A publication node
observes completed outputs on a later eligibility sample and may advance
an ordinary phase variable. Keep its explicit completion predicate until
the compiler can prove the needed facts. A guard sample before release
cannot by itself justify a body changing a coactive body's precondition.
A mutable slice must carry bounds, provenance, lifetime and a write
footprint through a call. Use a txn or the owning node for caller-visible
mutation. Confirm any existing defn input-mutation exception before
depending on it.

Keep arrowless result inference and optional defn contracts. A value tail
or explicit value term can infer the result. A body with neither infers
Void. The separate integer-bound foreach proposal gives an Int expression
the same bounds and proof facts as the explicit zero-based range, with
one evaluation of the bound. The present compiler accepts a bare Int in
check and panics in native lowering. Include that reproducer in the
follow-up even though the GitHub inventory has no separate issue for it.

## Issue ledger

| Issue | Status and remaining work |
| --- | --- |
| [#254](https://github.com/Randozart/briev-lang/issues/254) | Native ownership. Reclaim proven private initializer allocations on managed exits and diagnose unknown ownership at the escape boundary. |
| [#259](https://github.com/Randozart/briev-lang/issues/259) | Tracker review. A function named main has ordinary callable semantics. An explicit entry that calls it and ends the process is the migration control. |
| [#260](https://github.com/Randozart/briev-lang/issues/260) | Tracker review. The requested diagnostic names the unsupported host array write and points to native GPU imports. |
| [#261](https://github.com/Randozart/briev-lang/issues/261) | Stable conjunct exclusion is implemented. Qualify mutable cases through the worker phase track. |
| [#262](https://github.com/Randozart/briev-lang/issues/262) | Diagnostic delivered. Carry proven read/write intervals through the region analysis in #275. |
| [#264](https://github.com/Randozart/briev-lang/issues/264) | Fixed in d79a4887e. Reconcile browser evidence and issue state. |
| [#265](https://github.com/Randozart/briev-lang/issues/265) | Fixed in 6c07b5958. Reconcile bundled, split and reactive browser evidence and issue state. |
| [#266](https://github.com/Randozart/briev-lang/issues/266) | Fixed in 124c47082. Reconcile literal, entity and source-location evidence. |
| [#267](https://github.com/Randozart/briev-lang/issues/267) | Implement authored HTML head metadata in both RBV output modes. |
| [#268](https://github.com/Randozart/briev-lang/issues/268) | Implement staged static publishing, assets and local reference validation. |
| [#269](https://github.com/Randozart/briev-lang/issues/269) | Implement build-time b-markdown with origin-preserving links and rebuild dependencies. |
| [#270](https://github.com/Randozart/briev-lang/issues/270) | Local commits close worker-zero bypass and support provable ordered scalar guards. Q15 still rejects coactive phase writes. |
| [#271](https://github.com/Randozart/briev-lang/issues/271) | Fixed in cf4ef7517. Reconcile two-device CUDA qualification and issue state. |
| [#272](https://github.com/Randozart/briev-lang/issues/272) | Prove local affine aliases and independently prove a unique writer for a guarded subgroup projection. Keep the eligibility failure attached to the original source index. |
| [#273](https://github.com/Randozart/briev-lang/issues/273) | Qualify native sync group joins and completion handoff on the four inference reactors. |
| [#274](https://github.com/Randozart/briev-lang/issues/274) | Specify bounded mutable views and caller-visible txn effects. Enable shared callable bodies. |
| [#275](https://github.com/Randozart/briev-lang/issues/275) | Prove disjoint regions first. Qualify persistent worker-local storage only if ordinary scratch cannot express the needed lifetime. |
| [#276](https://github.com/Randozart/briev-lang/issues/276) | Audit existing atomic intrinsics across typechecking, normalization, LLVM and runtime. Exercise ordering and mixed ordinary/atomic access. |
| [#277](https://github.com/Randozart/briev-lang/issues/277) | Derive a general inlining fix from measured linked decode output. |
| [#278](https://github.com/Randozart/briev-lang/issues/278) | Add opt-in reactor trace and distinguish an idle scheduler from a worker that entered and failed to complete. |
| [#279](https://github.com/Randozart/briev-lang/issues/279) | Expose stdout flush through std/io and qualify line buffering for pipes. |
| [#280](https://github.com/Randozart/briev-lang/issues/280) | Measure the existing prepared-session reuse path and isolate any missing rearm or launch operation. |
| [#281](https://github.com/Randozart/briev-lang/issues/281) | Qualify typed byte ports and exact byte transfers across host and device. |
| [#282](https://github.com/Randozart/briev-lang/issues/282) | Expose source-level analysis reasons for thread, acceleration and reclamation. |
| [#283](https://github.com/Randozart/briev-lang/issues/283) | Add test-local environment and timeouts with diagnostics on timeout. |
| [#284](https://github.com/Randozart/briev-lang/issues/284) | Write the .abv guide around a qualified GEMV and label its measured CUDA geometry. |
| [#285](https://github.com/Randozart/briev-lang/issues/285) | Qualify exact arithmetic through calls and linked code, and add width-preserving bit conversion. |
| [#286](https://github.com/Randozart/briev-lang/issues/286) | Use typed bytes, UTF-8 validation with an explicit invalid-input policy, and builder-based linear assembly. |
| [#287](https://github.com/Randozart/briev-lang/issues/287) | Roadmap index for #273–286. |
| [#288](https://github.com/Randozart/briev-lang/issues/288) | Probe native RBV imports first. Qualify two pages sharing a component, instance isolation and imported-source diagnostics. |
| [#289](https://github.com/Randozart/briev-lang/issues/289) | Qualify browser-local evaluation of small scripts with bounded execution, isolated embeds and readable fallback code. |

## Delivery order and acceptance

1. **Publish and reconcile.** Run the required full gate for the local
   shared-analysis commits before pushing. Verify remote HEAD and CI, then
   reconcile issues with their acceptance evidence. Verify issue states
   after any authorized transitions rather than assuming a push closed
   them. Use the existing [worker eligibility plan](2026-12-16-073116-ordered-threaded-eligibility.md)
   and [return documentation plan](2026-12-16-093218-callable-return-and-iteration-docs.md).
2. **Native phase handoff and allocation safety.** First build a two-worker
   sync group with a separate publication node and a negative coactive
   writer control. Verify that only fired members participate in the join,
   publication observes fresh outputs, and late plugin edits recheck the
   proof. Then port one Q15 stage and validate it before migrating the other
   reactors. The unchanged programs requested in #273 remain a separate
   acceptance check. Verify original goldens or record the exact authored
   migration required. In parallel, follow the
   [ownership plan](2026-12-14-225220-process-global-ownership.md) for normal
   exit and early endprogram on both emitters, keeping borrowed and retained
   aliases valid and proving the leak test catches the old behavior.
3. **Diagnostics while the phase and GPU probes are small.** Land structured
   reasons before expanding the proofs. Reuse those reasons for explain
   output, and use runtime traces for sample, release, fire and completion.
   Test stable stderr and exit status, runtime timeout behavior, and golden
   isolation. Use explicit flush at observable boundaries and a line-buffered
   pipe fixture. Record frontend/native agreement for the integer-bound
   foreach follow-up, including empty and negative bounds and effectful bounds
   evaluated once.
4. **Typed data, proof propagation and numerical behavior.** Establish
   borrowed mutable views and effect summaries before accepting disjoint
   worker ranges. Include adjacent, overlapping, unknown-bound and escaping
   alias cases, and verify an inference stage writes its final output without
   a gather. Qualify atomics on actual emitters and concurrent workloads.
   For #277 and #285, preserve source-level arithmetic intent through
   inlining and inspect the linked binary. An ambiguous contraction or
   introduced reassociation fails the exact-arithmetic proof. Use the
   [native performance plan](2026-12-14-204254-native-performance-recovery.md)
   for measured optimization slices.
5. **GPU qualification.** Diagnose #272 before expanding eligibility.
   Affinity of a local index and uniqueness of the guarded writer are
   independent obligations. For prepared residency, use the existing
   session API as a control, retain seeded weights across 100 same-geometry
   launches, and capture transfer counts and completion timing. Test byte
   widths, tail elements, host representation and exact copy sizes. Publish
   the guide after the measured GEMV fixture passes on its named target.
6. **RBV publishing can proceed independently.** Use the
   [publishing plan](2026-12-15-231249-rbv-document-publishing.md) for authored
   head, b-markdown and staged publication. Start the component import probe
   early because it can run with standalone page builds. Require two
   independently built pages and an isolation test in bundled and split
   Chromium output. For the playground, use an existing compiler or
   interpreter surface, keep execution browser-local, and verify capability,
   time, memory and output limits before integrating editable examples into
   lessons. Keep static code readable when execution tooling is absent.

For code slices use the quick gate and complementary conformance, plus the
applicable runtime, IR, device and proof checks. Require full validation for
pushes touching shared analysis. For optimization slices capture the
repository-required baseline before editing, compare the actual linked
output at matched geometry, and retain correctness evidence from the same
source, tool and configuration. The roadmap adds no new benchmark result.
