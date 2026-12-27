# Briev Compiler — Agent Guidelines

**2026-07-31:** This is the condensed operating manual (~300 lines). The full
pre-rewrite document is preserved in `AGENTS.md.archive`; reference material
(language syntax, contracts, coding standards, backend architecture) lives in
`docs/architecture/agent-reference.md`. Historical context: `AGENTS_HISTORY.md`,
`AGENTS_HISTORY_2.md`.

## Operating Contract

You are building a compiler that must be correct for **all programs** written
in Briev, not just the test case in front of you. Zero tolerance: "probably
fine" is a critical failure. Every edge case, undefined behavior, or bug in a
file you touch is solved completely NOW — never deferred, never "out of scope,"
never "pre-existing."

Every decision passes three questions:

1. **Does this make the compiler more general, or special-case one pattern?**
   A match arm for `"ring_push"` solves today's benchmark; tomorrow's
   `MyQueue<T>` with `InsertAt <~ my_push(#Lh, #Rh)` demands the same treatment.
2. **Does this add knowledge the compiler must carry forever, or push it into
   configuration/stdlib where it can evolve?** The dividing line is
   `--no-stdlib`: if it must work without stdlib, it's an intrinsic; everything
   else belongs in config or `.bv` files.
3. **If this were the only rule left, would the architecture still hold?**
   Removing any one rule must not break the others.

Patches are unacceptable. There is no "go fast and break things."

## Golden Rules

1. **CONTRACT-FIRST**: Contracts are the source of truth. Never weaken
   `[product > 0]` to `[true]` — fix the code, not the contract.
2. **MAXIMUM EFFICIENT DEFAULT**: The compiler MUST pick the most efficient
   codegen strategy for EVERY program automatically — every case, not just the
   benchmark at hand. This covers every codegen decision: tuple slot
   allocation, collection strategy, probe cost, materialization, loop shape.
   A user should never need a strategy keyword to reach competitive
   performance; a keyword-beaten default is a compiler bug (fix the default,
   never let the modifier carry the win). Strategy keywords (`seq`, `vol`,
   `pack`, `async`, `sync<g>`, `atomic`, `union`, `trap`) exist for a
   DIFFERENT purpose — to express intended behaviour that plain efficient
   codegen cannot: `seq` forces a precise declaration order or sequential
   execution that aggressive vectorization/parallelism would break, `vol`
   demands volatile memory the optimizer may not eliminate, others express
   required embedded/inter-language semantics. They are for correctness and
   intent, never for speed. Requiring a keyword to win is a failing default.
3. **NO OBFUSCATION OF SPECIAL TREATMENT**: The compiler has intrinsics,
   hashwords, reflection, and directives — they exist, and pretending they
   don't is a purist trap. What is forbidden is HIDING them behind
   ordinary-looking syntax. Two-part principle:
   - **Avoid accidental complexity.** Essential complexity (SMT, LLVM IR
     emission) is unavoidable and kept. Accidental complexity (heuristic
     trees, hand-rolled passes that fight the design) is stripped, never
     preserved.
   - **Disclose special treatment.** Every compiler-known behavior carries an
     explicit marker: `#` suffix (intrinsic `Sqrt#`), `#` prefix (hashword
     `#Int`), `!` suffix (compile-time expansion `my_macro!`), `.^`/`.^^`
     (reflection). User-facing directives (`seq`, `pack`, `vol`, `async`,
     `sync<g>`, `atomic`, `union`, `trap`) are ordinary keywords — no `#` —
     disclosed at use (their purpose is correctness/intent, never speed —
     see Rule 2).
   - **NEVER hardcode Rust string matches as built-in functions.**
     `is_digit` → `import char from "std/char.bv"`. Primitive types (Int,
     Float, Bool, Ptr, Void) are the sole bootstrap exceptions.
4. **INTRINSICS BEFORE FRGN**: Check `get_intrinsic_signature()` before writing
   `frgn`. All intrinsic names are PascalCase + `#` suffix (`Sqrt#`).
5. **INTERPRETER IS REFERENCE**: If the interpreter runs it correctly, the
   backend must compile it. Fix codegen, never the interpreter.
6. **ADDITIVE ONLY**: Never modify existing optimization paths — new match arms
   only. The `_ => return None;` fallthrough must remain unchanged.
7. **ALWAYS FINISH**: No `todo!()`, `unreachable!()`, `// TODO:`, or stubs in
   committed code. Every feature wired parser → AST → analysis → codegen → tests.
8. **NEVER DISCARD UNCOMMITTED WORK**: `git checkout --`, `git restore`, and
   `git checkout .` DESTROY work permanently — never use them. Commit your own
   changes with targeted `git add`; never stash others' work. `git reset HEAD`
   is safe (unstaging only).
9. **TESTS OR IT DOESN'T EXIST**: Every feature, code path, and match arm needs
   tests. Select local checks by the per-commit checklist below.
10. **NO PROTOTYPING**: Every optimization is a first-class pass in its proper
    module — never inline analysis into codegen as a shortcut.
11. **EXECUTIVE REQUESTS ARE NOT OPTIONAL**: Told to fix a pattern? Do all of
    it. If prereqs are missing, implement them first.
12. **PLAN WITH BENCHMARKS**: Every performance plan MUST include a baseline
    table of ALL benchmark results at the current commit BEFORE changes, and the
    new results AFTER. Baseline from a clean `cargo build --release` +
    `bash benchmarks/build_and_bench.sh --runtime`.
12b. **PERSISTENT BASELINE WORKTREE**: `../briev-compiler-baseline` holds the
    locked baseline commit for controlled A/B regression detection
    (`bash benchmarks/compare_baseline.sh <name>`). The lock is
    `benchmarks/BASELINE.lock` (tag `compiler-baseline-2026-10-23-tail-loop`, commit
    `42279aaf`); the script verifies it before timing. An intentional alternate
    baseline needs `ALLOW_BASELINE_MISMATCH=1`. Never excuse a regression as
    "noise" without this experiment.
13. **DOCUMENTATION MAINTENANCE IN PLANS**: Every plan must specify which doc
    comments, rationale comments, and architecture docs need updating, and how
    to preserve existing commentary when refactoring.
14. **STDLIB IS THE EXTENSION MECHANISM**: New functionality goes in `.bv`
    files, not new Rust match arms. The compiler teaches; stdlib learns.
15. **NO KNOWLEDGE OF SPECIFIC TYPES**: The compiler must never check for
    `Type::string()` or match `"ring_push"`. Type-specific logic lives in config
    and stdlib. Sole exception: the bootstrap primitives.
16. **FULL PROVENANCE TRACKING**: Every rationale comment carries *when, why,
    what pattern it targets, and how to undo it*. `// TEMP: YYYY-MM-DD:` flags
    temporary solutions with a path to permanence.
