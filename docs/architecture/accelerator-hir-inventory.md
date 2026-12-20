# Accelerator HIR Inventory G0 to H1

## Scope

G0 is the generated declaration and C bridge seam owned by `abv_import::project` and `bridge_source`. H1 is the checked semantic HIR produced from the final typed AST. This inventory traces both directions without adding language or host API surface.

## Trace

1. Import intake. `resolve_accelerated_import` accepts an alias-only import with no symbol list, canonicalizes the path, caches one accelerated module per program, requires a `compile_abv` provider, and calls `abv_import::project` to turn the checked `RunnerArtifact` into ordinary `TopLevel` items. All projected items receive the import origin and expose no public aliases.
2. G0 projection. `project` requires a host-visible port table. It creates `AbvModule_<alias>` with one pointer parameter per port, a `run` method, lifecycle methods `prepare`, `execute`, `close`, `enqueue`, and `wait`, and one upload or read method per port transfer. Transfer operation IDs are the `transfers` iteration index plus three. Method parameters are checked as `Ptr<Element[count]>` and converted to `Int` only for the prepared foreign call. A `U8` port adds `std/types.bv`.
3. Name and binding boundary. The generated foreign declarations retain the C symbols used by the bridge while their local Briev binding names are replaced with identifiers no source program can spell. Callers can therefore reach the bridge only through the typed generated receiver. Generated source is parsed with the original path, validated by shape, and then participates in ordinary import, plugin, typechecking, and normalization stages.
4. H1 boundary. The H1d helper runs Parsed and Resolved syntax-expansion stages and `expand_resolved_program` before checked lowering. The checked-program path calls `lower_checked_typed` with the final AST and `TypeUniverse`. The intended HIR representation uses ordinary checked calls and foreign calls returning `Int`. Trace a provider-backed build before relying on that path. The HIR verifier checks node and definition identity, export metadata, nested bodies, and law markers, not accelerator ABI semantics.
5. Runtime. `bridge_source` embeds `runner.source`, emits the exported C run symbol, builds one `BrievAbvBuffer` per port with element, count, and direction from the same `RunnerArtifact`, rejects null run buffers, and calls `briev_abv_run`. It also emits a prepared-operation table from `transfers` and includes the mutex-protected session dispatcher. Prepared IDs `-2`, `-1`, `0`, `1`, and `2` select wait, deferred execute, prepare, synchronous execute, and close. IDs at least `3` select a named transfer. Run and prepared calls share one mutex.

## Producer Consumer Invariant and Gaps

| Stage | Producer | Consumer | Invariant | Gap or status |
|---|---|---|---|---|
| Import intake | `resolve_accelerated_import` | Module cache and `project` | Alias-only import, one canonical accelerated module, one compile per cached path | `src/compile.rs` supplies a provider. The test/VM entry `compile_to_typed_checked` in `src/pipeline.rs` passes through `compile_to_typed_frontend`, which supplies none. Test both separately |
| Projection | `abv_import::project` | Generated parser and typechecker | Port table exists. One checked method per lifecycle or transfer operation. Hidden foreign binding names prevent direct source calls | No uniqueness check for port names is visible. Invalid generated identifiers are left to generated parsing |
| Origin and typing | Import resolver | Normal frontend and H1 lowering | Generated items are ordinary `TopLevel` nodes with one import origin | Accelerator-specific correctness is not represented in ordinary typing |
| Checked HIR | Final AST and universe | `lower_checked_typed` and HIR verifier | HIR is built from the exact typed revision and preserves call structure | HIR has no port identity, operation bijection, pointer lifetime, or C ABI fact to verify |
| C bridge | `bridge_source` | Native C compiler and linker | One bridge argument per port in RunnerArtifact order. Count, element, and direction are copied from that artifact | Integer and pointer widths, signedness, and calling-convention agreement are not checked by HIR |
| Run path | Generated `run` | `briev_abv_run` and scheduler | Shared mutex serializes run against prepared operations. Active session state rejects another run | Buffer compatibility with the runtime schedule is not proved in the reviewed bridge code |
| Transfer path | Generated transfer method | `briev_abv_import_prepared` and `abv_named_io` | Transfer index plus three equals the operation-table index. Upload is inputs, read is outputs | Duplicate names resolve to the first matching runtime field. The AST and C table are coupled by shared source logic rather than a checked cross-artifact proof |

## Conditions for ordinary lowering

Hypothesis. For any finite accelerator host interface described by one consistent `RunnerArtifact`, its Briev-visible calls are expressible with existing AST forms, checked HIR, and foreign C calls without adding a new HIR form or public API.

