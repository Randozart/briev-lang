---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T15:19:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7a9c2ad610b5f0c6717295e8af9d8b2bf718a984"
supersedes: []
superseded_by: []
related: []
---

# self-host-native-word-scanner

## Purpose

Start the Briev frontend with executable native word scanning.

## Approach and alternatives

Build the byte-span operation used before keyword and operator dispatch, using the Rust lexer grammar and the published stage-zero compiler.

Keep the Rust compiler as stage zero and the source of differential examples. Porting the entire historical lexer first would entangle unsupported syntax, token construction and classification. Implement word boundaries independently and feed them into the token dispatcher as the following milestone.

## Scope and documentation

Add a Briev module under lib/compiler and an executable native golden in tests/tier1. Correct the compiler README status. Follow with token kinds and source spans, parser/AST parity, analysis and LLVM emission. A self-hosting claim requires the compiler built by stage zero to compile its own sources, then the resulting compiler to rebuild them and pass the same corpus.

## Verification

- Run valid, invalid, nonzero-offset and EOF cases through the published native compiler; compare with the word grammar.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T15:19:21+01:00 — Plan created before implementation.

- 2026-11-29T15:21:51+01:00 — On the released brievc 1.0.0, 4 of the 12 prior top-level compiler modules passed check. The new fifth module compiled and ran the tier-1 golden; all 1,571 byte offsets across its own source and printable ASCII probes matched the anchored identifier grammar from src/lexer.rs. Local outputs: /tmp/briev-word-differential, /tmp/briev-word-test.log, /tmp/briev-selfhost-audit. The following milestone is token dispatch with spans and Rust lexer parity.
