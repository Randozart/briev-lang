# Blood (anomalyco/blood) — adoption research for Briev

**Date:** 2026-12-26
**Status:** research. No code changed; nothing merged. This note is a reading
--- unscoped, uncommitted. Adoption candidates are ranked but every adoption
candidate carries a "measure first" precondition, not a "do it" instruction.
**Sources:** Briev repo (local, `file:line`) and the `anomalyco/blood` GitHub
repo on branch `dev` (URL citation per claim). Blood is early pre-alpha, MIT
licensed, ~12.7k stars, ~3.7k commits, 3.6M lines (README,
`https://github.com/anomalyco/blood`).
**Canonical provenance:** `docs/architecture/blood-provenance.md` indexes
the landed and rejected items against the pinned snapshot.

---

## 1. What Blood is

Blood is "a stupidly fast language for building anything." It compiles to
native code and WebAssembly (README, same URL). Headline innovations, straight
from the README:

- **Incremental checks** — `blood check` reuses earlier results, and `blood
  test` skips tests whose results can't have changed. In Blood's own 3.6M lines,
  a one-line change to a compiler function took **0.2 seconds**. (README)
- **Easy to test** — functions list the services they use
  (`needs { std.sys.Fs }`), tests replace services (`provide { std.sys.MemFs }`),
  and the compiler resolves service calls at compile time. (README)
- **Property-based testing runs generated input and shrinks failures to small
  examples** — `test "…" (seed: u64, mut random: std.Tape) { … }`; failure
  prints a `--replay` token. (README, `docs/guide/testing.md`)
- **Model checking via the `verify` library** — `verify.spec<M, S, A>` +
  `explore`/`liveness`/`conform`/`linearizable` drivers; `verify.breaks` for
  mutation. (README; `docs/guide/testing.md`)
- **Memory safety** — ownership at compile time, no GC, no lifetime parameters;
  views (`view str`, `[T]` slices) with inferred origins. (README,
  `docs/features/ownership-spec.md`)
- **Structured concurrency** — tasks race/parallel/timeout; a scope joins before
  it returns. (README, `docs/guide/concurrency.md`)
- **Compile-time code generation** — `@derive` generates JSON, command-line and
  HTTP code. (README)
- **Small WebAssembly** — "Our benchmark module is 25% to 27% smaller than the
  Rust version after gzip compression." (README)
- **Batteries included** — own libraries: native UI, SQL, HTTP, data formats,
  concurrency, compression, etc. (README, `docs/guide/README.md`)

---

## 2. Blood's compiler architecture (the part Briev most resembles)

Briev is a Rust compiler (`src/`, `briev-verify/`) — a distinct, already-live
codebase. Blood's compiler is **written in Blood itself** (self-hosting), with
a stage map (`compiler/README.md`):

- Front end: `syntax/`, `ingest/`, `resolve/`, `rewrite/`
- Types, derives, compile-time eval: `check/`, `derive/`, `eval/`, `comptime/`
- Ownership, CFG, BIR verifier: `cfg/`, `own/`, `prove/`, `bir/`, `ir/`
- Codegen, linking, backends: `codegen/`, `emit/`, `llvm/`, `asm/`, `link/`
- Store, queries, serialization: `store_v2/`, `query/`, `codec/`
- Driver, diagnostics, lint, tooling: `drive/`, `drive_core/`, `diag/`, `lsp/`

The two architectural pieces that matter most to Briev:

### 2.1 Tracked queries (stages over `Reads`), canonical cache keys

`pkg/core/query.blood` defines the primitives:

- `Stage<R>` trait — producer `produce(ctx: R, product: Product) -> Vec<Output>`,
  with `R: Reads` (no ambient FS/env/cache in the producer; every read —
  including absence — enters a canonically sorted `blood_core.CacheKey`).
- `Product` = `{ subject: Subject, phase: Phase, specialization: Option<ContentDigest> }`.
  `Phase` = Expand, Members, Contract, Access, Check, Emit, Behavior, Link, Test,
  Bake, Instance, Verify, Unit, CountedUnit.
