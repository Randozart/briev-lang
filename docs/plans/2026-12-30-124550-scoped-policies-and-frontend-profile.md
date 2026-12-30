---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T12:45:50+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e137b461790e2f0a881f2e2c57d586688caa77bc"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-094442-frontend-session-and-proof-controls.md"]
---

# scoped-policies-and-frontend-profile

## Purpose

Deliver scoped verification policies and isolate parser reuse costs on e137b4617.

## Approach and alternatives

Use parsed declaration boundaries and resolved origin identities. Keep ordinary programs cold and fail closed on unsupported contexts. Compare raw parse and clone phases separately.

Avoid source rewriting that loses spans and name-based routing after aliasing. Refuse unavailable scopes and policy parameters. A cold mismatch falsifies reuse. Measure whether cloning explains the small gain before proposing storage changes.

## Scope and documentation

Update the policy registry, parser, resolver and checker as needed, maintaining rationale comments. Document actual coverage in SPEC, architecture, tutorial and ROADMAP. No runtime optimization or change to policy-free semantics. Evidence in ~/.cache/briev-policy-e137.

## Verification

- Focused policy and import controls, cargo build, quick, complementary conformance, workspace, Praetor delta, release determinism and links.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T12:45:50+01:00 — Plan created before implementation.

## 2026-12-30 · Implementation and measurements before qualification

DeepSeek Flash independently suggested the ambient-Allow scope controls
and isolated clone/parse probes. The integrated probes use public resolver
APIs and valid Briev declarations. The cache budget resets on every root.
A lost budget across roots was not supported by inspection.

The release library at e137b4617 ran 51 alternating cold and warm pairs
per input, excluding the first pair from the medians. Each edit appends
a function returning the revision number. Cold disables cross-root parse
reuse. Both resolvers repeat lookup against a warm filesystem. Every pair
compares structural HIR and requires exactly one warm hit per imported
module. Measure resolution after root parsing. Separately lex and parse
all imported source strings in memory and clone their raw AST vectors,
excluding result destruction. These independent timers cannot be summed
or subtracted to give an exact breakdown. Concurrent work and allocator
state limit precision. The data are provisional, in microseconds.

| Input | Modules | Cold resolve | Warm resolve | Parse | Clone |
|---|---:|---:|---:|---:|---:|
| arena_bump | 1 | 521 | 451 | 86 | 18 |
| spsc_ring | 4 | 1269 | 1094 | 213 | 43 |
| recommender | 0 | 243 | 249 | <1 | <1 |
| Empty files | 32 | 653 | 595 | 66 | <1 |
| 512 functions | 1 | 6858 | 6148 | 1144 | 587 |
| 512 functions | 8 | 7430 | 6715 | 1061 | 502 |
| 512 functions | 32 | 8701 | 7736 | 1150 | 1102 |
| 512 functions | 64 | 9602 | 8438 | 1189 | 516 |

Use adjacent, disjoint slices of 512 functions, each returning its Int
argument plus its index, with one relative import per file. The generated
sweep took 4.34 user and 0.30 system seconds with 19,316 KiB peak RSS.
A separate 32-file run with repeated local constants took 7,453 µs
warm and 791 µs per clone. One raw clone cannot explain the total.
Inspect repeated copies in resolved-module publication and filtering,
reference collection, collision checks, splicing and deduplication next.
The empty-file control includes fixed registry and root work. No change
to the default cache or runtime optimization follows from these probes.

The shared frontend now accepts DBV-backed mandatory verification headers
and callable prefixes. Record import edges during lookup, propagate after
resolution and clear temporary verification markers after the typed check.
Bypass raw parse reuse for policy-aware units. Keep the unconfigured
parser closed to unsupported spellings. Test both import orders, registry
edits, formatter stability, CLI build/check and identical final HIR.
The old release rejected the registered header as a plugin call at 1:3.
An initial transaction test lacked a meaningful contract. A positive
input and output contract makes the comparison legal without changing
the compiler. Final logs go to the evidence directory above.
