# Incremental typed HIR

## Status

The CLI builds semantic HIR from the final typed AST on every revision.
Native fixture reuse skips only successful native compilation. A separate
[library session](../../src/hir/typing/session.rs) can reuse expression
type annotations across checked revisions within one immutable type
universe. It never restores programs, diagnostics, proofs or test verdicts.

## Imported module parses · 30 December 2026

[First-load ownership](../plans/2026-12-30-154128-module-publication-and-splicing.md)
is independent of cross-revision parse reuse. On a code module miss the
resolver borrows the complete module to build an owned selection for that
import site. It then moves the complete declarations, origins and aliases
into the per-root cache before returning the selection result, including
an error. A second site can select a different name from the same file.
Filtering reads module records and the supplied slices. If filtering ever
recurses through the module cache, publish before that recursion instead.

Each import replaces exactly one slot in both the declaration and origin
vectors. Scanning resumes at the same index, so an empty result cannot
skip a following import. Existing collision and alias checks still run.

The [resolver experiment](../plans/2026-12-30-141637-resolver-declaration-cost.md)
keeps declaration comparisons local to each resolution. An unrestricted
path import already includes every selectable name. Selective imports
and imports with exclusions still walk references to a fixed point.
Both paths retain traits, rewrite references and propagate aliases.

[Selective dependency closure](../plans/2026-12-30-161647-selective-import-closure.md)
keeps one pending entry per named declaration. A type and its implementation
can share a name and contribute different references. Each round first
retains traits for the selected origins, then collects type, call and state
references from every newly selected declaration, including those traits.
Scan the remaining names to add dependencies for the next round.

This works because selection only grows, reference rewriting happens later
and every name present in the module was eligible for the earlier round.
An earlier reference cannot acquire a new target during the walk. Cycles
stop when a round adds no referenced name. Keep the final trait pass.
Each site still makes its own selection and applies its own aliases.
Deep chains can still require quadratic name comparisons, even though
each selected body contributes its references once per site.

Collision and duplicate keys borrow from the current declaration list.
A merged public name has a single original per module. Conflicting
aliases are diagnosed during the merge. Only matching keys from different
origins need the existing exact debug comparison. The first occurrence
remains the diagnostic witness. Duplicate removal follows collision
checking and scans backwards for the last occurrence, preserving unkeyed
items, survivor order and the matching origin for each survivor.
No borrowed key escapes into a later revision.

The [phase profile](../plans/2026-12-30-124550-scoped-policies-and-frontend-profile.md) compares parse,
clone and resolution times with 512 declarations. A registered policy
changes parse inputs. The native policy path reads the registry and
parses imported units afresh. Reuse will require policy identity and
fresh module-edge records for that revision.

`ImportResolver::new().with_parse_cache()` retains the last successful
root's raw imported `.bv` parses, including path-selected formatting.
`reused_modules()` counts actual hits during the last attempt. Resolution
failure clears the next revision's inputs. A hit requires the same path
and exact source string. The lexer and parser run with fixed settings in
this process. A future mutable parser input must enter this identity or
disable reuse. Each generation admits up to 128 modules and 4 MiB of
source. Tree memory is additional and adjacent generations can coexist.

Every revision rereads the registry and files, checks higher-priority
candidates, reapplies preludes on private copies, and recomputes origins
and aliases. Other extensions bypass this cache. The default resolver
keeps no parses across roots. The CLI has no resident session.

## Lexical typing environments · 30 December 2026

[Borrowed program bindings](../plans/2026-12-30-174017-borrowed-hir-bindings.md)
apply to fresh annotation, session misses and typed verification. Each pass
collects its own immutable table of globals and constants. A scope borrows
that table and owns its local declarations. Members seed implicit fields
where permitted, then parameters. Contracts see those bindings before
body declarations. [Nested scopes](../plans/2026-12-30-182317-hir-local-scopes.md)
borrow their nearest nonempty parent. Each starts with an empty map. An initializer
reads the enclosing binding before its own declaration takes effect.