17. **DRY**: A pattern appearing 3+ times becomes a centralized helper. Grep ALL
    call sites when changing a helper's behavior.
18. **MIGRATE WHEN TOUCHED**: When you modify a file, migrate its hand-rolled
    instances to the centralized helpers at the same time.
19. **NO TYPE NAME MATCHING**: Never match Briev type names (`t == "Int"`) in
    Rust. Derive LLVM type, protocol category, and ABI width from the
    `TypeUniverse` (via `universe_key()`/`Cast.#` properties) + `CastingGraph`.
    Exceptions: `Type::Ptr(_)`/`Type::Vector`/`Type::Bits(N)` (compiler
    constructs) and `tbaa_node` (operates on LLVM IR type strings). A `git
    grep` for `Type::Custom.*==` in `src/backend/llvm/` and `src/glue/` must
    return zero.
20. **MEASURE BEFORE YOU BUILD**: Before implementing any performance fix, run a
    pre-build A/B experiment on the ACTUAL generated IR (see Performance
    Recovery Protocol). A refuted hypothesis blocks the fix. A regression caused
    by removing a fragile-but-correct optimization is fixed by REBUILDING it on
    the current architecture — never accepted, never re-added as heuristics.
21. **DELIMITER SEMANTIC LOAD**: Each delimiter carries one honest meaning:
    `<>` = compile-time type-level specialization (generics `Stack<T>`,
    protocol variants `#String<UTF8>`, targets `asm<chip>`, groups
    `sync<group>`); `()` = application & binding (calls `f(a)`, params
    `defn f(x)`, construction `Person(...)`, op bindings `op Add: func(#Lh,#Rh)`
    — declarations take params, so `op Add(Float)` is `()`); `[]` =
    containment/bound (`Int[8]`, `[pre]`); `{}` = grouping/definition. Never
    use a delimiter for a different load.
22. **NO IMPLICIT CONCURRENCY**: The reactor never silently decides whether two
    reactive nodes may fire together. If the proof engine proves `pre_A ∧ pre_B`
    satisfiable AND there is no XOR read-write overlap between A and B, the
    compiler DEMANDS the developer classify the pair — `async` on both (explicit
    acknowledgement of simultaneous firing) or `sync<group>` on both (group
    barrier: members that fire hold off finishing until all fired members have).
    An unclassified eligible pair is a compile error.
23. **NO VOCABULARY MATCHING**: The compiler must never recognize specific
    algorithm patterns (softmax, attention, GEMM, dot product, convolution)
    and emit special-case codegen for them. General-purpose passes (warp
    slicing, chain fusion, deferred normalizer, serial unroll) must handle
    every shape. If a specific shape needs a different codegen strategy, the
    GENERAL pass must learn to detect and emit it — not a new match arm in
    the backend. Tier-2 recognized-vocabulary matchers are retired into
    declared stdlib composites once Tier-1 handles them. Vocabulary matching
    is the algorithmic equivalent of type name matching (Rule 15) — it
    creates invisible knowledge the compiler must carry forever and makes the
    language's performance ceiling depend on which patterns the compiler
    author happened to recognize. **Structure-level idiom recognition is
    codified and gated separately** — see
    `docs/architecture/derivation-not-recognition.md` §12 (three
    categories, five gates, derivation-first primacy, silicon carve-out
    with intrinsic-anchored routing; ledger enforced by
    `tests/idiom_ledger_gate.rs`).
24. **PROOFS, NOT SHAPES (2026-09-20)**: The compiler keeps the eternal —
    proofs (aliasing, linearity, single-writer, independence, lifetime),
    rewrite rules licensed by proofs, general lowering machinery,
    metaprogramming, expressiveness. The language keeps the temporal —
    algorithm shapes, composites, stdlib. Softmax is hot now; research
    renames the hot kernel within two years; the compiler must not care.
    The test: delete every algorithm from stdlib; an author writes the
    year-two algorithm with contracts; it reaches the hardware ceiling
    with ZERO compiler changes. Existence proofs (hand-written kernels,
    hand-lowered emitters) are legitimate but MUST carry a retirement
    gate — they retire when general machinery drives the declared
    composite to their numbers. Full doctrine:
    `docs/architecture/proof-vs-shape.md`.

25. **PROOF LICENSES OPTIMIZATION (2026-10-26)**: A discharged obligation is
    an optimization input. The compiler must consume proofs to remove runtime
    checks, branches, bounds tests, and redundant work. Keep the source guard:
    it is intent, documentation, and defense. Manually deleting it is NOT the
    optimization; it bakes one proof result into one app and hides a missing
    proof-consuming pass. Every proof family needs a named consumer (or an
    explicit "no runtime consumer" record). Manual deletion is allowed only
    for literal/constant noise or exact duplicates, and only after an IR A/B
    shows identical emission. Workstream:
    `docs/plans/2026-10-26-proof-consumption-ledger.md`. Lesson record:
    cue = prover proves a guard/fact; lesson = consume the proof in codegen,
    never delete the source guard as the optimization; evidence = `Guarded`
    always emitted `br`; 283 fewer guard branches after elimination + source
    cleanup; 176 restored guards are compiler-elided; restored source produced
    structurally identical IR; confidence = high.

26. **EMISSION FACTS TRAVEL WITH THE VALUE (2026-11-25)**: A fact about what
    was *emitted* — a register's width, its LLVM type, whether it is a hoisted
    sret — belongs to that value, never to a name-keyed map in a struct that
    outlives the body which minted the name. `FunctionContext` already carries
    more than a dozen such maps (`reg_type_cache`, `reg_float_cache`,
    `ssa_old_int_regs`, `phi_field_regs`, `let_bindings`, ...); each one's
    correctness rests on resets maintained by hand, and most have no reset at
    all. The failure always has the same shape: the map says `i32`, the
    emission says `i64`, and every reader of the map is silently wrong. Prefer a
    fresh per-function arena of `RegInfo { name, llvm_ty, briev_ty }` —
    **lifetime by construction, not by discipline**. Adding provenance to a map
    (a set of names to drain at each reset) is the tell that the map, not the
    site, is the defect. Corollary: when a bug class is unclear, build the
    instrument that names the offender (IR verifier, width ratchet, log
    classifier) before touching a single site. Lesson record: cue = 27 invalid
    wasm32 modules, three waves of site-by-site wiring (52 → 27 → 26); lesson =
    the sites are symptoms of facts keyed by name, so the fix is the value
    carrying its own fact; evidence = every failure in the wave was a
    record/emission disagreement (`%t115` recorded i32, emitted i64; `%ac3`
    recorded i32, emitted i64), the width channel has 11 writers against 12
    readers, a blanket `int_bits` fallback regressed 72 programs while a
    record-first read regressed 0, and a per-name provenance set had to be
    invented purely to give a map a lifetime; confidence = high (measured twice,
    in both directions).

