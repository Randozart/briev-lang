---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T15:43:32+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fad3c15de32418a0106dd6b8abbedefb1843e884"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-153244-self-hosted-compiler-architecture.md"]
---

# zero-copy-compiler-component-migration

## Purpose

Move compiler components into Briev individually while the Rust driver continues compiling native programs.

## Approach and alternatives

Start with a file-sized lexer call through GLUE. Qualify each implementation independently before switching the production default.

- The standalone compiler remains a differential test driver. Waiting for it to compile itself would delay testing the new components against real callers.

## Scope and documentation

Native Ubuntu 24.04 x86-64, using the published Briev 1.0.0 seed. Document each ABI in its owning adapter and record rollout evidence with each component.

## Verification

- Force the Briev implementation, compare complete results with Rust, and exercise negative cases, resource ownership and installed-package behavior.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T15:43:32+01:00 — Plan created before implementation.

## Starting point

At `fad3c15de`, Briev 1.0.0 can build the [word scanner](../../lib/compiler/word_scan.bv). The existing [GLUE pass loader](../../src/glue/briev_pass.rs) already calls Briev for state analysis and field permutation. Both pilots serialize their input as text. The existing [list FFI test](../../tests/list_ffi_zero_copy.rs) and [string FFI test](../../tests/str_to_c_no_memcpy.rs) cover Briev-to-C conversions. The first milestone must demonstrate borrowing in the other direction, from Rust into Briev. See the [architecture decision](2026-11-29-153244-self-hosted-compiler-architecture.md).

## First deliverable — the Rust parser consumes Briev tokens

1. **Freeze the observable contract.** Drive the current [Rust lexer](../../src/lexer.rs) over the compiler sources and dedicated malformed fixtures. Record token kinds, half-open byte spans, decoded payloads where observable, and diagnostics. Include doc comments, hashwords, keyword prefixes, overlapping operators, escaped literals, embedded NUL, multibyte text and EOF. Record the policy for invalid UTF-8 at the source-loading boundary.
2. **Build the native Briev token producer.** Extend the scanner behind a byte-view interface usable by the standalone test driver and the hosted lexer. Rust lends the original source address and byte length for one synchronous call per file in the ordinary case. The host keeps the bytes alive and immutable. Briev may not retain the address after return. A Rust slice lacks the length header of a Briev String.
3. **Specify and test the adapter.** Use a versioned C ABI, fixed-width tags and offsets, explicit buffer capacity, written count and status. Rust owns output storage. Specify empty input, maximum representable length, alignment, diagnostic payload ownership and capacity retry. Validate counts, tags and spans before exposing results to the parser. Exercise zero capacity, one record short and two successive files with distinct buffers. Treat an incomplete stream as an unsuccessful call.
4. **Put the component on the real compile path.** Force Rust and Briev separately in tests and record which implementation ran. Compare tokens and diagnostics, then parse, compile and execute a native fixture via the ordinary CLI. In Briev-required mode a missing library, wrong ABI or failed call fails the gate. Source errors propagate as source errors.
5. **Decide whether to switch the default.** Verify pointer identity at the Briev reader and count copied source bytes and allocations across the entire adapter. Account separately for output records and decoded literals. Compare elapsed time and peak memory on identical inputs. A staged source copy falsifies the zero-copy claim. A semantic mismatch or an unexplained cost regression keeps the component on the comparison path. Qualify the installed package outside a checkout and retain an explicit Rust rollback selection.

**Acceptance:** the shipping Rust parser can compile a native program using the Briev token stream from the original source allocation. The comparison suite reports a positive fixture count and zero unexplained discrepancies, including on rejected programs. This milestone makes no claim about parser or backend self-hosting.

## Replacement order after the lexer

| Component | Useful boundary | Evidence to promote |
|---|---|---|
| Field permutation | Borrow field descriptors and write indices to final host storage. Measure the cost of constructing descriptors. | Match the reference order and verify a bijection, including for empty input. |
| Export state analysis | Borrow the relevant declarations and call edges. Size output by export count. | Match the Rust reference for recursive calls and for 0, 1, 64 and more than 64 exports. |
| Parser and resolver | Feed Briev tokens directly to the Briev parser. Give the syntax arena one owner and remaining Rust callers scoped IDs. | Match accepted programs and source locations for rejected programs. Reject a stale ID after its arena expires. |
| Type checking, proofs and lowering | Move one consumer at a time as its inputs become Briev-owned. Keep target and proof provenance explicit. | Run the existing semantic, proof, native output and ownership gates. Reject stale proofs and cross-function values. |

Prefer moving neighboring components together when preparing the FFI view duplicates more work than migrating the consumer. Retire each temporary adapter after its last external caller moves. Retire the Rust host only when the Briev compiler rebuilds itself reproducibly and the resulting compiler passes native release qualification. Keep the 1.0.0 bootstrap archive as the recovery path.

## Evidence to retain per component

Record the source revision, bootstrap and component artifacts, ABI version, selected implementation, corpus counts, differential results, copy/allocation measurements and rollback procedure. Append dated promotion decisions here, including any evidence that changes the proposed order.