Lookup walks outward iteratively and consults the program table only after
all local scopes miss. Entering a scope costs constant time. Reading an
outer binding can probe each intervening nonempty scope once. A scope
with one declaration compares its key directly to avoid repeated hashing.
A local entry with an unknown type masks the outer binding. This includes
lambda parameters, unknown iteration elements and inconsistent pattern
alternatives. Leaving the scope restores the previous lookup. Initializer
bodies each start with independent locals.

The session still owns and compares the complete program binding table.
No scope reference escapes a pass, and typed verification still runs on
every replay. This changes neither cache eligibility nor source semantics.

## Session boundary · 30 December 2026

Callers run resolution, frontend transformations and type checking before
each call to `TypingSession::lower_checked_typed`. This is the same input
contract as `hir::lower_checked_typed`. Change target, configuration or
universe by creating a new session. The session borrows the universe and
requires exclusive access while lowering. It has no disk or shared writer.

Each call builds fresh structural HIR and rejects unresolved frontend nodes.
Compare the actual inputs read by annotation once per revision. These are
global and constant binding types, callable results, fields, methods by arity
and enum tuple payloads. A difference invalidates all previous annotations.
The [replay cost experiment](../plans/2026-12-30-165137-hir-replay-cost.md)
separates annotation validity from storage reuse. If the raw callable
still matches at its position, retype the fresh body and refill the saved
type vector in place. This counts as a miss. A changed callable replaces
its whole entry, and removed entries are dropped. A failed check still
publishes nothing.

For a replay hit, all shared inputs must agree and a callable must match the complete unannotated callable at the
same position, including IDs, contract, body, spans and parameters. Even
a shift of node IDs can cause a miss. This deliberately sacrifices some
reuse after insertions. Every program root is annotated again.

A hit transfers only expression types in the same postorder traversal
used to capture them. Rust equality treats both signs of floating zero
as equal, so restoring a saved body could change the current literal.
The live body always supplies values. Cast paths are computed again
after annotation. Structural and typed verification run before publishing
the next revision. Failure inside the session leaves it empty. Failed
import resolution never calls the session. The next valid input must still
match its last successful revision to reuse anything.

[Tests](../../tests/incremental_hir.rs) compare independent resolution
and checked lowering during edits. The [measurement plan](../plans/2026-12-30-064249-incremental-hir-annotations.md)
separates this stage from end-to-end compiler performance. The wider
requirements below apply before skipping frontend work, sharing entries
between processes or enabling automatic reuse.

## Safe dependency boundaries

Each reusable node records its compiler and toolchain identity, source bytes, resolved import graph and every missing search candidate, options, target and layout metadata, configuration, plugins, macros, compile-time reads, environment, working directory and external inputs. Body nodes depend on local syntax and final resolved interfaces. Interface facts include exported types, signatures, aliases, lifetimes, contracts, layout constraints, macros and compile-time effects. Proof obligations depend on their premises and proof checker identity. Missing, corrupt, partial or ambiguous evidence forces a full rebuild. Reuse never crosses a late AST mutation and never imposes a canonical layout.