1. Structural emission. Induction over the finite port list shows that projection emits only foreign bindings, one object type, methods, one alias, and an optional `std/types.bv` import. Transfer and lifecycle bodies are single foreign call expressions.
2. Typing and HIR preservation. Each generated declaration and call is handled by the ordinary parser and typechecker. If typing succeeds, checked lowering preserves each call as existing HIR expression and statement forms. Node and definition identity then follow from the ordinary HIR verifier.
3. Operation bijection. Induction over `transfers` in port order shows that projected transfer method `k` uses ID `k + 3` and C operation-table entry `k` is selected by `op - 3`. This proof requires both producers to consume the same runner artifact and preserve its port order.
4. Representation. Checked pointer arguments remain `Ptr<Element[count]>` at the host method boundary. A transfer converts its checked pointer value to `Int` for the prepared call. Runtime C code converts the address back to a buffer pointer. The `run` method passes one address per port to the bridge.
5. Lifecycle and failure. Session state and mutex ownership stay inside the foreign runtime. The HIR-visible result is an `Int`. Runtime failures therefore remain values and require no new HIR control form.
6. Expressibility does not imply safety. The claim requires unique port names, spellable alias and port identifiers, one shared runner artifact, valid pointer lifetimes, compatible scalar and pointer ABI, and a schedule that accepts the declared port table. Current code does not establish all these conditions and HIR cannot establish the runtime ones.

## Facts Versus Untested Claims

Source inspection of `src/import_resolver.rs`, `src/abv_import.rs`, `src/pipeline.rs` and `src/backend/spirv/abv_session.inc` covers alias-only import intake, one cached accelerated module, projection into ordinary AST items, hidden local foreign names, shared use of `transfers` by AST methods and the C operation table, ordinary typed and HIR lowering, shared mutex serialization, null checks on the run bridge, and integer result propagation.

Untested or unproved items include runtime execution for every element type, count, and direction. There is no shown behavioral witness for duplicate or invalid port names, prepared-call pointer validity and lifetime, runtime schedule acceptance, operation-table drift, 32-bit or mixed-width ABI behavior, negative operation dispatch after foreign conversion, concurrent run and prepared calls, or error and cleanup propagation back through HIR.

## CLI trace on 20 December 2026

A debug build of the CLI with `build tests/fixtures/abv_native_import.bv --emit-hir`
produced a linked host and both snapshots. Each snapshot contains nine member
definitions owned by `AbvModule_gpu` and eight calls to the private prepared
bridge. The nine members are run, prepare, execute, close, enqueue, wait,
upload_input, read_left and read_right. This exercises the provider in
`src/compile.rs`. It does not execute a device workload.

Both snapshots print the receiver type as `kind=Enum { variants: [] }` even
though the projection declares an object. Trace the zero-field object through
normalization and the snapshot printer with a second ordinary object before
depending on that tag for dispatch. The member count alone cannot show whether
this is a display issue or a lost semantic distinction.

An ordinary zero-field `obj Example` with the same Bits and Alignment specs
and one method returning 7 produces the same empty-enum tag in both snapshots.
The linked control exits with 7. Investigate this in the common object path
before introducing any accelerator-specific HIR rule.

### Follow-up on 20 December

The common TypeDef lowering tested whether every slot was a variant.
That predicate also holds on an empty iterator. Requiring at least one
slot matches the existing type registration rule. Both CLI snapshots now
show `Struct { fields: [] }` for the projected receiver. The unit test pairs
a metadata-only object with a genuine two-variant enum and checks that
the object's metadata survives. This addresses classification only.
The projected vocabulary is still authored in Rust.

## 20 December — preserving work before deriving ports

A type with methods and no slots still owns its callables. HIR must retain
that declaration so ownership registration can connect the member bodies.
The state-field reference scan includes member bodies and contracts through
the ordinary visitor. It is conservative about coincident local names.
Receiver lookup uses the retained binding without a special accelerator rule.

For #334 both standalone and imported builds lost the same loop. The
standalone field inventory described storage, while the actual AbvField
input flags were all zero. Inspect the latter and the generated kernel.
Both frontend paths now admit a pure two-arm decimal literal followed by
a wildcard, and visit the condition and alternatives of selections for
buffer reads. SPIR-V lowers the literal to equality and uses structured
selection, evaluating the scrutinee once. Loop-local names remain scoped
to the loop. A failed offload of a range loop that assigns to an outer
kernel local must produce an eligibility diagnostic. Moving that work
to the host would leave the device accumulator unchanged.

The remaining duplication is the eligibility and buffer walk in AST and
HIR. Keep the parity assertion until the host partition, device partition
and port consumers can all take the same checked HIR facts. PTX support
for integer remainder is independent of this Vulkan path.

### PTX index selection (2026-12-20)

The general PTX index emitter now consumes the same unguarded two-arm
decimal/default selection. It evaluates the index once and branches before
lowering either arm, so a load in the unselected arm does not execute.
Literal patterns and constant scrutinees must fit the u32 index register. Predicates and labels come from
the enclosing kernel's allocators, including for nested selections. This
does not extend the floating-point match or integer remainder surface.
