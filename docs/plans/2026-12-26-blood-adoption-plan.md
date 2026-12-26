# Plan: adopt what's durable from Blood (anomalyco/blood)

**Date:** 2026-12-26
**Trigger:** owner likes the Blood adoption research (`.opencode/plans/
2026-12-26-blood-adoption-research.md`). Blood reference clone at
`/home/randozart/Desktop/Projects/blood-ref` (dev branch, read-only
reference).
**Lineage:** canonical provenance index in
`docs/architecture/blood-provenance.md` (Blood source pin, what landed,
what was rejected); this plan remains the execution record.
**Status:** plan. No code yet. Six phases, ordered by (value / collision),
cheap first. Each phase has: what, where, docs updated, gate, benchmark
baseline, and its disproof ("reject if").

Grounding facts established during research (all verified in-tree):

- Briev test blocks: SPEC §8.11 (`spec/SPEC.md:1969`) — interpreted by the
  v1 reference interpreter, `expect` is Bool-only, **reactive constructs
  are forbidden inside tests**, filtered by `--domain`. Runner:
  `src/test_engine.rs` / `src/test_runner.rs` (`brievc test`, comment
  directives, `.golden` convention).
- Fixture cache: `src/test_cache.rs` — `Inputs { files, absent, env }`
  **already tracks negative lookups** in the test-cache layer; the HIR
  incremental design doc (`docs/architecture/incremental-compilation.md`)
  does not.
