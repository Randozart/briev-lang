---
schema: "codex-work-plan/v1"
created_at: "2026-11-30T22:24:09+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "db21183a50d8d706a9f3cd9f5407c77214d56078"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-16-ffi-contract-and-metaprogramming.md"]
---

# qualify-metropolitan-wasm-generator

## Purpose

Repair the library-driven WASM bridge and establish a reproducible compiler-to-Node test.

## Approach and alternatives

Keep the generator in Briev. Replace hand-enumerated forwarding with JavaScript rest args, invoke one consistent artifact path, and bind only explicit callable exports. Qualify state-free scalar export signatures against compiler ABI metadata and let WebAssembly perform Number/BigInt conversion.

- The bridge does not need to parse arity strings or reproduce the engine ABI. Avoid a macro-language expansion just to implement JS forwarding. Recover protocol separately so it remains clear which diagnostics and marshalling behavior are proven.

## Scope and documentation

WASM first. Record protocol recovery, typed reflection, strict plugin imports and evaluator match-expression parity in the follow-up sequence. This increment leaves existing .rbv and general import recovery behavior intact.

## Verification

- Generate and link a wasm32 module with zero, two, six and seven argument exports, exercise i32 and i64 calls from Node, verify denied writes and unsupported signatures, and wire it into browser CI. Run repo quick, conformance, build, and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-30T22:24:09+01:00 — Plan created before implementation.

## Repair sequence

1. Qualify the WASM generator end to end. Reflect whether a definition
   has a fixed integer source signature, link only the selected
   symbols, and compare source arity with the linked exports at
   initialization. The WebAssembly engine owns conversion at the call
   boundary. Use explicit `Int64` in the fixture because wasm32 makes
   the default `Int` 32 bits.
2. Fix compile-time match expressions on the evaluator path that
   receives parsed `Expr::Match`. Check first-match order, guards,
   assignments and return propagation against the supported statement
   form. The WASM generator avoids the old match tables entirely.
3. Give explicitly required plugins a strict import contract. Preserve
   the existing behavior for imports that intentionally recover from
   partial parses. Require an artifact assertion in every generator test.
4. Expose a shared export ABI description from the analysis and
   lowering that produce the linked boundary. Include emitted names,
   parameter and result representations, and state and initialization.
   The AST reflection used by this increment does not carry all those
   facts. Feed the description to the library generators.
5. Recover the protocol generator from `5f2107bc5^` and qualify it
   together with argument parsing and a configurable library path.
   Test with strict compiler warnings and distinct arguments at
   arities zero, two, six and seven.

## WASM qualification

The Node bridge keeps a single initialized instance. Its build script
links the reflected symbols and writes the artifact beside the loader.
The loader checks the linked arity before exposing any bindings. The
generator validates fixed integer source signatures and leaves numeric
conversion to the WebAssembly engine.

`bash tests/wasm_ffi_bridge.sh` built the release-generated bridge with
LLVM and LLD 23.1.5 and called it with Node 22.23.2. The test covered
arities zero, one, two, six and seven, including an exact integer above
the JavaScript Number precision limit. It linked from a different
working directory, verified repeated initialization, and rejected
wrong argument counts, denied writes, an unsupported floating-point
signature, and a linked module with mismatched arity. The test is now
part of the existing browser CI job.

The debug and release builds, the two plugin integration tests, the
existing browser transport, heap and collection tests, 4,195 quick
checks and five LLVM determinism cases passed locally. Praetor found no
new diagnostics in the edited evaluator. Logs are retained under
`target/wasm-ffi-bridge/`.

- 2026-11-30T22:42:14+01:00 — Completed the first WASM milestone. The active-source conformance sweep passed. The general evaluator, strict plugin imports, shared ABI description and subprocess follow-ups remain in the repair sequence.