Under the staged [environment registry](../../spec/SPEC.md#228-environment-registry-staged), key each instance by resolved registration and target, required interface, selected provider and substitution bindings. With an inferred interface retain the default provider’s exported surface even when a test substitutes its own implementation. Record unsuccessful lookups. A provider change can invalidate physical guarantees and §18 compile-time laws even when signatures match.

## Cache-key soundness invariants (2026-12-26)

Normative for any implementation of the proposed design, adopted from the
Blood adoption audit (docs/plans/2026-12-26-blood-adoption-plan.md P3).
Three rules, each with its provenance in the landed test-cache layer:

- **Absence is input.** Every missing-candidate lookup enters the key, not
  just the hits. The landed layer already does this: `.test-inputs.json`
  records `absent` alongside `files`, and a hit is refused when any
  recorded absence has since appeared (`src/test_cache.rs`).
- **Key on earlier outputs, never re-derived inputs.** A downstream
  reusable node's key carries the upstream node's *output digest* (a
  recorded fact), never a re-read of the upstream inputs. Re-deriving
  inputs re-opens the whole upstream closure on every reuse and makes
  "did the upstream change" a two-sided question with no single record.
- **Evidence is data, never permission.** A cache entry ships with its
  own evidence record (key + outputs + peer digests); a hit without
  complete, current evidence is not served. The landed layer's analogue
  is the `.test-fingerprint` stamp published only after a successful
  build, re-validated against live inputs on every check.

The domain-versioning rule from the same audit applies: the key's
construction is a versioned domain (`test-fingerprint-v1` in the landed
layer), and any structural change to key construction bumps the version
so pre-bump stamps cannot hit under post-bump semantics.

## Specific invalidation

- A body edit rebuilds that body and its proof obligations then revalidates dependent checks.
- A recomputed interface fact change invalidates importers. Unchanged facts may preserve independent bodies.
- Target, ABI, flags, configuration, compiler, plugin, macro provider or proof checker changes invalidate affected nodes.
- A new or removed import candidate, external file, compile-time environment read or resolution input invalidates resolution and dependents.
- Contract, alias, lifetime, layout or proof premise changes invalidate every recorded consumer.
- Concurrent writes, interrupted reuse, corruption or uncertain dependency closure disable reuse for that compilation.

## Semantic and verification contract

Incremental results must preserve the SPEC, frontend path, observable behavior and every verifier. Name resolution, typing, contract and proof checking, layout constraints, alias and lifetime facts, macro expansion and diagnostics retain their full obligations. Emitted IR, native results and failure attribution must match a clean build. Profiling must precede implementation. Compare clean and incremental builds on matched hosts, toolchains, fixtures, flags and cache states for body-only, interface, contract and target edits. Alternate at least three pairs and report median, range, CPU time, peak memory, tail latency and every failure. Include an invalid program and forced stale, synthetic drift, missing dependency, corruption and concurrent access cases. Each must rebuild or reject correctly. Run the existing quick and full gates, conformance, release pin, determinism and relevant Kani checks. Measure the complete workflow rather than cache hits alone.

## Refusal cases

Reject the design on any stale acceptance, changed diagnostic or output, missing invalidation, unsafe concurrent reuse, debug-only success or lookup and memory cost that erases measured gain. Reject if any complete gate slows down. Disable reuse whenever evidence is incomplete and leave the current full-build path active.

## Persistent proof boundary · 27 December 2026

The [generic manifest](../../src/cache.rs) can report a source match for
a file whose AST and type entries have not been invalidated. An explicit
importer invalidation survives a save and reload even if its source is
unchanged. A corrupt or incompatible manifest gives no hits. The legacy
proof flag starts false and cannot be restored from disk. Module payloads
remain untrusted bytes. No production verifier consumes this manifest.

To reuse a callable certificate across processes, first reconstruct the
current obligation from checked HIR and identify the checker, budget,
target, effect assumptions, import resolution and callee outputs. Recheck
each proposed derivation against that obligation. For recursive groups,
replay from the specified initial facts through the synchronous waves.
Equality at an arbitrary fixed point cannot establish reachability from
those initial facts. Missing summaries and inconclusive results are inputs
too. Reject incomplete, oversized, malformed or incompatible evidence and
fall back to normal analysis. Publish complete entries atomically after
successful checking. A cache key or solver verdict alone cannot discharge
an obligation. Until a cheaper checker and the validation matrix above
exist, persistent proof hits remain disabled.

## Resolved interface dependencies · 30 December 2026

A checked writer calls `update_with_imports` with the complete direct
import set in manifest path identities. An empty set records independence.
Changing a known interface or first publishing an explicitly referenced
dependency invalidates the reverse transitive closure, excluding the
freshly checked root. Republishing replaces outgoing edges. Cycles and
diamonds visit each reader once. A body edit with the same interface
leaves interface readers valid. Inlining and proofs require stronger keys.

The legacy writer drops its old edges. Such a file remains a potential
reader of every changed interface. First insertion of an unreferenced
file does not imply a resolution change. Callers must still rerun import
resolution and check source and dependency freshness. Manifests lacking
the imports table are cold misses. The v2 interface digest frames each
group count and item byte length, preserving order and embedded newlines.
The generic manifest does not supply typed HIR or verified proof hits.
