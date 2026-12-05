# 2026-12-05 — Nested-enum experiments: rejected, and why

Three branches attempted to make a **nested enum payload** (an enum variant whose
payload is itself an enum containing a next-state handle) work through the LLVM
backend. All three failed their own acceptance bound and were self-declared
non-mergeable by their author. They are recorded here so the knowledge survives
the branch deletion.

Common goal: make a state-machine-shaped enum (FSM `next` handles) lower without
either an extra allocation or a divergent value.

## B3 attempt 1 — `experiment/nested-sret` (2ed66530c, 2026-10-22 era)

*Attempt nested payload slot + returned-local sret passthrough.*

- Files: `src/analysis/enum_repr.rs` (+50), `src/backend/llvm/emit_expr.rs` (+23),
  `src/backend/llvm/emit_toplevel.rs` (+41).
- Result: **BOUND=5 output correct, BOUND=50M segfault.** Divergence only appears
  once the loop runs long enough to reuse the slot.
- Author's verdict: *"preserved as a negative experiment, not the production slice."*

Failure mode: the nested payload slot aliases lifetime with the sret storage, so a
long-running loop overwrites a still-live handle.

## B3 attempt 2 — `experiment/nested-b3-hoist` (2805db650)

*Nested layout over hoisted sret.*

- Files: `src/analysis/enum_layout.rs` (+18), `src/analysis/enum_repr.rs` (+32),
  `src/backend/llvm/emit_expr.rs` (+84), `src/backend/llvm/mod.rs` (+6).
- Result: **BOUND<=2 matches; BOUND>=3 FSM state diverges.** The nested
  next-state handle points into the hoisted sret slot that the next `tcp_step`
  overwrites.
- Author's verdict: *"Preserved as a negative result; not mergeable."*

Failure mode: identical root cause to attempt 1 — the hoist moves the slot out of
the loop's ownership, so the next iteration's sret write clobbers the handle the
previous iteration stored.

## B3 attempt 3 — `experiment/nested-enum-b3` (9a922d045)

*Nested inline layout and candidate-caller sret passthrough.*

- Files: `src/analysis/enum_layout.rs` (+18), `src/analysis/enum_repr.rs` (+37),
  `src/backend/llvm/emit_expr.rs` (+84), `src/backend/llvm/mod.rs` (+6).
- Result: **BOUND=5 correct and FSM 0 `malloc16`** (the allocation win was real),
  but **BOUND=1M+ `fsm_run_loop` stack-overflows** because the sret allocas
  disable tail-call optimization, so the loop is no longer a loop.
- Author's verdict: *"Preserve as negative experiment; do not merge."*

Failure mode: the only shape that removed the allocation also removed the tail
call, which is the whole point of the loop lowering.

## The lesson

All three variants traded one property for another:

| Attempt | Allocation win | Correctness/optimization loss |
|---|---|---|
| nested-sret | yes | slot aliases sret (segfault at BOUND=50M) |
| nested-b3-hoist | yes | hoisted slot clobbered by next iteration |
| nested-enum-b3 | yes (0 malloc16) | sret allocas kill tail-call optimization → stack overflow |

The correct resolution is not a fourth variation of these three. Per AGENTS.md
Golden Rule 2 (maximum efficient default) the *default* lowering must handle this
shape via a proof, not via a chosen representation: the enum payload's lifetime
has to be **proven** to end before the sret slot is reused (or the payload has to
be region-owned, which the 2026-12 reclamation work now provides). Re-attempting
this needs the reclamation region machinery as a predicate, not a new layout.

Nothing from these branches is on main; `git cherry` confirms all three commits are
`+` (not upstream) and none of their tests exist.

Action: delete the three branches. If the nested-enum shape becomes a priority,
start from the reclamation region model rather than from these diffs.