27. **A GATE LANDS WITH ITS DISPROOF (2026-12-11)**: Every new gate, ratchet or
    invariant ships in the same commit as the experiment that makes it FAIL, and
    the evidence goes in the commit message. A gate whose failure mode has never
    been observed is not evidence — it is a green tick that launders risk, and it
    will be believed precisely because it is cheap to pass.
    - **Apply it to the gate, not only the feature.** Force the condition it
      guards, run it, record the failure, then restore. If the forced failure
      produces the *wrong* failure (no output, a skipped case, a count of zero
      because nothing ran), the gate is broken: fix the instrumentation before
      trusting the pass.
    - **Give every gate a positive floor.** A count of zero must mean "the bad
      thing did not happen", not "nothing was inspected". Pair it: the census of
      the bad thing AND a floor on the work observed (files swept, releases
      counted, callables reached). A test that asserts only `== 0` passes on an
      empty input forever.
    - **Prefer an assertion in the code path over a census beside it.** A census
      only counts what reaches a reporting site; if a change silently stops the
      work from reaching it, the census reads zero and looks healthy. Assert the
      invariant where it is decided (`debug_assert!` in the derivation), and keep
      the census as the release-build safety net.
    - **Lesson record (2026-12-11)**: cue = a new `GapNoKind` census for
      ownership derivation gaps; lesson = the first version reported
      `0 gaps / 0 releases` when the derivation was deliberately broken, because
      the release never happened and nothing recorded why; evidence = forcing
      `kind_of -> None` turned a fixture with one release into zero releases and
      zero gaps, while the `debug_assert` added afterwards fired immediately with
      `an owned type must have a release kind: Applied("SampleSeries", …)`;
      confidence = high (the disproof experiment is in the commit).
    - **Corollary for probes**: when a fix depends on an assumption about the
      *language* (can this be written at all?), probe it before implementing.
      The 2026-12-11 coll-refinement item was going to add parent-chaining code;
      a three-file probe showed a coll cannot be a refinement parent at all, so
      the deliverable became a pin with a control case instead of speculative
      machinery.


## Performance Recovery Protocol

When a benchmark is at/above parity but a mechanism made it faster before:

1. **Find the fast era.** Read `benchmarks/results/` ratio history for the
   benchmark. Identify the commit/era where it was at or below parity.
2. **Isolate the regression window.** `git log --oneline <fast>..<slow>` over
   the codegen files. Don't assume — verify which commits changed the emission.
3. **Read the removal plan.** The plan that removed the mechanism documents WHY
   and usually the principled alternative. The removal reason decides the
   response: *fragility* ⇒ rebuild on current analysis; *wrongness* ⇒ reject.
   The current plan may describe the intended end-state better than the current
   code implements it.
4. **Derive the principled version** in terms of the CURRENT frontend analysis
   (LoopShape, `node_decompose` segments, CastingGraph) — never re-add the
   removed heuristics verbatim.
5. **Experiment before building.** Transform the actual generated `.ll` when the
   hypothesis is an IR property; use a hand-peeled `.bv` variant only when the
   structure requires it. Link with the harness's exact command. Verify output
   equality at a BOUND that crosses a print boundary before timing. Interleave
   reference/experiment/C timings ×N (`LC_ALL=C /usr/bin/time -f "%e"`) and
   compare averages. Record the full protocol + results in the plan.
6. **The LTO lesson.** `llc -O2` / raw `.ll` inspection does NOT reflect the
   `-O3 -flto` pipeline used by the benchmark harness. Verify every codegen
   claim (loads, hoisting, folding) against the actual linked binary before
   acting on it.

Experiment link command (match the harness exactly):

```bash
clang -O3 -flto -march=native -ffast-math -fdata-sections -ffunction-sections \
    -Wl,--gc-sections "<name>.ll" "lib/runtime/briev_rt.c" -o "<name>"
```

## Architecture Pillars

