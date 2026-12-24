# Scoped reactive state decision record

- **Date:** 2026-12-24
- **Status:** accepted; component scope, controller uniqueness, and owner-aware bind diagnostics implemented
- **Plan:** [`rbv-test-scaling-and-view-fixes`](../plans/2026-12-24-124137-rbv-test-scaling-and-view-fixes.md), work package C5
- **Related contracts:** SPEC §7 (modules/imports), §21.3 (components), §21.4 (`b-bind:value`)

## Context

The AssemBLOCK extraction needs to move stateful features out of the root page without recreating the original problem: a `b-bind:value` binding that cannot resolve to one unambiguous writer. The compiler already has two useful ownership mechanisms, but they were implicit:

1. **Components are objects plus render fragments.** `obj Name { … }` declares slots and member transactions; `render Name { … }` binds only those slots. Every mount is expanded into independently qualified slots (`Counter.0.count`, `Counter.1.count`, or `c1.count`) and per-mount transaction variants (`set_count_0`, `set_count_1`). Unmount runs a synthetic `__reset_*` transaction.
2. **Import provenance is already identity-sensitive.** Selected module imports keep their public names. Unrequested dependency closure receives deterministic module-private identities from `src/import_names.rs` (`__briev_private_m<origin>_…` / `BrievPrivateM…`), and references are alpha-renamed to those identities. Two modules' private dependencies therefore do not collide.

What was missing was an explicit contract connecting these mechanisms to reactive ownership: what a scope owns, which writes are legal, what a controller is, and which diagnostics enforce it. In particular, component member transactions could still assign to surrounding global state; every per-mount variant then duplicated that write outside the component's scope.

## Decision

### 1. Owner identity is the fully qualified binding symbol

A reactive binding's scope is the qualified state symbol used by the transition graph and the web shim, never an unqualified source spelling:

| Owner kind | Example binding key | Owner identity |
|---|---|---|
| Root module | `count` | root program |
| Briev-side component instance `c1` | `c1.count` | mount marker `c1` |
| HTML-side component mount 0 | `Counter.0.count` | mount marker `Counter.0` |
| Module-private dependency from module id 3 | `__briev_private_m3_…count__…` | origin module id `3` and original name `count` |

The qualified symbol is the key used by `resolve_bind_routes` and the binding table. A bare source name is not a scope key when it has been expanded or privately renamed. This keeps `Counter.0.count` and `Counter.1.count` independent while still detecting two writers that target the same expanded symbol.

### 2. Component ownership

- An `obj` slot is owned by that component type. A mounted instance owns its qualified copy of the slots its rendered fragment reaches.
- `render Name` may reference only `obj Name`'s slots and member transactions. Existing `validate_component_refs` enforces this.
- A member transaction is specialized per mount and may write only:
  - locals and parameters declared by that transaction, or
  - its owning `obj`'s slots.
- It may read surrounding globals, module imports, and helper definitions, but assigning to a non-local, non-slot identifier is a compile error. The implementation collects assignment roots through guarded blocks, blocks, loops, match arms, sync/defer/mutex blocks, and copy arrows, and rejects them before emitting any per-mount variant.
- Component resets (`__reset_*`) are compiler lifecycle transactions. They restore the mount's seed/default state on unmount and are not user writer routes.

### 3. Module ownership and controller boundary

- A module's unselected dependency closure is private. Its state and helpers receive origin-qualified private identities; an importer cannot name that state, so it cannot write it directly.
- A module's selected public transaction is its **controller boundary**. The controller may mutate the module's private state; callers invoke the transaction instead of assigning the state.
- `export txn` is the explicit controller annotation. A module may declare at most one exported controller transaction for any one non-exported module state, even when no root `b-bind` exists. Two exported controllers over the same private state are rejected at module resolution. Exporting the state itself (`export let`) makes it an explicit shared cell instead of a private controller-owned cell.
- Publicly imported state is an explicit shared cell. It is not private, so its owner is the program scope after import selection. If the UI binds it with `b-bind:value`, exactly one transaction in the whole program may write that scope.
- A module that needs private UI state should export an `obj` + `render` component. The importer mounts it; component scope then supplies isolated state and a per-mount writer without leaking the state name.

This is opt-in: existing root state does not change. Extraction moves state behind a component or module controller without introducing a second hidden store. The controller uniqueness rule applies to explicit `export txn` annotations; ordinary public transaction names are not retroactively inferred as controllers.

### 4. One writer per bound scope

For every `b-bind:value` binding, the transition graph must yield exactly one non-reset transaction whose `write_set` contains the qualified binding key.

- Zero writers: compile error — the input has no proven write contract.
- Two or more writers in the same scope: compile error — ambiguous route, naming the qualified key and all candidate transactions.
- Equal source names in separate component mounts are different scopes and do not conflict.
- Reset transactions are excluded from user route counting, so a mount's lifecycle reset does not make every bound component field ambiguous.

