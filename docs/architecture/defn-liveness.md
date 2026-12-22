# Defn Liveness Emission

**2026-09-13.** The compiler emits only definitions transitively reachable
from live code. Dead-code elimination is a compiler decision, never
delegated to LTO.

## The contract

**Imports grant capability; liveness gates emission cost.** Importing a
stdlib module makes its types and functions *available* — it does not put
them in the binary. A definition is emitted iff it is reachable from the
roots below. There is no flag to win and no flag needed: this is the
default on every target, hosted included. A function nobody can reach is
dead code — the compiler is right to eliminate it (observability-as-liveness
pillar, applied to functions instead of values).

## Roots

| Root | Why it is always emitted |
|---|---|
| Reactive `node`/`txn` (incl. obj/cell members) | the reactor fires these by name |
| Synthesized init / top-level statements | emitted directly into the init path |
| `#export` items | ABI surface |
| ISR handlers | vector tables reference the symbols |
| `asm<…>` functions | top-level observable asm |
| Type/obj behavioral members — **usage-triggered**: rooted when live code CONSTRUCTS the type (`HashMap { … }`, `spawn Enemy(…)`, ctor call) | prelude collection implementations must not leak into programs that construct nothing |
| spawn targets (`spawn Enemy(...)` etc.) | fn-pointer tables |
| cast/proto binding functions (named in `proto`/type metadata) | the casting graph calls them at emission |
| every callee of top-level statements | their bodies join the closure from birth |
| any defn, when live code uses `::` reflection | reflection reaches members by name |
| compiler-generated `__reset_*` lifecycle txns | the DOM shim fires them by name (`_txn('__reset_' + inst)`), never from a Briev call edge |
| **view-surface external roots** (webstack only) — `b-trigger` handler txns (top-level and `b-each` item triggers) + the sole-writer txn of each `b-bind:value` field | the DOM shim resolves them against the wasm export table; with no Briev call edge they are invisible to the call-graph closure. Supplied via `DefnLiveness::build_with_roots` — the webstack path in `compile.rs` computes them (`pipeline::view_external_roots`) from the parsed bindings + `resolve_bind_routes`. Only `b-bind` fields qualify — a display-only field (`b-text`/`b-when`/`b-class`) never fires its writer, so rooting every sole writer would mute the unfired-txn warning. |

## Checked reachability

HIR supplies the default emission set. The AST pass remains a separate
control. Each uses its own shared expression visitor to seed global
initializer calls, including method syntax and construction. The worklist
examines callable bodies and contracts for explicit calls and implied
helpers. A guard may be the only use of a definition. Pattern endpoints,
struct specifications, plugin receivers and both operands of `within` can
also contain expressions.

Debug builds and `BRIEV_HIR_AUDIT=1` check indexed direct and method call
targets and named spawn targets with a separate postorder walk. For
callable bodies it also checks indexed helpers from the shared intrinsic
table. Removing a live helper tests the walk. An omission in the table
itself still requires an independent emission check. Explicit target
coverage includes initializer trees
even when an omitted seed would hide them from the worklist. Shadowed
callable bodies follow the same index as emission. Keeping everything
already satisfies reachability. Export checks also run in release builds.
The audit does not independently reconstruct every implicit helper edge.
See the [Batch 15 controls](../plans/2026-12-22-203100-batch-fifteen.md).

**Without the view-surface roots** a `b-trigger`-bound txn is dropped: the
compiled button resolves a missing wasm export and the click throws at
runtime (BUGS.md 2026-10-06 view-handler drop). `build` = `build_with_roots`
with an empty set — native programs get the same verdict as before.

## Native observability roots

The Roots table above is FFI-centric: `#export` items, `asm<…>` functions, and
reactive `node`/`txn` are observable because the host or the ABI consumes them
by name. But a value can be live through a **native sink** — a compiler-emitted
artifact the host reads directly, without a per-observation function call. These
are the observability roots that the FFI-centric framing misses:

| Native root | Why it is observable without an FFI call |
|---|---|
| `vol let` / `vol` state-field & Ptr stores | emit `store volatile` / `load volatile` (MMIO semantics); the volatile memory location IS the anchor — the optimizer cannot cache or eliminate it. Host-readable state slot or hardware register. |
| Webstack state-slot writes | every state-field write emits a flush record into `@__web_flush_buf`; `__web_boot` emits the initial flush; the host's binding table (`state_layout` → `bindingTable`) maps handles to state offsets and reads slots directly from linear memory. No FFI per observation. |
| Reactive node-firing | the reactor IS the observable scheduler; a fired node is an observable event. A program is live while the reactor can still fire a node (not yet at equilibrium). |
| `hold G { reside; }` | declares open-ended residency; the *absence of termination* is the observable. The program never reaches equilibrium. |
| `endprogram code` | `briev_syscall(231, code)` — technically an FFI (specialized syscall), but it is the terminating observable: the host reads the exit code. |