- `Facet` = Generated, Members, Signature, Effects, Abi, TypedCore, ControlFlowLoan,
  CheckedUnit, EmbeddedBody, BakedValue, Behavior, Object, LinkInputs, Executable,
  Verdict, Diagnostics, Calls, Parameters, Failure, StepEdges, Body, DevRow,
  DevInput, TestCones, Fields, TestManifest.
- `CacheKey { probe: Probe, reads: Vec<Read> }` — reads strictly ascend by
  packed selector; the packer refuses non-canonical key bytes.
- `Evidence = Tracked(CacheEntry{key, outputs, peers}) | RunOnly(Gap)`;
  `Evidence is data, never a permission to serve a hit.`
- `Query<S,T>::evaluate` returns a `Proposal` guarded by a `PublishFence` —
  "Pin via S inside the engine. A caller cannot substitute its own change list.
  Only the host holding both fences may publish a root's proposal."

`docs/invariants.md` adds the invariant rules: "Pure, tracked queries… Every
read (including absence) enters a canonically sorted `blood_core.CacheKey`";
"No new bespoke caches or hand-rolled keys… One closed domain registry, derived
key encoder, and lookup path for post-query caches: one input struct is each
step's sole arg and whole key; later steps key on earlier outputs, never
re-derived inputs."; "Cache-key soundness. Use full 256-bit digests (never
truncated), length-framed and variant-tagged fields… Name new domains `blood.*`".

**What this buys:** a body-local change invalidates one `Product` silence in
the cache instead of re-checking the workspace; `blood test` skips tests whose
`TestCones` (dependency cone) didn't move.

### 2.2 The store outside the checkout + pruning

`docs/compiler-workflow.md`: since v0.0.23 the cache lives in `~/.cache/blood`
(`$XDG_CACHE_HOME/blood`); stores live at `v1/ws/<key>/f<format>/`; auto-pruning
trims to 85% once over 10 GiB (oldest first); `blood cache prune` handles the
`objs/`, `k2-std/`, `toolchain/{k2-cc,derived}` dirs and unlocked worktree stores.
Untracked-by-design cases (e.g. packages fetched into `~/.cache/blood/v1/pkgs`)
live in the cache but are read-only and lock-pinned — `package.lock` pins every
fetched package's contents (`docs/blood-defaults.md`).

**Contrast with Briev's test-fixture cache** (`docs/architecture/test-runner.md:1-14`):
`brievc test` keeps one successful native build per fixture stem under
`target/briev_test`, fingerprinting BLAKE3 content hashes, lock serializes
builds+runs, accelerator imports bypass reuse, and EXPECT-ERROR re-checks fresh.
No cross-worktree sharing; the store lives inside the target directory. Blood
makes the store *outside* the checkout and gives it a pruner — the lesson is
that cache location + reuse-invalidation are reusable decisions, not
per-compile-in-target one-offs.

### 2.3 No SMT in the prover (and SMT only as differential oracle)

`compiler/prove/README.md`: "certificate-checking verifier, not a proof
assistant." Production mode is `Mode.Infer` (linking/planning) vs `Mode.Check`
(direct emission, requires a `VerifiedUnit` token minted solely by
`verify_direct_unit`). Figures: `CAP_LIMIT` (`< 2^48`), wrapped/overflow ops
upgraded to `NoWrap` only when proved safe; **no `assume` or bypass flags**;
**no SMT in the prover or its CI** — "External SMT solvers (Z3, Bitwuzla) belong
strictly offline as a differential soundness oracle for transfer functions;
revisit only if a measured corpus gap resists deterministic domains in budget."

**Contrast with Briev's verify engine** (`briev-verify/src/smt.rs:1-62`): in-process
Z3 result memoization keyed by SMT-LIB query string (Z3 version invalidation,
10,000-entry cap, `cache_test_guard()` serializes cache tests). Briev's
`briev-verify` uses the Z3 subprocess for contract proofs — the solver is on the
production path today. Blood's posture is the opposite: deterministic
abstract-interpretation in production, SMT strictly offline as differential
soundness oracle, never in CI. Both are coherent; the Briev-vs-Blood delta is
where gradient lives.