The guarantee is scoped to bindings and exposed controller paths. Ordinary state without a `b-bind` or public controller is not retroactively restricted to one writer; changing that would be a separate, breaking language rule.

### 5. Lifecycle and persistence

- Component instances are compile-time finite pools. State is keyed by mount identity, not by source field name.
- `b-when` unmount triggers the mount's reset transaction; remounting starts from the component's declared seed/default.
- Module state is program-lifetime state.
- Persistent storage is explicit application state (for example, AssemBLOCK's study store), never an implicit side effect of remounting. Components can reload from an explicit controller/store if the product wants persistence across remounts.

## Diagnostics

| Condition | Required diagnostic |
|---|---|
| `b-bind` has no writer | Names the binding and says no transaction supplies its write contract. |
| Two users write one qualified binding | `ambiguous`, the qualified binding key, and every candidate transaction. |
| Component member transaction writes foreign state | Names component, member transaction, the foreign state identifier(s), and the legal slot list; tells the author to pass a value or expose an owning controller. |
| Render fragment references non-slot field / non-member transaction | Existing component-reference error names the fragment's component and offending name. |
| Importer references unselected module-private state | Name is unresolved; private identity is not part of the public surface. |
| Unseedable reset slot | Names the slot and explains that no seed or default exists. |
| Two exported controllers over one private module state | Names the module, private state, and both exported transaction names; directs the author to keep one controller or export the state as an explicit shared cell. |

Bind-route diagnostics use source-facing owners: compiler-private module keys display as `module '<specifier>'::<original>`, while `Counter.0.count`-style mount keys remain readable. The encoded qualified key remains the semantic map key and is not exposed in the diagnostic.

## Alternatives rejected

- **A global heterogeneous store with scope prefixes interpreted at runtime.** This hides ownership in strings, weakens static checking, and permits accidental cross-scope writes.
- **Allowing multiple root writers so extraction is easy.** This loses the write-contract proof that makes `b-bind` deterministic and is the exact failure the feature must prevent.
- **Treating each component member transaction as able to write arbitrary globals.** Per-mount specialization would turn one source assignment into N writers, violating the one-writer rule.
- **Making a new `component` keyword or hidden framework store.** `obj` + `render` already supplies component identity, view fields, lifecycle, and per-mount variants.
- **Implicit persistence across remount.** This conflates lifecycle reset with application persistence and makes tests/state restoration ambiguous.
- **Requiring a new qualified-access operator for modules.** Existing import selection plus private identities already separates public controllers from private state.

## Implementation map and status

### Landed in this slice

1. `src/analysis/component_instances.rs` — validates component member transactions before emitting variants; rejects foreign state writes with the documented diagnostic. Added regression `member_transaction_cannot_write_global_state`.
2. `src/compile.rs` — tests proving qualified mount bindings are independent and two writers in one mount are rejected.
3. `src/import_resolver.rs` — test proving unselected module state receives distinct private identities while exported controller transactions remain public.
4. `tests/rbv_scoped_component_state.rs` plus fixture/browser harness — two `<Counter />` mounts keep independent state when each input changes; out-of-scope member writes and two writers in one mount fail build with actionable diagnostics.
5. SPEC §21.3 records the ownership rules.

### Follow-up implementation map

1. **Owner-aware diagnostics — landed.** `pipeline::bind_route_label` maps compiler-private keys through the resolver's module table to `module '<specifier>'::<original>`; `resolve_bind_routes` and the no-writer build diagnostic use it, while component mount keys remain unchanged.
2. **Public controller uniqueness check — landed.** `export txn` is the explicit controller annotation. `ImportResolver` validates each module's exported controllers against its non-exported state using the transition graph's write sets before unwrapping exports, independent of root `b-bind`; tests cover conflicts, distinct states, and exported shared state.
3. **General scoped write barrier.** Reuse the component assignment-root walker for module-owned public state if a future rule makes all public module state read-only to importers. This is intentionally deferred because it changes existing shared-state programs.
4. **Persistence hook.** Keep persistence explicit in application code. If a reusable store abstraction is added, it should be a stdlib controller, not implicit component retention.
5. **Migration guidance.** Document extracting an AssemBLOCK feature as: move slots + member txns into `obj`, move markup into `render`, mount it, persist only through an explicit store controller.

## Acceptance evidence for this slice

- Component member transaction foreign-write rejection: unit and build-failure tests.
- Independent mount scopes: two routes for `Counter.0.count` / `Counter.1.count`, browser inputs mutate separate readouts.
- Ambiguous same-mount writers: build failure names the qualified key and both per-mount transaction variants.
- Module private state: two modules' unselected state gets distinct compiler-private names; selected controller names stay public.
- Root compatibility: existing component tests and root `b-bind` tests remain unchanged.