These native roots are what the P3 wasm32 cross-backend parity gate anchors on:
the parity observable is a **native sink value** (a state-slot value read via the
binding table, or a `vol`-anchored value), not "the DOM shim" and not
"`endprogram` is required." See `docs/plans/2026-11-15-verification-next-steps.md`
§"P3 harness root cause".

## The intrinsic→helper table

Intrinsic lowerings may emit calls to pure-Briev helper defns
(`Print#` → `__print_int` → `write_all` → `int_to_str`; foreach over
String → `briev_str_next_char`; `==` on strings → `briev_str_eq`; …).
That mapping lives in exactly one place:
`src/analysis/defn_liveness.rs :: intrinsic_helpers()`. Adding a row is a
data change, never a pass change.

**Safety net (emission-derived fixpoint since 2026-10-17, plan
`2026-10-17-liveness-emission-fixpoint.md`):** after emission the backend
scans the IR for calls to program defns that were not marked live. On a
hit it derives the missing roots instead of demanding a table row: the
missed names are re-rooted with their liveness closure
(`DefnLiveness::build_with_roots`), unioned into the live set, and the
module re-emitted (pre-round warnings restored — a discarded round leaves
no trace). Termination is structural: missed ⊆ defn_params, missed ∩ live
= ∅, so each round's extra set strictly grows; 16 rounds is the
far-above-practical ceiling (real chains take 1–3) and a breach panics
with the chain for reporting. The scan stays the ground truth — it only
sees `defn_params` names with a real `@name(` in the IR (unit-defined
symbols skip declares; `define` lines exist only for live defns), so no
false positives. Why derivation and not an intrinsic→helper row: cast-lane
calls (`frac[…] as Int` → `@str_to_int`) originate from a plain `as`, have
no intrinsic name, and therefore can never have a table row — the fixpoint
closes that whole class. The panic remains only for the terminal,
non-converging case — an incomplete table is never a silent linker
failure.

## What this fixed

The rv64 bare-metal gap (plan `2026-09-13-defn-liveness-emission.md` §1):
the prelude imports 14 stdlib modules; the backend used to emit all ~250
defines and rely on LTO for DCE. `-nostdlib` links failed without LTO
(undefined `malloc`/`memcpy` from *unused* stdlib code) and LTO broke
riscv64 relocations instead. With liveness emission the idiomatic
foreach-on-String hello emits **13 defines** (from 252) — `entry` →
`uart_write` → `briev_str_next_char` → `byte_raw`/`decode_*` — and boots
freestanding in QEMU, no LTO. Plan §3a records the implementation
findings: usage-triggered member rooting, the net's first real catch
(getenv adapters), and the embedded-main argc-capture gate.
2026-09-23 (frgn-elimination round 2): the getenv C-ABI adapters were
DELETED with the ghost env frgns — get_env!/get_env_int! now call the
pure-Briev briev_getenv_{briev,int}_impl walkers (cast_lanes.bv) directly,
threading the compiler-owned `@__briev_environ` via the `Environ#()`
intrinsic. The liveness table's `Environ#` row roots the two impls (a
runtime get_env!() keeps them emitted).
2026-10-17 (liveness fixpoint): the net's sixth incident had **no row
slot** — `brievc build pp-types.bv` died on `@str_to_int` (strip_frac_zeros'
String→Int cast lane; source is a plain `as`, not an intrinsic), blocking
the benchmark harness's bridge build since 2026-10-13. Closed by the
emission-derived fixpoint above: future misses of this class self-heal
instead of needing a hand-added row.

## Interplay with `--no-std`

Different layers. `--no-std` = "do not even import the prelude" (no
capabilities). Liveness = "emit only what imported code is used"
(no emission cost). Both default-honest: `--no-std` disables the whole
prelude family (`prelude`, `prelude-native`, `prelude-hw`,
`prelude-electronics`), not just the one plugin name.

## Consumed by

- LLVM backend Definitions/callable-txn emission gate
  (`src/backend/llvm/mod.rs`).
- `AnalysisResults.defn_liveness` — computed in `analyze_program`,
  backend consumes, never re-derives (frontend-driven dispatch).