### 2.4 Self-hosting compiler (and syntax-waits-for-a-release)

`compiler/README.md` + `docs/compiler-workflow.md`: the compiler is written in
Blood itself; `std/` and `compiler/` must build with the **older compiler
pinned** in `.github/release/seed.json`, so new syntax doesn't land before the
next release. The workflow: edit → smallest test (`blood test --list`) →
`check`/`lint` → build (`blood build --dev blood.drive.main`) → stage only
changed files. "Something annoyed you? File a GitHub issue labelled `pain`
before you work around it."

Briev's self-hosting doc is `docs/architecture/compiler-in-briev.md` /
`docs/self-hosting.md` — Briev is *also* actively considering self-hosting,
which Blood confirms is a coherent direction for spec-first languages (the
compiler is itself a program of the language).

---

## 3. Blood's language innovations (the parts Briev doesn't have)

### 3.1 Ownership without lifetimes

`docs/features/ownership-spec.md` — "The idea is Rust's: one writer or many
readers, and a value has one owner. The difference is that nobody writes a
lifetime." Sixteen rules; the checker infers **view origins** ("A signature can
also name them: `-> view str from { a, b }`"), checks each function against a
caller summary, and "an edit to a body can make a caller fail, and the caller
is rechecked in the same run."

- `f(x: T)` borrows; `f(mut x: T)` can change; `f(move x: T)` takes it over —
  even if the call leaves out `move`.
- A view's origin is the place it may point into: `let w = v[0]` is a view of
  `v[0]`; `w.clone()` copies; `v[0].clone()` is fine but `move v[0]` is
  `move_from_index`.
