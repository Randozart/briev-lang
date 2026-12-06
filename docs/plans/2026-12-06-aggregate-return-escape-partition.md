# 2026-12-06 — Aggregate-return escape partitioning (publisher entry exports + implicit-receiver modeling)

**Status:** partially implemented on `fix/aggregate-escape-partition` (cut
from `codebender` @ `c7af607b9`): implicit-receiver modeling, publisher entry
exports, global pointer-store exports, call-image escape exclusion, and the
HIR `global()` parity seed landed and are measured (TUI ~190 → ~149 KB/turn).
The per-site allocation partition that closes the remaining ~149 KB/turn is
specified in **Residual** below and is the follow-up.
**Issues:** https://github.com/Randozart/briev-lang/issues/223,
https://github.com/Randozart/briev-lang/issues/221.
**Downstream:** odecode/codebender#65 (TUI residual ~50 KB/turn).

## Problem

The codebender TUI reached ~50 KB/turn (this machine: ~190 KB/turn on the
frozen fixture) after #221/#222/#223 and the iterative JSON parser. The
residual is **transient storage allocated under escape barriers** — callables
that store a value into an incoming/global receiver suspend the caller's
region (`__briev_region_suspend`), so everything below them is plain `malloc`
with no owner. The all-or-nothing proof cannot express "free the parts that do
not escape, transfer/keep the parts that do".

## Profiling (first, per the brief)

Valgrind on the scripted TUI path (pty probe, `--leak-check=full`,
definite+indirect), 2-turn vs 8-turn logs, diffed per turn:

| site (allocation stack) | per-turn |
|---|---:|
| `briev_bits_to_str` ← `builder_string` (std `to_string`) | ~99 KB |
| `req_msg_obj` (message object strings) | ~48 KB |
| `tui_window` (render lines) | ~4.5 KB |
| `briev_bits_to_str` ← `briev_str_substr` | ~3.5 KB |
| `read_lines` / `read_whole` (`std/os/fs.bv`) | ~5 KB |
| JSON parse (`json_parse*`) | ~0.7 KB |

IR inspection of the integrated pin shows the literals: 183 `BARRIER`
functions, including the whole turn path (`stream_step`, `stream_call_open`,
`messages_to_openai_json_at`, `sse_*`, `tui_*`). Every transfer-region result
under a barrier transfers to a null parent and is dropped (leaked); every
transient below a barrier is plain malloc.

Two root causes, both classification-evidence gaps rather than missing
runtime machinery:

1. **Implicit-receiver member defns were unclassified.** `defn set_event(v) {
   event = v; }` is spelled with a bare field identifier; the reclamation
   walks registered a shadow entry (`None`) and every `p.set_event(…)` hit the
   unresolved-method path: capture + `unsupported`. `unsupported` propagates
   through every caller's closure, so the entire TUI turn path was barred. On
   codebender: ~2,000 unresolved method calls, ~40 owners barred by this cause
   alone.
2. **Publisher stores suspended their whole call subtree.** A callable that
   stores a value into an incoming receiver is a barrier; its caller's frame
   cannot own *anything* while it runs, and values already adopted by the
   caller's frame are not unlinked, so the stored storage must stay untracked
   (leaked) for the lifetime of the receiver.

## Fix

**Implicit-receiver modeling (both walks).** A member defn without an explicit
owner-typed receiver is registered as a synthetic callable whose `params[0]`
is the receiver (`self`); the body's bare field identifiers resolve through
that receiver — a bare read is a `FieldLoad`, a bare store a `FieldStore` on
the receiver, and the publication analysis sees the store exactly like the
explicit spelling `p.event = v`. The shadowing guarantee is preserved: the
synthetic always wins over a same-named free function.

**Publisher entry exports (escape partitioning).** `ReclamationPlan` carries
`publish_exports: publisher -> parameter indices` — the parameters whose values
are stored into an incoming receiver. The backend emits
`__briev_region_export(ptr %param)` at such a publisher's entry, which unlinks
the value's region record from every frame (freeing only the record; the value
lives on, owned by the receiver). The publisher is then no longer a suspend
barrier. A store of a *computed* value (`request = a + b`) cannot be covered
by an entry export, so that publisher keeps the barrier treatment;
`publish_uncovered` records this. Scalar stores (Int/Bool/Float/Char/Bit
protocols) own nothing and need no export.

**Global pointer stores.** A `store ptr %v, ptr @global` inside a scoped
function emits an export for `%v`: module-global storage outlives every frame.
(i64 stores are skipped — hot stdlib counters are integers; handles reaching
globals through setters are covered by the publisher export.)

**Call images do not bar their owners.** Every non-scalar callable carries a
synthesized *image* allocation (`register_result`) modelling caller-side
materialization. Storing a call result in a global made the images of the
whole call chain reachable, so producers were escape barriers even when no
real allocation of theirs survived the frame. The escape proof now skips
image nodes; a producer with any real global-reaching allocation is still
barred. This demotes the recursive folds (e.g. `messages_to_openai_json_at`)
whose only "escaping" node was the image, so their transients adopt into the
enclosing region instead of staying plain `malloc`.

