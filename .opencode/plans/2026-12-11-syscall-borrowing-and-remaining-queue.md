# Syscall borrowing by op name — and the remaining queue

**Date:** 2026-12-11
**Predecessor:** `.opencode/plans/2026-12-11-type-facts-next-leg.md` (Steps 0–1 landed;
`a030c870a`, `7168d5a84`, `1ec2edc4f`).
**Status:** plan. No code changed.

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

### Step 1 — classify borrowing by op name (the fix for both leaks)

- `config/memory-effects.toml`: replace the numeric `synchronous_borrowing` list
  with an **op-name** list (`"Read"`, `"Write"`, `"Open"`, `"Openat"`, `"Close"`,
  `"Fstat"`, `"Poll"`, `"Lseek"`, `"Getrandom"`, `"Recvfrom"`, …), derived from the
  existing x86-64 list by number → name via `config/syscall-table.toml`.
  `conditional_borrowing` becomes `op = "Sendto"` with the same `argument` /
  `absent_mask` fields.
- Keep a `[linux_x86_64]` numeric list as the **disclosed escape hatch** for
  `SysCall#(N, …)`, so numeric calls behave exactly as today.
- `src/analysis/reclamation/socket_effects.rs`: load both shapes; `syscall_borrows`
  gains an op-name entry point. The callers (`analysis/reclamation.rs:442`,
  `hir/reclamation/graph.rs:279`) consult the **op name first** when the first
  argument is a quoted constant, and fall back to the constant-set path for a
  numeric argument. No behaviour change for numeric calls.
- **Both lanes**, or the drift assert fires (the HIR/AST reclamation parity gate —
  the same trap as the `walk.rs` list edit).

**Implementation detail discovered before coding (2026-12-11):** the constraint
does **not** carry the op name today —

```rust
// src/analysis/reclamation.rs:105
Syscall(Node, Vec<Node>),        // (number-node, args) -- no name

// src/analysis/reclamation/walk.rs:1672
.push(Constraint::Syscall(*number, args[1..].to_vec()));
```

so Step 1 is a **schema change in both reclamation lanes**, not only a config
change: `Constraint::Syscall` gains `op: Option<String>`, and its construction and
every match site follow (`analysis/reclamation.rs:105,331,396,954,1366`,
`hir/reclamation/graph.rs:279,606`, `analysis/reclamation/solver_tests.rs:95`, the
HIR walker, plus two test fixtures that build the constraint directly). Estimated
~40 lines of mechanical churn across the two lanes before the config work starts.
Both lanes must move in one commit or the HIR/AST parity assert fires.

**Gate:** new test `named_syscall_borrows_its_buffers` (a `SysCall#("Read", …)`
buffer must not be marked escaping — assert via `memcheck` or the reclamation
plan, not by eyeballing IR); existing `escape_free_ownership`,
`hir_reclamation_parity`, `publish_reclamation`, `reclamation_runtime`, plus
`gate.sh quick`.

### Step 2 — re-measure, then decide about the region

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
| Only one lane is updated | the HIR/AST parity assert is the tripwire; update both files in the same commit |
| The op-name list is transcribed by guesswork | derive it from the existing x86-64 numbers via `config/syscall-table.toml`, and assert every listed name resolves there |
| Step 2 is skipped and the region gets blamed again | Step 2 is a measurement gate, not a suggestion; the 20 MB was already mis-attributed twice |
| Stage 3 drifts on `kind_of` | `owned_kind` first; the 19-pin gate stops the switch on any movement |

## 7. Out of scope

Borrowed views (Wave 2), composition depth, `String`-as-`coll`, the
allocation-lifting pass — all as retired-in-writing or retirement-gated in their
own plans.