- Rules 1–14 + 16 are built; rule 15 (capturing closures can't be kept yet) is a
  design, not a built feature.
- "One pattern that Rust refuses works here": return a view from one branch and
  change the source in the other, giving precise, honest borrows.


**Briev contrast:** Briev has no author-facing view/borrow language. Ownership
in Briev is compiler-derived ("The compiler derives ownership, escape, alias,
and lifetime facts; unknown ownership uses the safe boxed/copy fallback",
spec/SPEC.md:144) and realized through destination forms (zero-copy view is
one of them, spec/SPEC.md:144,155). Briev's own work is on reclamation and
frame-inheritance (`docs/plans/2026-12-24-185307-pe4-region-lifetime-
consumption.md`, value-destination-ownership-decision-record, whole-file-
ownership). Blood's 16-rule view system is *precise borrows without written
lifetimes* — a different point on the spectrum than Briev's "the compiler
decides the destination form". Adopting Blood's rules wholesale would collide
with Briev's layout-independence doctrine (types have no canonical storage);
the transferable idea is narrower: a **named-origin summary** on function
interfaces ("what my result can point into / what I can change"), which is
exactly what Briev's value-destination machinery already computes — Blood
shows it can be *exposed as a checkable summary that re-checks callers in the
same run* when a body changes.

### 3.2 Services, `needs`/`fails`/`provide` (compile-time effect resolution)

`docs/guide/effects.md`: a function signature is
`fn f(x: T) -> U needs { S } fails { E }`. `needs` lists *services* (clock,
fs, stdio, randomness) the body uses; the compiler resolves every service call
at **compile time** — no runtime dispatch for the service layer. Roots (`main`,
tests) wire `provide { L } { … }` to substitute a layer (e.g. `std.sys.MemFs`
for `std.sys.Fs`, `std.sys.Clock.Fixed`, `Stdio.Capture`). Layers can be
wrapped and stacked; a library declares `needs { S }` and *any* package can
supply a layer for `S`. Packages fetched from the network get no
access by default — capability is granted per `Dep { caps, allow_ffi }`
(`docs/blood-defaults.md`).

**Briev contrast:** Briev's FFI/intrinsics boundary is `#System`/`#Link`
hash-words, and effect shape is a target decision (`effect-shape-selection.md`).
Briev has no author-facing "this function needs the clock" declaration; FFI
services are the escape hatch, and the test harness substitutes via fixtures.
The transferable idea: **services as typed, compiler-resolved dependencies**
— tests substitute implementations at compile time, so a "real fs" test and a
"memfs" test are the same binary graph, no `#Link` shuffling. In Briev's
reactor world this is the analogue of making `print`/`timer`/`fs` first-class
capabilities that a `txn`/`node` can declare, with per-test layers replacing
them — closer to Blood's model than to the current hash-words-into-C model.

### 3.3 Testing: property tests, shrinking, deterministic VM, model checking

`docs/guide/testing.md` + `compiler-workflow.md`:

- **Seeded property tests:** `test "all rows fit" (seed: u64, mut random:
  std.Tape)` — "it runs only in the VM, which prints a `--replay` token for
  a failure and tries to shrink a failed `assert`." Seeds 0..7 by default;
  `--seeds START:COUNT` sweeps; `--fuzz 30s` is a timed search.
- **Replay determinism:** a failing seeded test prints a `bt1_` token;
  `blood test --replay TOKEN --engine vm` must reproduce it; the token is
  kept in a regression test. If it *doesn't* reproduce, the test depends on
  thread timing or an external input — "Find that; don't add a retry or a
  sleep."
- **VM fibers + SimClock:** `--engine vm` runs tasks on fibers with virtual
  time (`std.tasks.sleep` waits in simulated time), making *concurrent*
  tests deterministic by construction; native runs of the same test are a
  separate class. `docs/guide/concurrency.md` documents both.
- **Model checking** (`pkg/verify`): `verify.property(seed, trials) { t => … }`
  (shrinking, replay, regress); `verify.spec<M, S, A>(model)` with `Model`
  having `init`/`actions`/`step: Option<S>`/`check`; drivers `explore`,
  `liveness`, `conform` (against a `Sut` — black-box conformance), and
  `linearizable`. Verdicts: `Proof { Proved, Bounded, Sampled, Violated,
  Unknown }`; `verify.breaks(mutant, proof, .{})` asserts the model actually
  catches the mutation (mutation-based confidence check).

**Briev contrast:** Briev already has the strongest part of this stack —
contract verification via Z3/SMT (`briev-verify`), a verification census
(`scripts/verify_bodies_corpus.sh`, `proof_census.rs`, `gate_census.rs`), and
a Kani + Lean assurance track for the compiler itself. What Briev does NOT
have: (a) **shrinking-based property tests with a stable replay token** —
`proptest-regressions/` exists (one file under `fuzzing`) and cargo-fuzz
seeds exist, but the *language-level* `test(seed, random)` + shrink +
replay-token discipline (fail → keep token → regression) is Blood's
contribution; (b) **deterministic-fiber concurrency testing** (SimClock) —
Briev's reactor has proof machinery (`reactor-flow-proofs.md`) but tests of
reactive timing are not virtual-time by default; (c) a **model-checking
test library** of the `verify.spec` shape (finite-state exploration of a
model, mutation-kill check) — Briev's contracts are per-function, and Blood's
`verify` gives program-level state-space testing *in the test suite*,
which for a reactive-state-machine language like Briev is a natural fit:
the "model" is the state machine, and `explore`/`liveness` drivers are
literally reachability/progression checking.

### 3.4 Refinement types, compile-time budgets, `@derive`

`docs/guide/language.md`: "type Percent = u64 where self <= 100 traps on
violation; `Percent.check(n)` -> Option" — refined *named* types with a
runtime trap plus a checked constructor. `docs/blood-defaults.md`: compile-time
code (const initializers, `@derive` expansion) "stops at 50 million steps or
1 million allocations" by default, overridable to 500M/10M via `@budget`;
a budget can block inlining so "put it on a small private test wrapper
fn instead of the hot function."

**Briev contrast:** Briev has no author-facing refinement-type spelling
(bounds live in contracts, not the type name) and compile-time evaluation
exists via the comptime machinery (`comptime_build_inputs.rs`) but no
documented step/allocation budgets. The budget idea is a small, high-value
robustness win: bounding `const` evaluation makes `brievc`'s compile time
*adversarially* well-defined — a hostile or buggy `.bv` can't wedge the
compiler in a comptime loop. `@derive` (macro expansion as *typed* codegen:
JSON/CLI/HTTP from one definition) is the same shape as Briev's derive/macro
work (`docs/architecture/macro-system.md`); Blood's twist is that derives are
ordinary comptime codegen on the same VM, which keeps the macro system out
of the compiler core.

### 3.5 Structured concurrency

`docs/guide/concurrency.md`: scoped tasks — `scope { … }` joins all forks
before returning; `fork { expr }` → linear `Task<T,E>`; combinators `all`
(fail cancels siblings, joins, propagates), `race` (first result cancels the
rest and joins), `race_ok` (first success, else first error),
`with_timeout(d)`; `CancelSource`/`CancelToken` propagate into sleep,
channel ops, socket waits (with explicit exceptions: `Semaphore.acquire`,
`Latch.wait` need the `_timeout` variants — documented). Channels are linear
MPMC FIFO; `Mutex<T>` is an inline linear zero-heap lock (re-entry poisons);
`Shared<T>` is a linear atomic-RC with `release`/`release_mutex`.

**Briev contrast:** Briev's concurrency is *reactor*-based (node/txn fire
on preconditions, §5 parallelism gate in `txn-semantics.md` + the
`concurrency_gate` at `docs/architecture/concurrency-and-modifiers.md:88`
rejects conflicting parallel nodes at compile time). That is a different
philosophy, and Blood's scoped-task model is not one to copy. What IS
transferable: (a) the **explicit cancellation-semantics table** — Blood
documents *exactly which* waits respond to cancellation and which don't;
Briev's reactor has analogous implicit decisions that deserve the same
honest table; (b) **virtual-time determinism for concurrency tests**
(SimClock), already noted in 3.3.

