# Syscall borrowing by op name — and the remaining queue

**Date:** 2026-12-11
**Predecessor:** `.opencode/plans/2026-12-11-type-facts-next-leg.md` (Steps 0–1 landed;
`a030c870a`, `7168d5a84`, `1ec2edc4f`).
**Status:** Steps 1a, 1b and 2 LANDED (`987c93fdb`, `544f35786`). Steps 3–5 are
the remaining queue. The region investigation is retired — the measurement passed
without touching emission.

**Gate (final tree, `2256e4043`):** `gate.sh quick` PASS —
`target/gate-results/20261211T183552Z-445614138e90/manifest.json` (library suite plus
all 21 focused integration suites, including `ir_skeleton`'s 19 pins,
`escape_free_ownership`, `memory_campaign` and `storage_class_reflection`; zero
fail manifests). The one red step seen earlier in the day was the watchdog print
stub's shared /tmp path, fixed in `2ce08ffff`.

**Revision note:** the first draft said "add `257`", then "re-key the table". Both
were wrong about where the work is. The name is dropped *before* the constraint is
built, and the table exists twice. Steps 1a/1b below are the researched shape.

---

## 1. The finding that reorganises this leg

The reclamation analysis decides whether a syscall retains its buffer arguments by
looking up the syscall **number** in `config/memory-effects.toml`:

```rust
// src/hir/reclamation/graph.rs:274-286 (mirrored in analysis/reclamation.rs:442)
let numbers = &self.constants[number];      // constant-set of the FIRST argument
let borrowed = !self.inexact_constants.contains(&number)
    && !numbers.is_empty()
    && numbers.iter().all(|n| self.syscall_borrows(*n, args));
```

`constants[number]` is non-empty only when the first argument is an **integer
constant**. The op-name form — `SysCall#("Read", fd, buf, 4096)`, the portable
spelling that `config/syscall-table.toml` exists to support and that stdlib uses
everywhere — produces an **empty** constant set, so `borrowed` is `false` and
**every buffer passed to a named syscall is treated as retained.**

Consequences, both now explained by one cause:

| Symptom | Cause |
|---|---|
| `reclamation_bounded` leaks 5060 pages / ~5034 calls (the 4 KiB `Alloc#(4096)` in `rss_pages`) | `SysCall#("Read", fd, buf, 4096)` is unclassified → `buf` "escapes" → its `Alloc#` is given the `Malloc` strategy (escaping values are never arena/alloca) → nothing reclaims it per call |
| `to_c_string`'s 17-byte buffer never released | `SysCall#("Openat", …, path, …)` unclassified → `path` "escapes" → no release scheduled |

The existing tests only exercise the **numeric** form (`SysCall#(318, buffer, 16,
flags)` in `socket_effects.rs:196`), which is why the table looked correct: the
escape hatch is classified and the portable surface is not.

**Therefore the region-frame investigation is *not* the next step.** The region
allocator was already exonerated (`__briev_region_finish` → `region_leave`); the
buffer simply never entered a reclaimable strategy. Fix the classification, then
re-measure before touching emission (Rule 20: measure before you build).

### Two secondary facts the same look established

- **`config/memory-effects.toml` has only `[linux_x86_64]`** and is keyed by raw
  numbers. On aarch64/riscv64 nothing is classified (conservative, safe, leaky),
  and the numbers duplicate `config/syscall-table.toml` — the duplication the
  syscall wave (`8aa27cfb6`) removed from the backend.
- Borrow-only-ness is a property of the **operation**, not of the number
  (`read` is 0 on x86-64 and 63 on aarch64). Keying by op name removes both the
  duplication and the per-arch gap at once.

---

## 2. What earlier plans still own (so this leg does not duplicate or drop work)