- **Preserve observable behavior. Briev has no canonical storage or layout.**
  Values of the same type may differ in representation. The compiler may
  even eliminate storage entirely when no observation or explicit constraint
  requires it. Honor exactly the properties pinned by strategy keywords,
  metadata and ABI contracts. Frame accessors report the properties they
  expose. Asking for `::StorageClass` must never force materialization.
  When fixing a layout mismatch, trace the actual value from producer to
  consumer (Rule 26). Use a compatible representation or convert it before
  use. Never impose a type-wide layout to repair a local mismatch.
  See [SPEC §2.1](spec/SPEC.md#21-types-have-no-canonical-layout).
- **Use typed reads and assignments for Briev values.** Use ordinary field
  and collection operations and let the compiler derive storage. Use
  `Load#` and `Store#` when an address and byte width are part of the operation.
  If measured raw code is faster, preserve the useful implementation and
  investigate the equivalent typed code for a missing optimization. Optimize
  raw accesses using proven memory effects, widths and alias facts.
- **Check a software `hold` against the path of a write.** Diagnose a
  conflicting write when the path can overlap the law's guard. An exclusive
  path can write a different value. The assignment form declares the value
  to establish before the active state is observable. See
  [SPEC §9.4.2](spec/SPEC.md#942-static-hold-laws) for implementation status.
- **Derive reclamation from ownership and last use.** Reclaim proven
  process-private storage at managed exit when its lifetime reaches shutdown.
  If ownership depends on intent unavailable to the compiler, diagnose the
  boundary and request the applicable strategy or ambiguity declaration.
  For example, a foreign call may need a contract stating whether it borrows
  or retains a pointer. A missed proof for ordinary private Briev storage is
  a compiler defect. See the [keyword taxonomy](docs/architecture/keyword-taxonomy.md#51-the-memory-ownership-error-arm-as-landed-2026-12-09-w2)
  and [issue #254](https://github.com/Randozart/briev-lang/issues/254).
- **Types are protocol + metadata.** Nothing else: no cached LLVM type, no
  precomputed layout, no name-based lookup.
  `type Int32: Int { spec Bits: 32; };` is the complete definition (plain
  parent name — fundamentals carry no `#` in type positions; physical
  metadata is `spec`, §8.2). Everything
  else is derived from `(protocol, metadata)` by the casting graph at codegen
  time.
- **The casting graph is the single source of truth.** Cast paths
  (`find_path()`), LLVM type resolution (`resolve_llvm_type()`), and protocol
  variant membership all live there. Every codegen site asks
  `self.ctx.casting_graph.resolve_llvm_type(universe, ty, int_bits)` — no
  exceptions, no `rt.properties["llvm_type"]` fallbacks.
- **The normalizer's one job** is registering types in the universe. It does
  NOT resolve LLVM types, inject `Cast.#`, or compute layouts.
- **Frontend-driven dispatch.** The backend CONSUMES decisions; it does not make
  them. Loop shapes, swan-song hoists, density, modulo partitions, inline
  decisions, and unguarded-FFI sets are computed once in the frontend
  (`AnalysisResults`) and read by the backend. Tunables live in
  `config/targets.toml` + `config/ir-lowering.toml`. See
  `docs/plans/2026-07-31-frontend-driven-dispatch.md`.
- **Hash-words**: `#Link<name>` emits `-l<name>`; the current parser still
  uses `#System`. The [staged environment grammar](spec/SPEC.md#76-environment-namespaces-staged)
  replaces it with `env os: System;` and `from os`. Resolve registered
  capabilities by binding identity. Never hardcode aliases or provider names.
  `#Web` is retired. Intrinsics remain undeclared PascalCase#() calls. Category
  hashwords (`#Int`, `#Float`, `#String`, …) are **retired** (Phase A4,
  2026-09-11 — the parser rejects them with the bare-name fix; write `Int`,
  not `#Int`). `#Lh`/`#Rh`/`#T`/`#Self` remain exact op-contract markers.
  See `docs/architecture/hash-words.md`.
- **Intrinsics vs stdlib**: `rm -rf lib/std && brievc --no-stdlib` still
  type-checks `let x: Int = 5` ⇒ intrinsic; else stdlib.
- **No vocabulary matching.** The backend must never pattern-match specific
  algorithms (softmax, attention, GEMM, dot, convolution) and emit
  special-case code. General-purpose passes must handle every shape. If a
  shape needs different codegen, the general pass learns it — not a new
  match arm. The compiler's performance ceiling must never depend on which
  patterns the author happened to recognize.

## Observability as Liveness

A program with no observable effect IS dead code — the compiler is right to
eliminate it. **A value is live if it is consumed by an observable sink.**
Observable sinks come in two classes:

- **FFI sinks** — a function call the host can observe:
  `endprogram code` (syscall 231), `__print_int` / `Print#` (stdout),
  `GetEnvInt#` (runtime-determined bound). These are the classic liveness
  roots.
- **Native sinks** — a compiler-emitted artifact the host reads directly,
  without a per-observation function call:
  - **`vol` stores** — `store volatile` / `load volatile` on state fields and
    Ptr targets (MMIO semantics). The volatile memory location IS the
    observable anchor; the optimizer cannot eliminate it. This is the
    canonical native observable for hardware registers and host-readable
    state.
  - **State-slot writes** (webstack) — every state-field write emits a flush
    record; the host's binding table maps handles to state offsets and reads
    the slots directly from linear memory. No FFI call per observation.
  - **Reactor node-firing** — the reactor IS the observable scheduler; each
    fired node is an observable event. A program's liveness is the reactor's
    ability to keep firing nodes.
  - **`reside` lifecycle law** — `hold G { reside; }` declares open-ended
    residency; the *absence of termination* is the observable.

The fix for a folded loop is NOT liveness hacks (`x == x`, synthetic exit
fields) — it's an observable sink: an FFI call (`endprogram __print_int(result)`)
or a native anchor (`vol let x = result` into a host-readable state slot, or a
runtime-determined bound via `GetEnvInt#("BOUND")`, never `const N`).
Precomputation is correct, not a bug. `--optimize-budget` (default 256)
controls simulation depth; increase it or use runtime bounds — never weaken
contracts.

## Benchmarks

- **Semantic goals, not syntax**: "Can Briev compute X competitively vs C?" —
  not "Does Briev have feature Y?"
- **Benchmarks exist to find flaws**: a failing benchmark means something is
  missing; a "too good to be true" time means the compiler folded dead code.
- **Symmetric by default**: same output as the C reference. When approaches
  differ fundamentally, create `_sym` (mirrors C step-for-step) and `_idio`
  (idiomatic, Briev-native patterns) variants. Never hobble C with `volatile` —
  fix Briev to match or beat C.
- **Two categories**: `--runtime` (throughput, FFI in hot loop) vs
  `--optimizer` (compile-time folding). The harness detects precomputed
  binaries by `.text` ratio.
- **Useful utilities become stdlib functions.**
- When a C pattern can't be ported directly, find the isomorphism (see
  `docs/architecture/benchmark-strategy.md`).

## Plans & Documentation

[docs/ROADMAP.md](docs/ROADMAP.md) is authoritative for delivery status and
priorities. The integrator follows its [maintenance rules](docs/ROADMAP.md#keeping-this-current)
in the same change whenever progress, blockers, syntax coverage, qualification
or scheduling changes. Keep the SPEC authoritative for semantics and link dated
plans for evidence. Routine edits that change none of these need no roadmap edit.

1. Write `docs/plans/YYYY-MM-DD-<topic>.md` before starting plan-driven work.
2. Update `docs/architecture/` in the SAME commit as structural changes.
3. Outdated docs are bugs. Update the tutorial, `spec/SPEC.md`, and the syntax
   highlighter when syntax changes.
4. Behavioral tests, not literal tests — a test must pass after refactoring if
   the behavior is preserved. Test the contract, not the implementation.
5. Timestamped records (`docs/plans/`, `benchmarks/results/`, milestones) are
   historical — never retroactively edit them; reference them.

## Working Rules

- **Gates assert a positive floor (2026-11-25)**: a gate that reports success by
  inspecting nothing is worse than no gate — it launders risk into a green tick.
  Every sweep asserts a minimum count of programs/tests/diagnostics and fails at
  zero or below its declared floor; every classifier ships a test that feeds it
  the ambiguous input. Two false passes were found in three days:
  `cross_target_ir.sh` counted 15 invalid modules as "refused" (the real debt
  was 27, not 12), and `praetor validate --target <file>` exits 0 having
  analysed nothing.
- **License (2026-09-16)**: the compiler is Apache-2.0 **with the LLVM
  exceptions** (`LICENSE`, `NOTICE`). New source files get the LLVM-style
  boxed header (`SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception`).
  Compiled output of Briev programs is EXEMPT from the notice/attribution
  obligations (Sections 4(a)/(b)/(d)) — never add license headers to
  emitted kernels/binaries.
- **Helpful diagnostics** — every user-facing error/warning must state what is
  wrong, supply the relevant proof/why where one exists (e.g. which obligation
  failed), and give the concrete fix. Never dismiss the code or author, and do
  not reference compiler-internal mechanics or documentation file paths.
  Terse, factual, and kind beats verbose. Supply the trivial proof where the
  failure is about proving (e.g. `[true][true]` → "true ⇒ true is trivial").
  See `src/errors.rs` for the house style; sweep existing messages
  opportunistically when a file is touched.
- **Flat control flow** — max 2 nesting levels. Use `?`, `if let`, guard
  clauses, early returns. Deeper logic goes in named helpers. `else if` chains
  deeper than one level are forbidden.
- **HashMap iteration determinism** — every HashMap iteration producing LLVM IR
  MUST be sorted by key (SipHash seed varies per process, up to ~9% perf
  variation). See `docs/architecture/agent-reference.md` §4.
- **Continuous commits** — commit after each logical step; auto-commit when a
  step is complete and tests pass (do not ask). `git add` only intended files;
  never amend; never use `git checkout --`/`git restore`.
- **Keep formatting changes** — formatting-only edits (for example `cargo fmt`
  output) are expected to remain in the tree. Do not revert or undo them when
  touching a file, and do not discard another session's formatting changes;
  keep them in commits with the surrounding work unless the user explicitly
  asks otherwise.
- **Per-commit checklist** — select the checks from the entire change:
  - **Prose only** (README, plans, contributor instructions, other documentation):
    check the diff and affected local links/anchors. Run examples, commands or
    documented workflows whose code, invocation or claimed behavior changed.
    These checks suffice for the local commit. A Markdown file consumed as a
    fixture or build input follows the code path.
  - **Code or mixed changes** (including stdlib, tests, fixtures, build scripts
    and configuration): run `bash scripts/gate.sh quick` and the compiler library
    tests that quick excludes for conformance.

    ```sh
    cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail
    ```

    Without nextest, run `cargo test -p briev-compiler --lib conformance_sweep`
    and require a successful summary with at least one test passed. Quick plus
    this selection covers the active compiler library suite once. If quick’s
    exclusion filter changes, update the complementary command with it.
    Run `cargo build` with no new warnings and `praetor validate --warn --target <dir>`
    for each changed source directory (complexity ≤ 15, lines ≤ 100, params ≤ 6).
    Run the applicable IR, device and benchmark checks. Kani is opt-in.
    Run a focused harness when a specific safety obligation needs bounded
    verification or the user requests it. Record skipped and interrupted
    proofs as unverified. See [Kani harnesses](docs/architecture/kani-harnesses.md).
    Update architecture docs when API contracts change and log bugs in BUGS.md.
  - Run `bash scripts/gate.sh full` before pushes touching shared analysis.
    The local checklist applies alongside the existing CI and release gates.
- **Pain before workaround (2026-12-26)**: when a tooling or design flaw
  tempts you to work around it, record the pain FIRST — a `BUGS.md` entry or
  a dated plan note stating what annoyed you and which workaround you chose.
  A workaround with no pain record is a regression defect; the record is
  what lets someone later fix the root instead of inheriting the scar.
  (Adopted from Blood's `pain`-issue ritual; see
  `docs/architecture/blood-provenance.md` and
  `docs/plans/2026-12-26-blood-adoption-plan.md` P1.)
- **Regression guard**: inspect every match arm (silent regressions come from
  removed arms); verify optimized IR, not just tests; update architecture
  comments; never delete rationale comments — rewrite them.
- **Timing needs same-geometry correctness**: a timing number enters a
  results file only with a same-commit, same-geometry, same-config
  correctness gate (the fused online softmax shipped "72.5 µs" two
  commits before anyone ran the decode probe — got=0; NaN slipped the
  gate metric). Provisional timings are marked provisional in the
  results file itself. Kernel-selecting knobs (e.g.
  `ptx_deferred_online`) are A/B'd with the variant-diff gate
  (`benchmarks/deferred_ab_gate.sh`), never single-arm reference
  checks.
- **Kernel index math needs the on-device gate**: any commit touching
  generated-kernel addressing, masks, swizzles, or decode runs the device
  correctness check at a real shape (e.g. gemm_h_bench 4096³) before push —
  timing-only verification missed a 3-day fill corruption (dd5f5e26, 2026-09-08;
  BUGS.md). Emitted-SPIR-V bitwise ops are additionally pinned by
  `coopmat_fill_bitwise_rhs_are_mask_consts`.
- **Worktree lifecycle (2026-12-27)**. Keep the primary checkout and the
  locked `../briev-compiler-baseline` in Projects. Put temporary worktrees in
  a private, task-specific scratch directory outside Projects. Record the
  owner, purpose, base revision, path and retirement condition in the private
  task checkpoint. Prefer a commit archive for read-only qualification.
  Give concurrent builds separate target directories. Applications should pin
  a qualified compiler revision and matching configuration and library. A
  temporary worktree path must never become their default dependency.
  - At handoff and completion, inventory `git worktree list --porcelain`.
    Check registration, HEAD, locks, active processes, open files, external
    references, branch ancestry, staged, unstaged, untracked and ignored
    files. A clean status alone cannot establish that a tree is disposable.
  - Integrate unique work first. Verify patch equivalence for rewritten
    history. Preserve evidence outside disposable build directories and
    qualify downstream replacements before retiring dependencies. Keep and
    record any active, locked, dirty, shared or uncertain checkout.
  - Recheck immediately before removal. Use `git worktree remove <exact-path>`
    for each verified idle, integrated scratch checkout. Never force removal,
    bulk prune or delete by wildcard. Apply branch hygiene below afterwards.
    Clean only owned, reproducible scratch outputs. Report retained trees and
    their release conditions in the handoff.
- **Branch hygiene (2026-12-03)**: branches are temporary work surfaces, not
  permanent artifacts. After a branch is merged into main, delete it locally and
  on the remote (`git branch -d <name>` + `git push origin --delete <name>`).
  Experiment branches that are rejected (superseded by general machinery, or
  explicitly abandoned) must be documented in a plan file under
  `.opencode/plans/` — record what the experiment did and why it was rejected,
  so the knowledge is not lost when the branch is deleted. Stale unmerged
  branches (docs-only commits, merge-only commits, superseded feature branches)
  should be deleted after verifying their commits are either already in main or
  explicitly not needed. Fork remotes (`fork/`, `otto/`, `otto2/`) belong to
  contributors — do not delete them. The first cleanup (2026-12-03) deleted 36
  local branches + 23 remote branches; see
  `.opencode/plans/2026-12-03-branch-cleanup.md` for the full record.
- **Git workflow: branch consolidation (2026-12-03)**:
  - **Conflict prediction:** `git merge-tree <main> <branch>` is a *merge-check*
    (is the branch already merged?), not a *conflict-predictor*. It reports "0
    conflicts" when the branch's files are unchanged relative to the merge base,
    but actual merges can still conflict if main has moved forward. For actual
    conflict prediction, use a dry-run merge: `git merge --no-commit --no-ff
    <branch>` then `git merge --abort`. Or use `-X ours` / `-X theirs` which
    resolve conflicts automatically.
  - **Consolidation strategy:** For experimental branches where main is the
    authoritative version, use `git merge -X ours <branch>`. This resolves every
    conflict in favor of main: new files from the branch land (no conflict),
    modified files take main's version on conflict. For feature branches where
    the branch is the authoritative version, use `git merge -X theirs <branch>`
    or resolve conflicts manually. Always run `cargo build` + `bash
    scripts/gate.sh quick` after a merge to verify the compiler isn't broken.
  - **Local-only branch safety:** Before deleting a local-only branch (no
    remote), either: (1) push it to the remote first (`git push origin
    <branch>`) so it can be recovered, or (2) verify its code is already in main
    (via content check, not just `merge-tree`). Use `git branch -D <branch>`
    only after verifying the branch is either fully merged or explicitly
    rejected. Document rejected experiments in `.opencode/plans/` before
    deleting.
  - **Verification after merge:** `cargo build` (no new warnings), `bash
    scripts/gate.sh quick` (tests pass), `git push origin HEAD:main` (land the
    merge), `git branch -d <branch>` (delete the local branch), `git push origin
    --delete <branch>` (delete the remote branch, if it exists). See
    `.opencode/plans/2026-12-03-git-workflow-doctrine.md` for the full record.
- **System-level changes**: trace the full data flow; verify claims in source
  (file:line), not memory; check `git diff --stat` between eras; map ALL
  benchmarks not just the regressed one; identify every gate on the path and the
  single decision point that matters; state the hypothesis AND its verification
  test, then RUN it.
- **Interpretation of benchmark numbers**: never blame "noise" or "HashMap
  iteration order" without a controlled A/B (old vs new compiler, full suite,
  same machine). Document results before corrective action.

## Commands

- **Build**: `cargo build` · **Test**: `cargo test --lib` (default emission is
  typed HIR since 2026-11-09; `BRIEV_HIR_EMIT=0` opts back to the AST path)
- **Fast gates**: `bash scripts/gate.sh quick` (nextest: lib minus the full
  conformance sweep + focused integration suites; ~1–2 min warm) /
  `bash scripts/gate.sh full` (all test binaries in parallel). cargo-nextest
  runs test binaries concurrently; `cargo test` serializes them (~110
  integration binaries). CI uses `cargo nextest run --lib --all -j 4`; the
  AST opt-out suite runs nightly, not per commit.
- **Test backend registry**: `cargo test --lib -- backend::tests`
- **Compile RBV**: `./target/release/brievc rbv <file.rbv>`
- **Benchmark**: `bash benchmarks/build_and_bench.sh` — always use this harness.
  Every gate and benchmark run appends one row to **`benchmarks/RUNS.md`**
  (timestamp, commit + `-dirty`, what, outcome, counts, evidence path) via
  `scripts/run_record.py`; the register is append-only and must never be edited
  by hand. A number with no row is not a result.
  Ad-hoc timing produces false hangs and imprecise numbers.
- **Compare against baseline**: `bash benchmarks/compare_baseline.sh <name>`
- **`.ll` determinism gate**: `bash benchmarks/ll_determinism_check.sh --quick`
  (code commits) / full mode (backend-touching commits) — compiles the corpus
  twice in separate processes and byte-compares; enforces the sorted-HashMap
  iteration rule on emitted IR. `benchmarks/toolchain_matrix.sh` (S5-A):
  run before releases and on backend commits — per-installed-clang corpus
  verdicts.
- **Praetor (changed files)**: `praetor validate --warn --target <dir>` where
  `<dir>` is the **directory** containing your changed files (e.g.
  `praetor validate --warn --target src/backend/llvm`). `--target` is a
  directory, **not** a file — `--target src/foo.rs` prints "target is not a
  directory" and **silently passes without analyzing anything** (exit 0). To
  check a single file, copy it to a temp dir and target that dir:
  `mkdir -p /tmp/pt && cp src/foo.rs /tmp/pt/ && praetor validate --warn --target /tmp/pt`.
  Pre-existing diagnostics in untouched files are the project baseline — the
  gate is "no NEW diagnostics in changed files", not a clean tree.
- **Praetor (full project)**: `praetor report` (markdown/html to stdout or
  `--output`). `praetor validate` exits 1 on ERROR-level diagnostics;
  `--warn` also fails on warnings. See `docs/architecture/praetor-log.md`.
- **Praetor policy (2026-08-01)**: run Praetor on changed files as part of the
  per-commit checklist to **keep the codebase clean**; there is **no pre-commit
  git hook** (decided — do not re-enable). `[intent]` validation stays
  **disabled** in `.praetor.toml` (do not enable).

## Reference Index

| Resource | Location |
|----------|----------|
| **START HERE — fresh-session orientation** | `docs/plans/INDEX.md` — current status map: live foreign lanes (do not touch), the active umbrella + ordering, every workstream's remaining work with pointers, open bugs, recommended starting points. Read before picking up any plan |
| **Briev-native runtime + family realignment (active 2026-09-09)** | `docs/plans/2026-09-09-briev-native-runtime-and-family-realignment.md` — briev_rt.c elimination family-by-family (A+B+C DONE on `feat/briev-native-runtime`: cast lanes, print family, string ops — 14/14 parity corpora), embedded fold, Electronics `.ebv`, `.sbv` Silicon, logo swap. Parity harness: `bash benchmarks/parity/run.sh`. Amendments (2026-09-10): expressiveness closure, allocator ownership, `Asm#` two-mode intrinsic, `inline_frgn!` plugin |
| **Briev capability frontier (2026-09-10)** | `docs/architecture/briev-capability-frontier.md` — expressiveness-closure principle (the compiler's optimum must be expressible in the language), tier table, contracts-vs-UB inversion, self-hosting endgame |
| **GPU backend handoff (.abv/.bv, active 2026-08-31)** | `docs/HANDOFF-2026-08-31-gpu.md` — SPIR-V kernel backend + offload chain state, doctrine (.abv = pure GPU, .bv = CPU + verified offload), next steps (M1 GEMV bench, O2-O6 ladder), trap list. Also: `docs/plans/2026-08-31-vitriol-gemm-comparison.md` (benchmark target + ledger), `docs/plans/2026-08-31-abv-gpu-by-default.md` (route fixes log)
| **Proof vs shape doctrine (2026-09-20)** | `docs/architecture/proof-vs-shape.md` — Golden Rule 24's full statement: the compiler keeps the eternal (proofs, proof-licensed rewrites, general lowering, metaprogramming), the language keeps the temporal (algorithm shapes, composites, stdlib). Worked example: the M3 synthesis near-miss. Metaprogrammed-composites plan (M3/M4 revised): `docs/plans/2026-09-20-metaprogrammed-composites.md` |
| **Derivation, not recognition (2026-09-30, foundational)** | `docs/architecture/derivation-not-recognition.md` — the compiler's obligation: the programmer declares **intent**; the compiler **derives** code from facts+proofs; **recognition is the cardinal sin** (Rule 23). Every declared fact must be consumed by a pass; naive fallback is a floor with a retirement gate, never a ceiling. Recognition gate (mechanical), coverage ledger (construct × proof → pass → test), acceptance test (delete stdlib algorithms; year-two algorithm hits the ceiling, zero compiler changes). Governs `docs/plans/2026-09-30-kernel-plan-and-per-target-lowering.md` |
| **Keyword taxonomy + ambiguity keywords (2026-09-30, discussion pending decisions)** | `docs/architecture/keyword-taxonomy.md` — three categories: **strategy keywords** (`seq`/`vol`/`pack`/`async`/`sync<g>`/`atomic`/`union`/`trap`; behaviour constraints, **never** faster — the default is already fastest for the semantics), **ambiguity keywords** (declared at the site of confusion; resolve a strategy choice whose effectiveness is uncertain and up to intent — e.g. memory `store`/`free`), and **intrinsics/fundamentals** (hardware primitives, separate). Observability razor + the warn-the-default / error-when-needed soundness rule. Feeds Rules 2/3/22. §5.1 records the landed memory-ownership arms (default derives; `free`/`keep` disclose; a contradicted hint on a non-foldable consumer is an ERROR); the `wait` (§11.7) and `device` (§13.1.1) entries record the 2026-12-09/10 additions |
| **Type facts: declared / derived / observed (2026-12-10)** | `docs/architecture/type-facts.md` — Briev has no canonical layout, so a type fact comes from exactly three tiers: a **declared contract** (ABI/hardware; `String`'s header, `device` addresses, `Ptr` word), a **derived structure** (`coll` + `Ptr<T>` ⇒ heap, `T[N]` ⇒ inline), or a **frozen observation** (`::Bytes`, `::Alignment`, `::StorageClass`). Rules R1 (layout is asked, never assumed), R2 (capability is a descriptor field, never a type name), R3 (observation never influences materialisation). The load-bearing split: **`owns_heap_storage`** is a declaration fact the release/liveness passes read; **`::StorageClass`** is a per-point frozen fact that may answer `NotMaterialized` and no pass may read |
| **Per-architecture checklist (2026-12-10)** | `docs/architecture/per-arch-checklist.md` — every place a new chip touches (`config/targets.dbvl`, `config/syscall-table.toml` + `[lookup]`, asm lowering/operand classes, `config/width-literals.toml`, `capabilities.rs`) **and the gate that proves each**: header conformance, `cross_target_ir.sh`, width-literal ratchet, `cross-target-baseline.toml`, `cross_target_output.sh`, `toolchain_matrix.sh`. A chip is supported when each row is proven, not when hello-world compiles |
| **Hardware-manipulation expressiveness (2026-09-30, active plan)** | `docs/plans/2026-09-30-hardware-manipulation-expressiveness.md` — to beat CUDA, reach **every** hardware capability (closure) via five layers: L1 primitives (audit the intrinsic registry + `Asm#` vs each ISA), L2 execution-model (grid sync, persistent, warp-spec, clusters/DSMEM, dynamic parallelism, multi-GPU, ordering), L3 shape/schedule (site-local control where the cost model is uncertain — ambiguity keywords/metaprogramming, never strategy keywords), L4 fundamental binding, L5 derivation (tier migration = the default win). Non-negotiables: derive the default, disclose escapes, no recognition, no speed keyword |
| **GPU syntax decision record (2026-09-30, authoritative design)** | `docs/architecture/gpu-syntax-decision-record.md` — the resolved syntax and architecture (D1–D27, A1–A10): shape = node parametric modifiers (`tile`/`stage`/`unroll`/`split`/`vector`/`swizzle`/`fragment`, D1/D14, override+warn D2); execution = `scope<subgroup|workgroup|cluster|grid[, size]>` blocks (D3/D5/D15/D22, two roles incl. multi-node fusion D24/D25), `persistent` derived + `persistent node` (D6/D9), `shared name: T[N]` only in a scope (D8/D10/D23), extended `sync<…>` one keyword/two domains (D4/D7); fundamentals as types `Tensor<elem,M,N,K>` (D11/D13/D21); laws via `lemma_properties` + `injective` (D17/D19/D20); ambiguities = diagnostics only (D18); primitive path layered (D26); PTX+SPIR-V first (D27). Also records the philosophical thread (derivation-not-recognition, the three keyword categories, the observability razor, preconditions-are-the-scheduler, the soundness warn/error rule), the reference-kernel expressibility exercise, and 11 open items |
| **Followup stages (2026-09-24, active umbrella)** | `docs/plans/2026-09-24-followup-stages.md` — the post-metaprogramming queue: Front D deferred-emitter retirement A/B → cross-dialect interop waves 1-3 → GPU re-rank (attention 198→125 µs, S3b GEMM, warp-slice thresholds, M4 ladder). Excludes live foreign branch `feat/e14a-intent-synthesis` |
| **GPU dialect beyond CUDA/ggml (active 2026-09-20)** | `docs/plans/2026-09-20-gpu-dialect-beyond-cuda.md` — 4 tracks: general machinery (M2→M3→M4), GEMM pipeline (S3b→S5), proof infrastructure, hand-written references. Benchmark targets: 4096³ ≥42 TF, attention ≤58 µs f16 |
| **GPU CODEGEN DOCTRINE (.abv = peak everywhere, active 2026-09-04)** | `docs/architecture/abv-gpu-doctrine.md` — one program → peak on every probed device; Briev-owned codegen only (no nvcc/cuBLAS in the path); backend tier architecture (portable SPIR-V + per-vendor projections from ONE frontend plan); coopmat ceiling physics + the standing microkernel measurement. Campaign: `docs/plans/2026-09-04-beyond-coopmat.md` (Stage 0 ceiling truth → Stage 1 portable extraction → Stage 2 Briev PTX tier, gated)
| **cbv foreign HW + MMIO (active 2026-08-27)** | `docs/plans/2026-08-27-cbv-foreign-hardware-and-mmio.md` — extern HDL imports + `@addr` MMIO pins on .cbv; Slice C (VolatileLoad#/Store#) DONE |
| **Backend scaffolding set (active 2026-08-23)** | `docs/plans/2026-08-23-backend-scaffolding-foundation.md` (foundation, first) + parallel: `-vm-compile-tail-parity`, `-spirv-kernel-emission`, `-circt-toolchain-validation`, `-webstack-v2-completion` |
| **Capability matrix (backend surfaces)** | `src/backend/capabilities.rs` — declare before emitting, reject out-of-surface programs with what/why/fix |
| **Backend contracts & decision record** | `docs/architecture/backend-contracts.md` — per-backend charters, emission invariants, ABI decisions, known limitations |
| **The ptxas contract** | `docs/architecture/ptxas-contract.md` — what the assembler decides vs what survives the PTX text; control surface (maxnreg, pinning, offline-vs-JIT), drift ledger, the honest 1.9/27.5/42 TF ladder, NVPTX verdict |
| **Rigorous methodology (REQUIRED reading)** | `docs/handoff-methodology.md` — the investigate→plan→experiment→implement→verify→document loop, evidence standard, and failure modes, with the frontend-driven-dispatch session as the worked example |
| **IR layers, serialized artifacts, BIRD naming decision** | `docs/architecture/ir-layers-and-naming.md` — HIR vs AST vs BEAST vs reserved BIRD; plugin intent; cleanliness exit criteria |
| **Language syntax, contracts, coding standards, backend rules** | `docs/architecture/agent-reference.md` |
| **Full pre-rewrite guidelines** | `AGENTS.md.archive` |
| **Historical context** | `AGENTS_HISTORY.md`, `AGENTS_HISTORY_2.md` |
| **Session report (2026-08-27)** | `docs/2026-08-27-session-report.md` — end-state map, working discipline (tree-revert hazard), live gates, deferred index, first tasks |
| **Session report (2026-07-31)** | `docs/2026-07-31-session-report.md` |
| **Bug diagnoses** | `BUGS.md` |
| **Architecture overview** | `docs/architecture/overview.md` |
| **GPU backend strategy (full optimization landscape)** | `docs/architecture/gpu-backend-strategy.md` — Roofline reality, emitter-route evaluation (hand-PTX vs LLVM NVPTX vs SPIR-V), async pipelines (cp.async/ldmatrix), Briev "beat CUDA" levers (cross-node fusion, zero-divergence vectorization, bank-conflict synthesis), multi-vendor matrix, roadmap |
| **GPU strategy selection (shape-driven, 2026-09-16)** | `docs/architecture/gpu-strategy-selection.md` — the cost model (`src/analysis/gpu_strategy.rs`) that picks tile/stages/load-path per shape; wins small shapes (64³–256³) vs cuBLAS, parity at 1024³/2048³, loses 512³/4096³ (kernel-efficiency gap); fused-attention 10×-regression finding. Full lever ledger: `docs/plans/2026-09-16-gpu-strategy-findings-and-levers.md` |
| **Briev vs CUDA structural-capability thesis** | `docs/architecture/briev-vs-cuda-thesis.md` — why Briev's reactive-node-DAG + contracts architecture enables proof-based correctness, program-derived scheduling, shape-driven strategy synthesis, and reference-verified codegen — automatic behaviors CUDA's kernel-as-unit model has no mechanism to produce. The strongest claim: the contract-proved compiler writing itself |
| **Backend type dispatch** | `docs/architecture/backend-type-dispatch.md` — read first before backend type code |
| **LLVM backend architecture** | `docs/architecture/backend-architecture.md` — read first before LLVM backend changes |
| **Casting protocol** | `docs/architecture/casting-protocol.md` |
| **Hash words** | `docs/architecture/hash-words.md` |
| **Benchmark strategy** | `docs/architecture/benchmark-strategy.md` |
| **GLUE FFI (how to link/export/import/add a language)** | `docs/architecture/glue-ffi.md` + `docs/guides/ffi-and-export.md` |
| **Intrinsics vs stdlib** | `docs/architecture/intrinsics-vs-stdlib.md` |
| **Iterable protocol (iteration/length/String/reflection)** | `docs/architecture/iterable-protocol.md` — read before foreach/b-each/collection/reflection code; plan: `docs/plans/2026-08-12-iterable-protocol.md` |
| **Slicing (zero-copy view + strided gather, 2026-10-09)** | `docs/architecture/slicing.md` — `List`/`Vector<N>` share a layout, so a contiguous `data[a:b]` is a free pointer rebase (no `Alloc#+Copy#`); strided `data[a:b:c]` gathers. The alias caveat + A/B live there; read before slice/collection-layout code |
| **String unification + boundary (implemented 2026-08-14)** | `docs/plans/2026-08-14-string-unification-and-boundary.md` — `#String` is `Iterable<Char>`, `.^^Element`, `Abs#`/bit-intrinsic migration, slice-6 blockers |
| **Universal chaining (simplified 2026-11-08)** | `docs/architecture/universal-chaining.md` — dot unifies all call surfaces (member/`#`/`$`/`!`/reflection); `expr into name` binds a real local, `.(Type)` is a cast step; back-refs/capture removed (`>>` is shift only). Plan: `docs/plans/2026-11-08-language-surfaces-attr-and-chaining.md` |
| **Frontend-driven dispatch (active plan)** | `docs/plans/2026-07-31-frontend-driven-dispatch.md` |
| **kalman/float_math parity (active plan)** | `docs/plans/2026-07-31-regain-kalman-float-math-parity.md` |
| **accel GPU offload (implemented 2026-08-06)** | `docs/plans/2026-08-06-accel-gpu-offload.md` |
| **endprogram/beginprogram (active plan)** | `docs/plans/2026-08-06-endprogram-beginprogram.md` |
| **Execution model (reactor/pseudo-loop)** | `docs/architecture/briev-execution-model.md` — the reactor IS the scheduler; no `main()`, `beginprogram` is sugar, equilibrium = idle; read before any embedded or reactive work |
| **Reactive recipes (shapes that compile)** | `docs/guides/reactive-recipes.md` — the known-good multi-node/counter/async-classification shapes, each paired with the diagnostic its deviation produces; authoring-level companion to the execution-model doc |
| **Defn liveness emission** | `docs/architecture/defn-liveness.md` — imports grant capability, liveness gates emission; dead defns are never emitted (no LTO dependence); intrinsic→helper table in `src/analysis/defn_liveness.rs` |
| **Machine entry (bootstrap, @ wiring, wake sets)** | `docs/architecture/machine-entry.md` — bootstrap node = authored reset; `node @ vector` = machine-vectored, `node @ address` = reactor-pass; frontier-driven equilibrium (wake sets); register shim pattern; pinned symbol ABI. Plan: `docs/plans/2026-09-14-bootstrap-kernel.md` (+ Addendum A) |
| **Spec / tutorial** | `spec/SPEC.md`, `learn-briev/` |

## For OpenCode

1. Read CLAUDE.md and this file for full context.
2. Follow Contract-First Philosophy — never weaken contracts.
3. Apply the per-commit checklist in Working Rules.
4. Document bugs and root causes in BUGS.md.
5. Never add Rust built-ins for things the standard library provides.
6. **No prototyping**: every optimization is a first-class pass in its module.
7. **Never weaken C benchmarks**: fix Briev to match or beat C.
8. **Interpreter IS the reference**: add to interpreter first, then codegen.
9. Write `docs/plans/YYYY-MM-DD-<topic>.md` before plan-driven work.
10. Update `docs/architecture/` in the same commit as structural changes.
11. Add Kani proof harnesses for all new safety-critical code.
12. Run Praetor on new/changed files.