### 3.6 The "pain" issue + ratchet lint as a process device

`docs/compiler-workflow.md`: "Something annoyed you? File a GitHub issue
labelled `pain` before you work around it." And `blood-dev ci ratchet-diff
--base REF --ratchet lint` — lint debt is a *diff against the merge base*,
not a frozen golden file; new code must not add violations, old violations
age out naturally. Briev already has ratchet-style gates (width-literal
ratchet, census floors, `g2_census_gate.rs`) — the "pain" issue ritual is
pure process, zero code, and directly supports Briev's "outdated docs are
bugs" rule.

---

## 4. Adoption candidates, ranked

Ranked by (value to Briev today) / (collision with Briev doctrine). Every
entry has a precondition: measure before building, per Golden Rule 20 and
the "PLAN WITH BENCHMARKS" rule.

### A — High-value, low-collision (candidates to actually evaluate)

**A1. Model-checking test library (`verify.spec` shape).**
Briev *is* a reactive state-machine language; a `Model { init, actions, step,
check }` + explore/liveness/conform/linearizable drivers +
`verify.breaks(mutant)` mutation-kill check slots directly into
`brievc test` for the node/txn corpus. Blood's verdict lattice
(`Proved/Bounded/Sampled/Violated/Unknown`) is a ready-made honest API.
Precondition: run one existing node/txn fixture through a toy finite model
and compare what `explore` finds against the current `deterministic_
transitions.rs` + `reactor_flow_proofs` coverage. If exploration finds
nothing new on 30 fixtures, stop.

**A2. Property tests with shrinking + stable replay tokens.**
Language-level `test(name) (seed: u64, mut tape)` where the *runner*
shrinks a failed assert to the minimal input and prints a replay token that
`brievc test --replay TOKEN` must reproduce. This upgrades the existing
`proptest-regressions/fuzzing` + cargo-fuzz seeds into a *language* feature
with the discipline "a token that doesn't reproduce means the test is
non-deterministic; find the source." Precondition: instrument one real
fuzz_frontend crash with the shrink-to-replay loop and confirm the loop
finds the minimal input faster than a human does today.

**A3. SimClock / virtual-time reactor testing.**
A deterministic fiber/VM engine where `timer`/`sleep`/`period` advance in
virtual time, so reactive timing tests are deterministic *by construction*
instead of by proof. Blood does this for tasks; Briev would do it for the
reactor, which is a natural fit given `period`/liveness is a first-class
SPEC concept. Precondition: a timing-sensitive `.rbv` fixture that today
needs a proof to be trusted; run it on a SimClock engine and compare
diagnostics quality.

**A4. Compile-time evaluation budgets (`@budget` analogue).**
Bound `const`/comptime evaluation: default N steps / M allocations,
overridable, exceeding the budget is a *diagnostic* not a hang. Cheap to
build, immediately hardens the compiler against hostile `.bv`. Precondition:
none beyond a benchmark — the measurement is "compile a program with a
comptime loop of K iterations; assert wall-time is O(K/budget) with a clean
error." Trivial win; do it when the comptime machinery is next touched.

**A5. "pain" ritual + lint-ratchet-against-merge-base.**
Process only: file an issue labelled `pain` before working around a
discomfort; ratchet gates diff against the merge base, not a frozen golden.
Briev already has ratchets (`width_literal_ratchet`); adopt the *diff-based*
semantics and the ritual. Precondition: none. This is a doc/CI change.

### B — High-value, medium-collision (evaluate, expect adaptation)

**B1. Services-as-compile-time-dependencies (`needs`/`provide`/layers).**
Author-facing: a defn/txn/node can *declare* which services it touches;
tests replace implementations with layers (`MemFs`, `FixedClock`,
`CaptureStdio`) at compile time. Collides with Briev's hash-words/`#System`
escape-hatch model (effects are target decisions today; Golden Rule "push
knowledge into config/.bv, not the compiler"). Adaptation path: services
would live in `.bv`/stdlib (the stdlib-is-extension-mechanism rule) — a
capability layer on top of `#System`, not a replacement. Precondition:
pick one real service (clock/timer for the reactor) and sketch the layer
substitution for two fixtures; reject if it forces a `#System` semantic
change.

**B2. Caller-recheck ownership summaries (Blood's 16-rule view system,
exposed, not wholesale).**
Not "adopt Blood's ownership" — that would collide with layout-independence
(SPEC §2.1) and the destination-form doctrine. The transferable kernel:
publish a *named summary* per defn ("result can point into X; I mutate Y")
so that an edit to a body can fail a *caller* in the same run, instead of
the caller silently inheriting a wrong assumption. This is an
*interface-contract* extension, which Briev's contract-first philosophy
already licenses. Precondition: find one real corpus bug where a callee
change silently broke a caller's ownership assumption (the K3 detect_faces
frame-path leak is the closest prior example — check whether a summary
would have flagged it at the interface level rather than at 101.4KB/call
RSS).