| Plan | Status | What remains |
|---|---|---|
| `2026-12-10-type-facts-storage-class.md` | S1, S2, S2b, S5 landed; Stack A merged | **Stage 3** (`owned_storage` switch, `owned_kind` first), **Stage 4** (layout-arithmetic ratchet, ceiling measured post-queue) |
| `2026-12-11-type-facts-next-leg.md` | Steps 0–1 landed | Step 4 Stack B (#230 → #229 → #233/#234), Step 5 `StringData#` projection |
| `2026-12-09-hardware-closure-and-allocation.md` | W1, W2, W4, W5, W6 done | **W3** (allocation lifting): retired-in-writing pending its C3 measurement — unchanged, nothing here blocks it |
| `2026-12-10-w3-escape-hatch-veto.md` | Complete (invariant 2 finished) | nothing |
| `2026-12-09-endprogram-fix-and-syntax.md`, `…-syscall-table-config.md` | landed | nothing |
| `BUGS.md` | 12 open entries | the two from today (this plan's subject); the rest predate the arc |

---

## 3. Steps

### Step 1a — one shared syscall-effect table (behaviour-neutral) — DONE `987c93fdb`

*Research finding (PLAN, 2026-12-11): the table, its loader, and `syscall_borrows`
exist **twice**, verbatim.*

| | AST lane | HIR lane |
|---|---|---|
| `struct Effects` / `Conditional` | `socket_effects.rs:8-44` | `hir/reclamation/graph.rs:677-691` |
| `fn effects()` (hardcodes `config["linux_x86_64"]`) | `socket_effects.rs:49` | `hir/reclamation/graph.rs:693` |
| `syscall_borrows` | `socket_effects.rs:69` | `hir/reclamation/graph.rs:606` |

The `Constraint` enum itself is **shared** (`analysis/reclamation.rs:105`; the HIR
graph imports it at `graph.rs:7`), so only the table is duplicated — and adding
`borrowing_ops` to two loaders by hand is exactly the drift trap that bit the
`walk.rs` reflection lists twice. Dedupe first, then extend once.

- Move `Effects`/`Conditional`/`effects()`/`syscall_borrows` body into one
  `pub(crate)` free function that takes the constant/inexact sets explicitly
  (`&impl Index<Node, Output = BTreeSet<i64>>`, `&BTreeSet<Node>`), so both graph
  types delegate without a trait.
- HIR `syscall_borrows` becomes a one-line delegation; delete the HIR loader.
- Acceptance: **behaviour-neutral** — 19 pins byte-identical, the reclamation lib
  suites and `hir_reclamation_parity` unchanged, `git diff --stat` touching only
  these two files. Land on its own; it is mechanical and low risk.

### Step 1b — classify borrowing by op name (the fix for both leaks) — DONE `544f35786`

*Research finding: `resolve_syscall_number` is backend-only
(`backend/llvm/intrinsics.rs:3044`), and the analysis walkers receive only
`&[Node]` (`intrinsic_or_unknown` at `walk.rs:1625`, `hir/.../walk.rs:1694`), so the
op-name literal is already lost by the time `Constraint::Syscall` is pushed
(`walk.rs:1672`, `hir/.../walk.rs:1731`). Do **not** give the analysis a
name→number map: that map is per-arch and would recreate the duplication the
syscall-wave removed. Decide the predicate where the literal still exists.*

- `config/memory-effects.toml`: a new **target-neutral top-level** section, following
  the existing `[write_sinks]` precedent:
  `borrowing_ops = ["Read", "Write", "Open", "Openat", "Close", "Fstat", ...]`,
  derived from the current x86-64 numeric list via `config/syscall-table.toml`.
  The numeric `synchronous_borrowing` list stays as the disclosed escape hatch.
- New constraint arm `Constraint::BorrowingSyscall(Vec<Node>)` meaning "these
  arguments are borrowed and nothing escapes" — no number, no name, so it is
  arch-independent by construction.
- Walker (both lanes), in the `Expr::Call` arm **before** converting arguments:
  when the callee is `SysCall#` and `args[0]` is a string literal listed in
  `borrowing_ops`, convert `args[1..]`, push `BorrowingSyscall(values)`, and return
  `graph.unknown_value()` (identical to what `intrinsic_or_unknown` returns). Every
  other case falls through to today's numeric path unchanged.
- Solver/graph impls (both lanes): `BorrowingSyscall(_) => false` — nothing
  escapes, mirroring the `borrowed` early return in `Syscall`.
- **Deferred, recorded:** op-name `Sendto` keeps the conditional mask rule only in
  numeric form; the named form stays *capturing* (conservative). Reclaiming it needs
  the conditional rule to be name-keyed too — a later step, not a blocker.

**Gate:** `named_borrowing_syscall_does_not_escape_its_buffer`,
`named_unlisted_syscall_retains_its_buffer` (ignorance must never license
reclamation), `named_and_numeric_syscall_agree` (both lanes, same verdict),
`borrowing_op_names_resolve_in_the_syscall_table` (config hygiene, floor = the
set's size, so an empty list fails), plus `escape_free_ownership`,
`hir_reclamation_parity`, `publish_reclamation`, `reclamation_runtime`, and
`gate.sh quick --timeout-seconds 3200`.

### Step 2 — re-measure, then decide about the region — DONE (passed first try)

Run `reclamation_bounded` and the temporary before/after RSS print (reverted
afterwards, per §5.2 of the predecessor plan).

- **If it passes**: the leak was the classification; record the before/after
  numbers in `BUGS.md` and close it. No region change.
- **If it still fails**: the buffer is now non-escaping but its strategy/release is
  still wrong; continue with the region-frame investigation (era bisect over
  `5a1dba240`, `3928a0ac8`, `25fa50c09`), and only then touch emission.

### Step 3 — Stage 3: the `owned_storage` switch

`owned_kind(ty, shapes)` first (primordial `String` → `Str`, heap `coll` →
`Coll`), then the 7 helper signatures + `Pass`/`TailFactCtx` + ~20 call sites.
Acceptance unchanged: **19 `.ir.skeleton` pins byte-identical**, tier1 goldens,
`memory_campaign`, reclamation suites.

### Step 4 — Stack B and the projection

#230 → #229 → #233/#234 (a chain: #229 imports `builder_free`/`into_string` that
#230 introduces), then `StringData#` — a pointer-returning projection, not a
struct view (`ReturnKind::Exact` makes the pointer cheap; the struct form is
unproven).

### Step 5 — Stage 4: the ratchet

Classify the layout-arithmetic census **after** Stack B, then
`config/layout-arithmetic.toml` with a total ceiling, whole-file exemptions with
reasons, a stale-record check, and a non-zero floor.

---

## 4. Invariants

1. **A named syscall is classified exactly like its numeric form.** For every op in
   the borrowing list, `SysCall#("Op", buf, …)` and `SysCall#(N, buf, …)` produce
   the same escape verdict. → `named_and_numeric_syscall_agree`
2. **An unclassified name stays capturing.** An op absent from the table must not
   be assumed borrowing. → `unknown_named_syscall_retains`
3. **Numeric escape-hatch behaviour is unchanged.** The x86-64 numeric verdicts are
   identical to today's. → `numeric_syscall_classification_unchanged`
4. **Borrow-only-ness is arch-independent.** The same op name yields the same
   verdict on every target (no per-arch table needed). →
   `borrowing_classification_has_no_per_arch_copy` (a config assertion: no
   `[<arch>]` borrowing rows beyond the numeric escape hatch)
5. **The tail-scope fixture is bounded.** → `repeated_scopes_preserve_bounded_tail_execution`
6. **The switch changes no emission.** → `ir_skeleton_sweep` (19 pins)
7. **No name-based ownership check outside the primordial table.** →
   `no_name_based_ownership_checks`
8. **One syscall-effect table.** Neither lane may carry its own loader after 1a.
   → `single_syscall_effect_table` (assert both lanes resolve a sentinel number and
   a sentinel op identically, so a re-divergence fails)

## 5. Verification

Per `2026-12-11-type-facts-next-leg.md` §5 — including §5.0: **inspect the linked
binary**, not only the `.ll`, for any claim about what runs (`nm`, `objdump`) —
and §5.2: temporary prints are reverted and `git diff`-verified, config changes
are behaviour changes with their own gate, and dead hypotheses are recorded as
exonerations.

`gate.sh quick --timeout-seconds 3200`, the conformance complement, commit per
step, land with `git fetch` + `git push origin HEAD:main`.

## 6. Risks

| Risk | Mitigation |
|---|---|
| Re-keying the table changes escape verdicts across stdlib | keep the numeric path intact (invariant 3); gate on the reclamation suites + tier1 corpus |
| Only one lane is updated | 1a removes the duplication instead of guarding it; 1b adds one arm to each of two impls, and the parity assert remains the tripwire |
| The op-name list is transcribed by guesswork | derive it from the existing x86-64 numbers via `config/syscall-table.toml`, and assert every listed name resolves there |
| Step 2 is skipped and the region gets blamed again | Step 2 is a measurement gate, not a suggestion; the 20 MB was already mis-attributed twice |
| Stage 3 drifts on `kind_of` | `owned_kind` first; the 19-pin gate stops the switch on any movement |

## 7. Out of scope

Borrowed views (Wave 2), composition depth, `String`-as-`coll`, the
allocation-lifting pass — all as retired-in-writing or retirement-gated in their
own plans.
