# Hygiene, coll-refinement aliases, and named Sendto

**Date:** 2026-12-11
**Predecessor:** `2026-12-11-ownership-switch-to-derived-facts.md` (landed; nine
invariants gated, corpus gap census at zero).
**Status:** ALL THREE LANDED 2026-12-11 — `5d22f7494` (C1 untrack .pyc),
`851606044` (C2 format main.rs), `d085e41d4` (A: coll refinements unreachable),
and the B commit (named `Sendto`).

**B result.** `Constraint::BorrowingSyscall` now carries an optional
`(argument index, absent mask)` rule, and the solver decides it with the constant
lattice in reach — the walk site cannot, because the mask proof is a lattice
question. `mask_proves_absent` is shared with the numeric rule so the proof cannot
drift between spellings. Two real bugs were found while wiring it, both by the
test: the TOML loader was a struct with a `rules` field while `[[section]]` parses
to an ARRAY (so every conditional op silently stayed capturing), and the solver
arm passed the argument INDEX where the proof wanted the argument's NODE.

**B evidence.** `named_sendto_borrows_only_when_zerocopy_is_proved_absent`:
literal flags without MSG_ZEROCOPY → region (released); MSG_ZEROCOPY set →
barrier; dynamic flags → barrier. Proven discriminating: disabling the
conditional path makes the first case a barrier and the test fails. 119/119
reclamation + socket_effects, 18/18 across `escape_free_ownership`,
`ownership_gap_corpus`, `ir_skeleton` and `memory_campaign`.

---

## 0. Why these three

The ownership switch closed the places where the compiler *guessed* at storage.
What it left behind is one place where it still answers `Unknown` (a coll
refinement alias), one place where it is sound but conservative (named `Sendto`),
and two pieces of friction that have already cost attention twice in one session.

Ordered by cost-to-value, and by what a wrong answer would cost: C is free, A is
the only unsound-if-wrong item, B is merely slow.

---

## C. Hygiene (minutes, pure subtraction of noise)

### C1 — untrack the churning `.pyc`

`scripts/__pycache__/gate_selection.cpython-314.pyc` is **tracked**, so every gate
run rewrites it and `git status` is never clean. Untrack it and ignore
`__pycache__/`.

**Gate:** `git status --porcelain` is empty immediately after a gate run, and
`git ls-files scripts/__pycache__` is empty. Both are checked by hand once and
recorded in the commit message; a test would be inspecting git state, which the
suite does not otherwise do.

### C2 — format `src/main.rs` once, alone

The file is broadly unformatted (dozens of `writeln!(out, …)` lines past the line
budget), so any edit to it has to be hand-canonicalised to avoid burying a small
change in ~90 lines of churn. Format it as its own commit with nothing else in it.

**Gate:** `rustfmt --edition 2024 --check src/main.rs` is clean; `brievc --help`
is **byte-identical** before and after (the formatter must not change a string
literal — capture the output first, diff after); `cargo build` clean.

---

## A. Coll refinement aliases — research gate, then one of three outcomes

`type Ints: List<Int>` is neither a primordial nor a declared `coll`, so
`owns_heap_storage` answers `Unknown`: no release, silently. `HirTypeDef.parent`
carries the link, so the tempting patch is "follow the parent". That patch is only
sound if the refinement is ABI-identical to its parent — otherwise it frees
through the wrong layout.

### A0 — probe (no repository change)

Compile three shapes with `brievc build --llvm` in `/scratch` and record:

1. is `type Ints: List<Int> { … }` accepted at all?
2. is `llvm_type(Ints)` identical to `llvm_type(List<Int>)`?
3. what does `brievc memcheck` say about ownership for a value of that type?

### A0 — RESULT (2026-12-11): outcome 3, coll refinements are not expressible

Probed three shapes with `brievc build --llvm` (in `target/probe/`, so stdlib
resolution works):

| Probe | Result |
|---|---|
| `type Ints: List<Int> { }` | `undefined variable 'List'` |
| `coll obj Bag<T> { data: Ptr<T>; }; type Ints: Bag<Int> { }` | `undefined variable 'Bag'` — a coll declared **in the same file** is not a refinement parent either |
| `let xs: Ints = [1, 2];` | `type mismatch: expected Ints, found List<Int>` |