**B3. Incremental-store hardening: take the *invariants*, not the system.**
Briev's `incremental-compilation.md` (proposed session-scoped HIR
incremental) already enumerates dependency boundaries and refusal cases.
Blood adds three rules Briev's doc doesn't:
- "Every read — *including absence* — enters the canonical key" (negative
  lookups are inputs, `Presence { Absent, Present(digest) }`);
- "later steps key on earlier outputs, never re-derived inputs" (no
  re-derivation of upstream keys);
- "Evidence is data, never a permission to serve a hit" — a cached
  entry carries its own proof that its inputs are current; a hit *without*
  evidence must not be served.
These are exactly the "complete dependency evidence" Briev's doc demands,
concretized as types. Precondition: fold B3's three rules into
`incremental-compilation.md` as invariants *before* implementing anything;
the doc already refuses stale acceptance, so the three rules should slot in
without collision — confirm by re-reading the refusal list.

**B4. Cache-key soundness rules.**
Full 256-bit digests (never truncated), length-framed + variant-tagged
fields (no raw concat; no asymmetric `Some`-packing), order preservation
unless order-independence is proved, no zero-digest sentinels, domain
versioning on input change. Briev's test-runner fingerprinting
(`.test-fingerprint`, BLAKE3) is in the same business; these rules are a
checklist worth lifting verbatim into the cache/fingerprint layer.
Precondition: audit the existing `.test-fingerprint` construction against
the checklist; if any violation is found, that's the adoption.

