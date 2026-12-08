# 2026-12-08 — Research: catching compiler defects at compile time

**Status:** RESEARCH. Answers the question "we keep running into bugs — how do we catch
them at compile time, durably?" Findings, gap analysis, prior art, and a proposal for a
layered verification strategy. No code changes.

## 1. What the bug history says

`BUGS.md` (18 530 lines, 653 sections) is the defect ledger. Reading the last ~30 days
(2026-11-09 → 2026-12-07) reveals a small number of recurring **bug classes**, not random
failures:

| Class | Defects (BUGS.md anchors) | What existing gates missed it |
|---|---|---|
| **ABI / width mismatch** (value recorded at one width, emitted at another) | wasm32 IR debt 27→0 (2026-11-25/28, `BUGS.md:1935`…`2226`), `width_literal_ratchet` over budget (`BUGS.md:280`), #175/#177 (`BUGS.md:1597`/`1635`) | `ir_verify.rs` runs `opt -passes=verify` **host-only** (`src/ir_verify.rs:41`); cross-target debt only visible via `scripts/cross_target_ir.sh` sweep with a ratchet `config/cross-target-baseline.toml` — a gate that only exists after the debt was *discovered* |
| **Match-merge / binding-name-map emission** (stale name→slot maps leak across arms) | #188/#190 (`BUGS.md:1367`), #224/`match_arm_binding_leak` (`BUGS.md:280`, `818`) | Nothing. Emission bugs of this kind produce *valid* IR that computes the wrong thing — the IR verifier cannot see it; only a differential (interpreter vs native) or golden test catches it |
| **Reclamation / leaks** (values never freed, double-free, UAF) | #218 print-as-escape leak (`BUGS.md:509`), #220/#221 arena (`BUGS.md:1032`/`1099`), #223 self-tail leak (`BUGS.md:868`), kiosk detect_faces 97 KB/call | `tests/memory_campaign.rs` (ASan/LSan/UBSan + Valgrind over generated programs) exists but is a *campaign* (opt-in, `scripts/defect_campaign.sh`), not a per-commit gate; leaks surface at runtime soak, not compile time |
| **Uninitialised handles / storage** | #194 bare struct `let` (`BUGS.md:665`), `Malloc#` folded to `undef` (`BUGS.md:2226`), `Alloc#(n<=8)` null (`BUGS.md:569`) | IR verifier sees the *type* of the store, not whether the slot was initialised; only runtime (sanitizer) catches it |
| **Cross-lane divergence** (same program, different results per backend/target) | aarch64 `brk` operands (`BUGS.md:2309`), CUDA image faults (`BUGS.md:1708`), SPIR-V tiles (`BUGS.md:1700`) | Each lane has its own test; there is **no systematic differential gate across lanes** at compile time |
| **Gate defects** (the gate itself miscounts / fails fast / asserts no floor) | tier1 sweep fail-fast (`BUGS.md:45`), `cross_target_ir` classifier 12-vs-27 (`BUGS.md:1935`), `ir_verify` name→def not function-scoped (`BUGS.md:280`) | Meta: these are why bugs hid for days. The house rule "a gate must assert a positive floor" (AGENTS.md Working Rules) is the direct response |

**Key observation:** the two *biggest* classes — match-merge/binding bugs and reclamation
leaks — are **semantically wrong but IR-valid**. A static IR verifier cannot catch them.
What catches them is **differential testing** (interpreter vs native vs other lanes) and
**runtime sanitizers**, which today are *campaigns*, not *gates*. That is the core gap.

## 2. What the compiler already has (verification layers)

1. **Contracts / prover (compile-time):** `src/proof_engine/mod.rs:33` (`prove_contract`, Z3
   arbiter via `briev-verify/src/smt.rs:175`), `callgate.rs:27` (3-tier call-site gate),
   `checkfree` (`src/typechecker/mod.rs:6047`), `verify_bodies` (`briev-verify/src/verify.rs:560`).
   Catches: contradictory/tautological contracts, out-of-bounds subscripts, body ⇒ postcondition.
   Does NOT catch: mis-ABI, stale name maps, leaks.