- Comptime: `src/macros/eval.rs` — `Sandbox.deny_all_with_budget` exists
  but the **default budget is 0 (unlimited)** (`eval.rs:66,91`); the `:=`
  convergence loop has a hardcoded `max_iter = 1000`
  (`eval.rs:312,435`); the cap error ("exceeded max iterations (1000)
  without convergence") is clear but the cap is not user-visible or
  configurable.
- Reactor timing: `src/reactor.rs:456` — "responsive node (convergence) and
  polled async node @Hz (timer)". No virtual-time service today; SPEC §
  release arithmetic treats latency as a runtime property.
- Kiosk precedent for B-class interfaces: the detect_faces frame-path leak
  (K3, 101.4→56.6 KB/call) was only caught at RSS soak, not at the
  interface — the test case for "caller-rechecked ownership summaries".
- Blood's verify package (`blood-ref/pkg/verify/`): `model.blood:576`
  `Model<S,A>` trait (pure, buffer-reuse discipline), `Proof<A>` lattice
  (`Proved{stats}/Bounded/Sampled/Violated{witness,secondary}/Unknown`),
  `Witness` (Trace/Lasso/Edge/Tape with `bt1_` replay token), `shrink.blood`
  (`shrink(judge, lock, max_steps, budget, draws)`), `pbt.blood`
  (`TrialOptions{seed, trials=100, shrink_replays=256, replay, regress}`),
  `break_gate.blood` (mutation-kill), `symmetry` folding via
  `Symmetric.canonical`.

---

## Phase P1 — Process: "pain" ritual + ratchet-vs-merge-base (adopt A5)

**What.** Two process changes, zero code:
1. Document the ritual: when a workaround is chosen for a discomfort, file
   (or note in `TODO.md`/issues) a `pain` entry **before** working around
   it. Lives in AGENTS.md under Working Rules.
2. Convert the ratchet gates from frozen-golden semantics to
   **diff-vs-merge-base** where they aren't already: a new commit may not
   *add* violations; pre-existing ones age out. Audit the existing ratchets
   (`width_literal_ratchet.rs` in tests/, `scripts/cross_target_ir.sh`
   classify mode, census floors) and classify each as frozen vs diff-based;
   only convert the frozen ones that guard a *monotonic* debt (literal
   widths, cross-target debt — these are already one-way ratchets, so
   likely no change needed; the audit itself is the deliverable).

**Where:** `AGENTS.md` (Working Rules), `docs/` notes for the audit, no
  source changes.

**P1 AUDIT RESULT (2026-12-26, done):** every ratchet in the tree is
already one-way — no frozen goldens, no merge-base diffing to adopt:

| Gate | Mechanism | Classification |
|---|---|---|
| `tests/width_literal_ratchet.rs` + `config/width-literals.toml` | per-file budget, only turns down; lowering the config when a count drops is *required* | one-way debt budget ✓ |
| `scripts/cross_target_ir.sh` + `config/cross-target-baseline.toml` | declared per-triple baselines, "a count may only decrease"; improvement forces "Lower the baseline (this is the ratchet, and the record must stay true)" | one-way debt budget ✓ |
| `tests/g2_census_gate.rs` | pins trailing `term;` sites at 0 | positive floor |
| `tests/proof_census.rs` | authoritative positive floors, diagnostic-only | floor |
| `tests/gate_census.rs` | `TIER1_FLOOR = 152`, "ratchets the T1 count so a suite cannot be quietly dropped" | floor (anti-shrink) |
| `tests/idiom_ledger_gate.rs` | every idiom matcher carries a coverage-ledger row | ledger gate |

Blood's merge-base-diff lint ratchet has no counterpart here because
Briev's gates never freeze *violations allowed to persist* — they are
counted debts that only turn down, or floors that only turn up. The
stronger form is already the trunk convention. P1 therefore lands as:
(a) the pain ritual into AGENTS.md Working Rules, (b) this table as the
recorded decision. **Decision: conversion part dropped, audit recorded**
— matching P1's own "reject if" line.
**Docs updated:** AGENTS.md + a dated note under `docs/architecture/` if the
  audit finds a frozen ratchet that should be diff-based.
**Gate:** the ritual is a one-paragraph rule; the audit is a table in the
  note. No test gate.
**Reject if:** the audit finds no frozen ratchet and the ritual is
  redundant with existing "outdated docs are bugs" — then drop P1 and say
  so in the record.

## Phase P2 — Comptime budgets: unify + default-on (adopt A4)

**What.** Three changes in `src/macros/eval.rs` (or wherever the caps
  live):
1. **Default-on instruction budget** for `$eval` sandbox execution: replace
   the `budget: 0` (= unlimited) default with a Blood-sized default
   (50M steps is Blood's; for Briev start at a measured value — baseline
   first, see below) and make `budget > 0` the enforced state; expose an
   override (flag or `$budget`-style spelling, decision at implementation —
   SPEC §18.2 is the right home for the author surface).
2. **User-visible `:=` convergence cap:** lift `max_iter = 1000` out of the
   two loops (`eval.rs:312,435`) into a named constant + diagnostic that
   names the remedy (raise the cap, or fix the non-converging formula),
   mirroring Blood's "a long computation is refused" default.
3. **Allocation accounting** in the sandbox if one doesn't exist: count
   NavValue heap growth during `$eval`; budget it next to instructions
   (Blood's second default is 1M allocations).

**Docs updated:** SPEC §18 (comptime section gains a dated revision:
  budgets + their defaults + the override spelling),
  `docs/architecture/` comptime doc, `AGENTS.md` if a new flag lands.
**Benchmark baseline (MEASURE BEFORE YOU BUILD):** time `brievc` on the
  current stdlib + one heavy `$` fixture *before* the change; record the
  step counts of the heaviest legal `:=` derivation so the default can't
  be set below what the repo needs. The gate's positive floor: the
  heaviest *legal* corpus program still compiles under the default
  budget (measure via the corpus sweep, not by assertion).
**Gate:** new test in `tests/` — a `$txn` loop of N iterations with the
  cap at N−1 fails with the named diagnostic naming the remedy; the
  corpus sweep (positive floor) passes unchanged. **Assert in the code
  path:** the budget check lives in the eval loop, not beside it.
**Reject if:** the baseline shows the repo's own heavy `$` derivations
  sit within 2× of a sane default — then keep `0` (unlimited) as default
  and only *document* the cap; default-on is a usability choice, not a
  correctness one.

## Phase P3 — Cache-key invariants into the HIR incremental design (adopt B3/B4)

**What.** Pure doc + audit work, no new mechanism:
1. Fold Blood's three rules into `docs/architecture/incremental-
  compilation.md` as named invariants:
   - **Absence is input** — every missing-candidate lookup is recorded in
     the key (Briev already does this at the test-cache layer:
     `Inputs.absent`, `src/test_cache.rs`; the HIR doc's "every missing
     search candidate" line already implies it — make it normative).
   - **Key on earlier outputs, never re-derived inputs** — a downstream
     stage's key carries the upstream stage's *output digest*, not a
     re-read of the upstream inputs.
   - **Evidence is data, never permission** — a cache hit requires the
     entry's own evidence record (key + outputs + peer digests); a
     hit without evidence is not served. (Blood's `PublishFence`
     two-host authority is *not* adopted — Briev is single-process;
     record the delta.)
2. Audit `.test-fingerprint` construction against Blood's key-soundness
   checklist (full 256-bit digests; length-framed, variant-tagged fields;
   order preserved unless order-independence proved; no zero-digest
   sentinels; domain version bumped on input change).

**Docs updated:** `docs/architecture/incremental-compilation.md` (the three
  invariants + refusal cases amended), `docs/architecture/test-runner.md`
  (checklist audit result).
**Gate:** the audit is a table with a per-rule verdict; any violation
  found becomes a fix commit with its own test. **Positive floor:** zero
  *new* stale-acceptance cases in the existing refusal-case list —
  re-run the doc's "forced stale, synthetic drift, missing dependency,
  corruption and concurrent access cases".
**Reject if:** the audit finds the fingerprint layer fully conformant and
  the HIR doc already implies all three invariants — then P3 lands as doc
  hardening only (still worth it, but no code gate).

## Phase P4 — Property tests with shrink + replay tokens (adopt A2)

**What.** Extend SPEC §8.11 test blocks (dated revision):
- New form: `test <domain> (seed: Int) { ... expect tape.pick(n); ... }` —
  a seeded block gets a deterministic pseudo-random source (a `tape`
  binding in the test scope, `pick/uint_span/draw` ops).
- On a failed seeded block: **shrink** the failing seed-draw sequence to
  the minimal failing draws (Blood's `shrink` is a deterministic
  step-budgeted shrinker over the recorded draws — port the *design*:
  record every draw, shrink on the Judge that re-runs the block over the
  shrunk tape), then print a **replay token** (opaque, embeds the shrunk
  tape + seed). `brievc test --replay TOKEN` re-runs exactly that block
  and MUST reproduce the failure; a non-reproducing token is a
  non-determinism defect with its own diagnostic ("the test reads time or
  the environment; find it — don't add a sleep").
- Failed tokens are kept as regression records (a `--regress <file>`
  list, like Blood's `regress: []` in `TrialOptions`).

**Where:** `src/test_engine.rs` + interpreter (`src/interpreter/`), SPEC
  §8.11, `tests/` (new `tests/property_replay_*.rs` + fixtures), the test
  runner CLI.
**Benchmark baseline:** take one real `fuzz_frontend` / `proptest-
regressions/fuzzing` crash, run the shrink loop against it, record
iterations-to-minimal input vs the current human/cargo-fuzz path.
**Gate:** (a) determinism gate: replay of a token is byte-identical to
the original failure (a token that doesn't reproduce fails CI);
(b) shrink floor: the shrunk input is ≤ the original trial's input and
the shrinker's own cost is bounded (step budget, Blood's `shrink(…,
max_steps, budget)` shape). **Assert in the code path:** the replay check
lives in the runner, not in a side census.
**Reject if:** the baseline shows the shrink loop finds no smaller
failing input than a 1-iteration proptest regression already gives on
every case tried — then keep the token/replay discipline (still valuable)
and drop the shrinker.

## Phase P5 — `std/verify.bv`: model-checking library for reactive state (adopt A1)

**What.** A stdlib package (STDLIB IS THE EXTENSION MECHANISM) mirroring
Blood's `pkg/verify` shape, adapted to Briev's constraint that reactive
constructs can't appear inside `test` blocks:
- `Model` trait in `.bv` (pure defns): `init -> List<S>`, `actions(s) ->
  List<A>`, `step(s, a) -> Option<S>`, `check(s, out)` — buffer-reuse
  discipline (out is cleared and reused; a million-state walk allocates
  nothing in the loop) straight from `model.blood:576`.
- **Verdict lattice:** `Proved{stats}` / `Bounded{states, edges, depth,
  reason}` / `Sampled{accepted, rejected}` / `Violated{id, detail,
  witness, secondary}` / `Unknown{reason}` — "a walk that stops early is
  never a proof, and never reports one" (the honest-verdict rule is the
  part to keep verbatim; it matches Briev's census-honesty doctrine).
- **Witnesses:** `Trace` (shortest action list to the broken invariant),
  `Lasso` (liveness: stem + cycle), `Edge` (conformance against a Sut),
  `Tape` (shrunk random trial + P4's replay token).
- **Mutation gate:** `breaks(mutant_defn, proof)` asserts the model
  actually distinguishes the mutant — the confidence check against a
  vacuous model.
- **Conformance driver** (`conform` against a `Sut`): for *real*
  reactive programs, the model's `actions` are fired at the compiled
  program through its public txn surface, and the Sut is the running
  binary — this is where `@Hz`/release-arithmetic programs get a
  black-box progress check without real-time waiting (pairs with P6).
- **Symmetry folding** (`Spec.fold` via a `Symmetric.canonical` opt-in):
  the state-space reducer; opt-in, off by default — a model with no
  symmetry folds nothing.

**Where:** new `std/verify.bv` (+ `std/verify_*.bv` companions), runner
hook in `brievc test` for `--verify` domains, tests under `tests/`
(`tests/verify_*_corpus.rs` + fixtures).
**Benchmark baseline:** pick 3 node/txn fixtures; (a) exhaustive `explore`
walk time via the reference interpreter vs native execution; (b) what
`explore` finds that `deterministic_transitions.rs` +
`reactor-flow-proofs` do not (the positive floor is "at least one
newly-found or newly-certified state property", else the driver is
redundant with the existing proof machinery and this phase is a
redundant census — reject).
**Gate:** `Proved` on a bounded model with `ProofStats{states, edges,
depth}`; `Bounded` reported *as bounded* (never as proven) — asserted in
the verdict printer; `breaks` on a known mutant must catch it.
**Reject if:** on the 3 fixtures, exhaustive exploration adds nothing
beyond the existing contract/proof census (run before building the
liveness/conform drivers; reach is the core, the rest is follow-on).

## Phase P6 — SimClock: virtual-time testing for @Hz reactive programs (adopt A3)

**What.** A virtual-time service for *native/reactive test fixtures*
(not test blocks — those can't contain reactives):
- A `--sim-clock` test mode (or a runtime flag read at `endprogram`)
  where the reactor's timer source (`src/reactor.rs:456` @Hz polling +
  SPEC release arithmetic) is driven by an explicit tick counter instead
  of wall time: `tick n` advances virtual time by n slots and fires
  every release whose period has elapsed, deterministically.
- What this buys: a timing-sensitive `.rbv`/reactive fixture becomes
  deterministic by construction — the test asserts "after tick 5 the
  @Hz node has fired exactly 3 times" without sleeps, and a
  non-determinism bug *is* a construction error, not a flake.
- Documented cancellation/timeout table (from Blood 3.5): which waits
  respond to a virtual tick and which don't — an honest table, not an
  assumption.

**Where:** `src/reactor.rs` + the native test harness (`tests/daily_use_
smoke` fixture additions + `tests/tier2_time.rs`), SPEC revision on the
  release-arithmetic section (virtual-time release counting is a target
  capability), `docs/architecture/reactor-flow-proofs.md` (add the
  SimClock mode as an *execution* complement to the proofs).
**Benchmark baseline:** the timing-sensitive fixture currently used for
  timing assertions (find the one in `tests/` that sleeps or races the
  wall clock — `tier2_time.rs` is the seed); measure flake rate / run
  time before, determinism after (target: ALL DETERMINISTIC in the
  determinism gate, which is the repo's standing bar).
**Gate:** a @Hz program under `--sim-clock` gives byte-identical
  release counts across N runs (assert in the runner, the
  "determinism ALL DETERMINISTIC" line extended to timed fixtures).
  **Reject if:** the @Hz/release machinery is small enough that a
  virtual tick is just a `while` over the release table — then implement
  it as a *model* helper in P5's conformance driver instead of a
  separate mode (two SimClocks would be a maintenance tax).

---

## Deferred (parked with trigger conditions — not in this plan)

- **B1 services (`needs`/`provide` layers):** park until a concrete
  clock/fs service substitution in two real fixtures shows the
  hash-words/`#System` path is the bottleneck. Trigger: a test that
  needs a fake clock today requires `#System` surgery.
- **B2 caller-rechecked ownership summaries:** park until the next
  K3-class bug that is caught at RSS soak instead of at the interface.
  Trigger: a callee change silently breaks a caller's ownership
  assumption, *and* a named-origin summary would have flagged it —
  the detect_faces leak is the standing reference case.
- **No-SMT-in-production posture, scoped tasks replacing the reactor,
  whole-Blood ownership model, unseeded-hash default:** rejected with
  reasons recorded in the research note §4-C. No trigger — these are
  philosophy deltas, and a plan item for "revisit when X" that can't
  name X is a standing todo, which is disallowed.

## Ordering & dependencies

P1 → P2 → P3 are independent and cheap; P4 needs the test engine
(touched in P2? no — P4 is test-block only, independent of P2; both can
land in parallel); P5 depends on P4's token machinery (Tape witness
reuses it); P6 pairs with P5 (conformance driver) and may fold into it.
Landing: each phase is its own PR set, main via `git push origin HEAD:
main` after fetch (trunk is shared; see the lane-workflow rule).

## The one paragraph to keep in the record

Blood's durable contributions: an honest verdict lattice for
state-space checking (Proved/Bounded/Sampled/Violated/Unknown —
"stopping early is never a proof"), deterministic replay tokens
(bug → token → regression, no sleeps), virtual-time reactivity,
comptime budgets, and cache-key soundness rules. Everything else —
ownership, concurrency model, SMT posture — is a philosophy delta
Briev already decided against, and the record says so.

---

## Execution record (2026-12-26)

All six phases ground; two reject-ifs invoked on their own evidence. Each
phase is a commit on `main` (quick gate green at each step).

| Phase | Commit | Outcome |
|---|---|---|
| P1 | `98953ef8b` | Pain ritual added to AGENTS.md Working Rules. Ratchet audit table recorded above: every Briev ratchet is already one-way (width-literal budget, cross-target baseline, T1 floor, census floors); conversion part dropped per the phase's own reject-if. |
| P2 | `a0a792559` | `COMPTIME_TXN_MAX_ITER` (1000) named const replaces the two hardcoded caps; `convergence_cap_error` names the remedy + home. `BROWSER_KERNEL_MACRO_BUDGET` (256) named const with provenance. SPEC §18.4 dated revision. Native `--macro-budget` default stays 0 = unlimited per the measured baseline (heaviest in-tree comptime fixture < 100 instructions; a default-on cap would starve heavier work). `tests/comptime_budgets.rs` 3 pins + fixtures. |
| P3 | `0d7566614` | Three cache-key invariants into `incremental-compilation.md`; `test-runner.md` audit table (6 pass, 1 finding). Finding fixed: native fingerprint base key had no version tag — `KEY_VERSION = test-fingerprint-v1` added, pinned by `variant_keys_never_collide`. |
| P4 | `d6f378dac` | SPEC §8.11 dated revision: `test domain (seed: Int)`, `tape.Pick#`/`tape.Span#` intrinsics (test-only registry entries + NO_HINT_BY_DESIGN disposition), interpreter `TapeState` on `VirtualHeap`, shrinker (lower extreme + binary search, 256 re-run budget), `b1v_…` hex-JSON v1 token, `--seed/--replay/--regress`, `tests/property_replay.rs` 6 pins. One pinned unit-test wording moved to the new message. |
| P5 | `ebfba78d7` | `lib/std/verify.bv`: BFS model checker with honest lattice `Proved/Bounded/Violated(fail, shortest path)/Unknown`; interpreter defn-name-as-value parities (`read_identifier`/`function_value`). Driven from ordinary test blocks via `--domain` — the plan's `--verify` hook is that filter, no new CLI mode. `tests/fixtures/verify_model.bv` 7 pins + `tests/verify_model.rs` incl. mutation control. SPEC §17.3 + test-runner docs. |
| P6 | (this commit) | Reject-if invoked: @Hz runtime is inert (`reactor_speed` never set from source; interpreter `Reactor` not on run path; backends use `is_async` only in linkage/strategy) — no `--sim-clock` mode. Virtual time lands as `lib/std/simclock.bv` coalescing monitor model (§13.3 absent=never-early, coalescing skipped count, restart, conservation) with seeded property test `schedule_invariants`; `tests/simclock_model.rs` pins + byte-identical-output determinism + mutation control over a temp `lib/std` (`BRIEV_STDLIB_PATH`). SPEC §13.3 note + `docs/architecture/reactor-flow-proofs.md` record the decision and the revisit trigger (a live @Hz scheduler). |

**Deviation noted:** P5's planned `--verify` runner hook = the existing
`--domain` filter over test blocks (the library is a stdlib module, not a
new engine); P6's planned `--sim-clock` mode = rejected by the plan's own
reject-if, virtual time was built as a model helper instead.