**HIR `global()` external-storage seed (parity fix).** The AST walk seeds a
module global's memory with a self-edge (`external_storage`); the HIR walk
did not. With the implicit-receiver modeling, a grower that projects through
a global reached via a parameter (`ledger.items <- e`) was invisible to the
HIR escape proof, so the HIR classified it as a region while the AST barred
it — the `debug_assert_eq!(h, ast)` parity gate caught it
(`test_foreach_over_pooled_member_list`). The HIR `Graph::global` now seeds
the same self-edge (via a shared `external_storage` helper also used by
`seed_incoming_storage`).

Soundness: a value stored into global/incoming memory is unlinked from every
frame at the store's owner; allocations that survive through an incoming
parameter still refuse the caller's region (the existing incoming-retention
clause), so the refusal cascades up the call chain and no frame frees storage
a receiver retains. Escape barriers (owners of real allocations reachable from
globals) are unchanged. An entry export is exact only for values whose
storage is the exported block itself: a call site passing a value that reaches
nested allocations (a box/list handle) blocks the demotion
(`check_export_exactness`), so the receiver can never keep a handle whose
nested records a frame would free.

## Evidence

Scripted TUI probe (`mem_tui.py`, 40 turns, frozen 60-body fixture, child
capped at `RLIMIT_AS` 1.5 GB, interleaved within one session, 2 runs each):

| build | idle | after 40 turns | delta/turn |
|---|---:|---:|---:|
| pinned `c7af607b9` | 2808/2868 KB | 10432/10492 KB | **~190 KB** |
| this fix | 2860/2828 KB | 8820/8788 KB | **~149 KB** |

Barriers in the emitted IR: **183 → 112**. Valgrind on the scripted TUI:
0 invalid frees/reads; definite+indirect lost 520,475/178,781 (2 turns) and
1,477,302/229,377 (8 turns) → 420,977/178,781 and 1,081,209/229,377. The
`req_msg_obj` per-message-object site (~48 KB/turn) is gone; the remaining
per-turn site is `builder_string`/`to_string` (~99 KB/turn).

`/tmp/opencode/repro223.bv` stays flat (1.7–2.0 MB at N=100 k and N=1 M for
alloc/concat/json). `/tmp/opencode/agg_ret.bv` (aggregate returns):
the `fold` case completes at N=200,000 (the pin segfaults at N≥100,000 —
the barrier blocked tail-call elimination); valgrind 339 B definitely
lost in 13 blocks (process-lifetime `arg()` copies), 0 B indirect.

### Residual

The remaining ~149 KB/turn is dominated by `to_string` results (~99 KB/turn)
that transfer to a **null parent**: `stream_step`/`turn_next`/`read_step`
stay publishers barred by i64 aggregate-handle stores into `%State` — an
entry export cannot unlink nested records, so `check_export_exactness`
blocks their demotion. Closing it needs **per-site allocation
partitioning**: allocation sites whose value reaches a returned aggregate /
incoming / loop-carried storage are permanently untracked (plain `malloc`),
so the enclosing per-turn/per-iteration region can own everything else and
free it at leave. The sound derivation: for each allocation site, compute
its reachability to escape roots in the owner's own root; mark the IR
allocation call (`; briev.untracked_alloc`-style emitter marker consumed by
`reclamation::lower`), so the site never adopts. This must compose with
transfer-returning iteration regions for the recursive folds (their
loop-carried builder buffers are the canonical escaping site).

## Tests

- `analysis::reclamation::tests::implicit_receiver_member_call_is_classified`
- `analysis::reclamation::tests::an_implicit_receiver_store_into_a_local_is_not_a_barrier`
- `analysis::reclamation::tests::a_publisher_storing_a_parameter_exports_it_instead_of_barriering`
- `analysis::reclamation::tests::a_publisher_storing_a_computed_value_stays_a_barrier`
- `analysis::reclamation::tests::a_publisher_storing_a_scalar_parameter_is_not_a_barrier`
- `analysis::reclamation::tests::a_call_image_escape_does_not_bar_its_owner`
- `hir::reclamation::tests::registration_matches_ast_for_implicit_receiver_methods`
- `hir::reclamation::tests::plan_matches_ast_for_implicit_receiver_methods`
- `hir::reclamation::tests::plan_matches_ast_for_publisher_exports`
- `hir::reclamation::tests::plan_matches_ast_for_call_images`
- `hir::reclamation::tests::plan_matches_ast_for_growing_implicit_member`
- `hir::reclamation::tests::constraint_parity_for_implicit_receiver_methods`
- `backend::llvm::reclamation::tests::a_publisher_export_unlinks_its_parameter_at_entry`
- `backend::llvm::reclamation::tests::an_integer_parameter_export_converts_before_unlinking`
- `backend::llvm::reclamation::tests::a_module_global_pointer_store_exports_the_value_first`
- `backend::llvm::reclamation::tests::parameter_registers_handle_multiline_aggregate_signatures`

## Docs

- `docs/architecture/llvm-memory-management.md` — publisher export amendment.
- `BUGS.md` — entry with the residual.