2. **IR verification:** `src/ir_verify.rs:41` — own checks (`undefined_call_targets`,
   `mismatched_call_signatures`, `mistyped_operands`) + `opt -passes=verify` / `clang -x ir -c`,
   **host target only**, pre-link (`src/compile.rs:3729`). Catches: malformed IR, wrong arg
   types. Does NOT catch: semantic miscompiles.
3. **Cross-target IR sweep:** `scripts/cross_target_ir.sh` — per-target IR validity with a
   ratchet `config/cross-target-baseline.toml` (monotonic floor). `scripts/ir_verify_corpus.sh`
   — dual-compile sweep with `tests/ir_verify_allow.txt` ratchet. These are the *instrument
   that names the offender* pattern (AGENTS.md Rule 26 corollary).
4. **Differential / golden:** `tests/interpreter_corpus_parity.rs` (exit-code parity),
   `tests/deterministic_transitions.rs` (proptest scripted differential, family 13),
   `tests/memory_campaign.rs` (ASan/LSan/UBSan + Valgrind over generated ownership programs),
   `fuzz/fuzz_targets/*` (frontend, arithmetic, welltyped, …), `tests/daily_use_smoke.rs`
   tier1 corpus (compile+link+run goldens).
5. **Determinism:** `benchmarks/ll_determinism_check.sh` (compile twice, byte-compare).
6. **Gate orchestration:** `scripts/gate.sh quick|verifier|full` + `scripts/gate.py`
   (`briev-gate/v1` evidence contract), `docs/architecture/compiler-correctness.md`.

## 3. Prior art (what comparable systems do)