So a refinement parent resolves through a table that does not carry colls, and a
coll literal never has the refinement's type. **The "refinement alias is unowned"
gap is unreachable, not debt.** The recorded concern was hypothetical — which is
exactly what the probe existed to find out.

Deliverable landed: `tests/escape_free_ownership.rs::
a_coll_refinement_cannot_be_declared`, which pins both rejections **and carries a
control** (the same helper compiles a legal coll program), so the test cannot pass
on an unrelated error or a broken harness. The day the language permits coll
refinements, it fails and reopens the ownership question with the evidence in
hand.

### A1 — decision and deliverable

| Outcome | Deliverable |
|---|---|
| **ABI-identical**, refinement declares no slots | `TypeShapes::parent_of`; `owns_heap_storage`/`owned_kind` follow the chain only when the refinement declares no slots; the alias becomes owned and releases through the same scaffold releaser |
| **Refinement can alter storage** | **No** chain-following. Surface it: a diagnostic at the ownership-relevant site, or at minimum a recorded event so it stops being silent |
| **Refinements of colls are rejected** | Close the entry as unreachable, and **pin the rejection** in a test so the day the language permits it, the test fails and the question reopens |

### A invariants

1. **If inherited**: a coll refinement owns storage and releases through the
   scaffold's single generic releaser. → `a_coll_refinement_inherits_ownership`
2. **Never assume ABI identity from the name alone**: a refinement that declares
   its own slots is not treated as its parent. →
   `a_refinement_with_slots_is_not_assumed_identical`
3. **If rejected**: the rejection is a pinned promise, not an accident. →
   `coll_refinement_is_rejected`
4. **The corpus verdict does not move**: zero gaps, zero new releases outside the
   intended case. → `no_ownership_gap_across_the_corpus` + the 19 IR pins

Each of these is landed **with the experiment that makes it fail**, recorded in
the commit message — the discipline the last leg learned the hard way.

---

## B. Named `Sendto` conditional borrowing

The MSG_ZEROCOPY rule is keyed by number (`number`, `argument`, `absent_mask`), so
`SysCall#("SendTo", …)` stays capturing — sound, but a missed release. The
walk-site decision that fixed the plain case cannot reach it: the mask proof lives
in the constant lattice inside the solver.

- `Constraint::BorrowingSyscall` gains an optional mask rule
  `(argument, absent_mask)`; the walker attaches it when the op carries one in
  config; the solver evaluates it against the constants — keeping the
  name-keyed, target-neutral property that made the plain case work.
- The numeric `conditional_borrowing` path is untouched.

### B invariants

1. A named `Sendto` whose flags provably lack MSG_ZEROCOPY is released. →
   `named_sendto_without_zerocopy_is_released`
2. A named `Sendto` with dynamic or mask-carrying flags stays capturing —
   ignorance never licenses reclamation. → `named_sendto_with_dynamic_flags_retains`
3. The numeric conditional rule is unchanged. → the existing
   `borrowing_requires_complete_copying_flags` and
   `call_graph_proves_copying_sends_but_not_retained_or_dynamic_sends`

---

## Verification (per stage)

Targeted suites (`owned_storage`, `coll_storage`, `type_shapes`,
`escape_free_ownership`, `ownership_gap_corpus`, `ir_skeleton`,
`memory_campaign`) plus the full library suite; `bash scripts/gate.sh quick
--timeout-seconds 3200` for each stage that changes code; `praetor validate
--warn --target <changed dir>`; `rustfmt --edition 2024 --check` on changed files.
Commit per stage, land with `git fetch` + `git push origin HEAD:main`.

## Risks

| Risk | Mitigation |
|---|---|
| A's parent-following is unsound | A0 comes first; outcome 2 ships a diagnostic instead of a fix, and that is a success |
| A's probe finds refinements unusable | A3 closes the entry with a pinned rejection rather than carrying phantom debt |
| B changes the constraint schema in both lanes | the schema is shared; the HIR/AST parity tests are the tripwire |
| C2's formatting changes behaviour | `brievc --help` diffed byte-for-byte before and after |
| A test is written that cannot fail | every new test lands with its disproof experiment in the commit message |

## Out of scope

Borrowed views (Wave 2), `String`-as-`coll`, per-coll destroy ops — each has its
own retirement gate in an earlier plan.