### C — Deliberately NOT adopting (philosophy deltas, recorded)

- **Self-hosting the compiler in the language.** Blood wrote its own
  compiler in Blood; Briev has a `compiler-in-briev` track too, but Blood's
  *process* detail — std+compiler must build with the **previous pinned
  release** (`seed.json`), so new syntax can't be used by the new syntax —
  is the single rule to steal even if self-hosting never lands. Cheap.
- **No-SMT-in-CI posture.** Blood keeps SMT strictly offline as a
  differential oracle; deterministic abstract interpretation in production.
  Briev's inverse (Z3 *in* the verify path, with the Kani/Lean assurance
  track guarding it) is also coherent and is a *committed* direction.
  Adopting Blood's posture would mean rewriting the proof engine's role;
  not a "consider", a "reject" — record it as a known alternative design
  point. The *mechanic* worth stealing: "no `assume`, no bypass flags" —
  Briev has `axiom` (SPEC § on the `axiom` contextual keyword) which is an
  explicit-authority escape hatch already tracked in the verification
  ledger; keep that, and consider adding Blood's "bypass flags must be
  loud" invariant.
- **Rust-style scoped tasks** as a replacement for the reactor. The
  reactor's convergence-on-false-preconditions model is Briev's identity;
  race/scope combinators are a different execution model. The cancellation-
  semantics table (3.5) is the salvageable part.
- **Small-WASM-claim (25% smaller than Rust, gzip).** That is a Rust-
  comparison claim, not a Briev gap; Briev's wasm32 debt is closed
  (cross-target-baseline wasm32=0). No action.
- **Unseeded-hash `std.Map` as default** (fast + deterministic +
  compile-time-usable, with `SecureMap` as the escape hatch). Blood
  *documents the trade* ("chosen keys can make lookups slow"); Briev's
  hash collections already have a ledger. Consider only if a
  deterministic-order requirement surfaces for a compile-time collection
  — otherwise no.

## 5. Failure modes & gotchas to carry into any plan

- Blood is **pre-alpha, moving fast, no backward compatibility before 1.0**
  (README warning) — its *design* is the evidence, its *implementation* is
  not a stable reference. Cite concepts, not file paths, in any Briev plan.
- Ownership checker "has known gaps" (README warning) — the 16-rule spec is
  the *aspiration*; `unsup:closure` (rule 15) is explicitly not built.
- Cryptography/TLS are unaudited, do-not-use-in-production — no lesson for
  Briev, but it shows Blood's "batteries included" are not all production
  grade; when quoting "own SQL/HTTP", remember they ship with that
  disclaimer.
- Blood's cache-pruning is size-based (oldest-first at 85% over 10GiB);
  for Briev, which has Kani/census gates with *content-sensitive*
  baselines, a size-based pruner touching shared caches would break
  census reproducibility — a Briev adoption would need content-pin
  exceptions, which Blood handles via its "unlocked worktree stores" /
  `--db` carve-outs. The carve-out machinery exists; borrow the pattern,
  not the defaults.
- The query-engine "PublishFence" invariant ("only the host holding both
  fences may publish a root's proposal") is a strong two-key authority
  split that Briev's single-compiler-process world doesn't need; dropping
  it silently would be a soundness regression, so a Briev plan that
  simplifies it must record *why* Briev's trust boundary differs.

## 6. One-line summary

Blood's durable contributions for Briev are: a **model-checking test
library for state machines** (Briev's natural home), **shrinking property
tests with replay tokens**, **virtual-time reactor determinism**,
**compile-time evaluation budgets**, **lint-ratchet-against-merge-base +
"pain" ritual**, and **cache-key soundness invariants** for the
incremental HIR work. What not to copy: its ownership model, its
reactor-replacing concurrency, and its no-SMT-in-production posture.

---
*Plan-level next step (out of scope for this research note): formalize
candidates A1–A5 as a dated plan with per-candidate measurement
preconditions and a "reject if" line, per AGENTS.md PLAN WITH BENCHMARKS
+ "A GATE LANDS WITH ITS DISPROOF".*