- **Miri (Rust)** — an *interpreter of MIR* used as a **differential oracle**: run the same
  program through the compiler's output and through the interpreter, compare. Detects UB
  (OOB, UAF, uninitialised, type invariants, data races, leaks) that static checks miss.
  The canonical pattern: *the reference interpreter is the oracle; the codegen output must
  agree.* Briev already has this (interpreter as reference, Rule 5) but only at the
  exit-code level, not at the observable-output level. (https://github.com/rust-lang/miri)
- **LLVM lit + FileCheck regression tests** — small distilled IR snippets with `RUN:` lines
  and pattern checks; each bug gets a minimal repro pinned as a regression test; auto-generated
  check lines (`update_llc_test_checks.py`). The pattern: *one minimal fixture per bug,
  checked against the emitted artifact* (Briev's tier1 corpus + goldens are the equivalent).
  (https://llvm.org/docs/TestingGuide.html)
- **LLVM verifier** — `opt -passes=verify` after every pass; Briev's `ir_verify.rs` mirrors this
  but is host-only and pre-link only.
- **Alive / SMT-based transform verification** — verifies an IR transform preserves semantics
  (equivalence under SMT). Relevant if Briev later wants to prove an optimization pass is
  semantics-preserving, not just that output is valid.
- **Kani** — Rust's SMT-based verification for *safety-critical code*; Briev already uses it
  for the SMT cache (MEMORY.md). Pattern: property-based proofs for the compiler's own code.
- **Self-hosting dogfooding** — the compiler compiles itself (or a fixed corpus of real
  programs) every commit; regressions surface as *the compiler fails on its own stdlib*,
  which is the strongest possible signal. Briev's stdlib + benchmarks are this dogfood corpus.

## 4. The gap and the durable fix

The recurring pain is not "no verification exists" — it's that the **differential and
sanitizer layers are campaigns, not gates**, and the **cross-lane differential is absent**.
The durable answer is to promote three layers to *per-commit, ratcheted, positive-floor*
gates:

1. **Interpreter-as-oracle differential (the Miri pattern, compile-time).** For every corpus
   program that has a well-defined observable output (exit code + stdout), run **both** the
   native binary and the reference interpreter and **assert the outputs match**. Today
   `interpreter_corpus_parity.rs` compares only exit codes; extending it to compare the
   full stdout (where determinism allows) closes the match-merge/binding class — those bugs
   are IR-valid but *compute the wrong number*, which a value differential catches. This is
   exactly Rule 5 (interpreter is reference) made into a gate.
2. **Cross-lane differential.** Run the same program on every supported lane (x86_64, aarch64,
   wasm32, SPIR-V where a host exists) and assert identical observable output. Closes the
   cross-lane divergence class. `cross_target_ir.sh` already sweeps per-target IR validity;
   the missing step is per-target **output** parity where a runtime exists.
3. **Memory-safety gate (sanitizers as a gate, not a campaign).** `tests/memory_campaign.rs`
   already generates ownership-heavy programs and runs them under ASan/LSan/UBSan + Valgrind.
   Promote it to a per-commit (or daily) gate with a **declared floor** (N programs must run
   clean) so an empty or shrinking sweep cannot pass silently. This is the "a gate must assert
   a positive floor" rule applied to the leak class.

**Cross-cutting invariants every gate must carry** (from the gate-defect class):
- **Positive floor** — assert a minimum count of programs/tests; fail at zero.
- **Ratchet** — checked-in baseline (allowlist / toml) so a *new* failure and a *stale*
  exemption both fail; debt can only move one direction (the wasm32 27→0 ratchet is the
  model).
- **Collect-all-failures** — a sweep must report *every* failing fixture, not fail-fast
  (the tier1 defect, `BUGS.md:45`).
- **Function-scoped IR attribution** — `ir_verify.rs` name→definition must be per-function
  so a defect is attributed to the right site (the second small defect in `BUGS.md:280`).
- **Same-geometry correctness before any timing/number is recorded** (AGENTS.md working rule).

**What stays a campaign (not a gate):** SMT body verification (`verify_bodies`) and fuzz —
expensive, probabilistic; keep them scheduled (nightly) with ratchets, not per-commit.

## 5. Proposal (if formalised)

A single plan, three additive gates, each with a positive floor + ratchet + collect-all:
- **G1: full-output interpreter differential** over the tier1/stdlib corpus (extend
  `interpreter_corpus_parity.rs`).
- **G2: cross-lane output parity** (extend `cross_target_ir.sh` to compare observable output
  where a runtime exists; ratchet per-lane).
- **G3: memory-safety gate** (promote `memory_campaign.rs` to a per-commit gate with floor).
Plus the two small `ir_verify.rs` fixes (function-scoped attribution; keep the own-checks).

All additive (Rule 6); each gate names the offending program with a what/why/fix diagnostic
(house style); each carries provenance (when/why/undo) per Rule 16.

## Sources

- Local: `BUGS.md` (653 sections; anchors cited above); `src/ir_verify.rs:41`;
  `scripts/cross_target_ir.sh`; `scripts/ir_verify_corpus.sh`; `scripts/defect_campaign.sh`;
  `tests/interpreter_corpus_parity.rs`; `tests/deterministic_transitions.rs`;
  `tests/memory_campaign.rs`; `src/proof_engine/mod.rs:33`; `briev-verify/src/verify.rs:560`;
  `docs/architecture/compiler-correctness.md`; `AGENTS.md` (Golden Rules, Working Rules).
- Web: Miri (https://github.com/rust-lang/miri); LLVM Testing Guide (lit/FileCheck,
  https://llvm.org/docs/TestingGuide.html); LLVM IR UB Manual (https://llvm.org/docs/UndefinedBehavior.html).

**Offer:** switch to **PLAN** to turn this into a concrete plan (the three gates above), or
**PIPELINE** to run research→plan→confirm→grind end-to-end.
