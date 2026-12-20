# Incremental typed HIR

## Status

Implemented today, every checked program builds full semantic HIR from the final typed AST revision. Late AST mutations require a fresh value. Native fixture reuse skips only successful native compilation. It never reuses HIR, diagnostics, test verdicts or execution results.

Proposed is session-scoped incremental typed HIR with complete dependency evidence. Persisting semantic records requires a separate architecture decision.

## Safe dependency boundaries

Each reusable node records its compiler and toolchain identity, source bytes, resolved import graph and every missing search candidate, options, target and layout metadata, configuration, plugins, macros, compile-time reads, environment, working directory and external inputs. Body nodes depend on local syntax and final resolved interfaces. Interface facts include exported types, signatures, aliases, lifetimes, contracts, layout constraints, macros and compile-time effects. Proof obligations depend on their premises and proof checker identity. Missing, corrupt, partial or ambiguous evidence forces a full rebuild. Reuse never crosses a late AST mutation and never imposes a canonical layout.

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
