---
schema: "codex-work-plan/v1"
created_at: "2026-12-18T18:18:32+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "da53610290ed878d6988ed047e47f1ae90f10efd"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-102922-electronics-hold-contract.md"]
---

# issue-290-electronics-contracts

## Purpose

Make electronics circuits express named topology, drives, and proof obligations without empty executable bodies, and never accept an empty board for missing component definitions

## Approach and alternatives

Keep the existing bodyless transaction contract as the named proof surface: its precondition supplies topology and drives and its postcondition supplies the solver obligations. Suppress the dead-callable warning only for explicit bodyless electronics contracts. Fix prelude-electronics to attach std/electronics.bv to any nonempty .ebv with no imports or typedefs, and make electronics analysis reject struct-literal instances whose type is undeclared.

- Add a new hold name [guard] { clauses } grammar. Rejected for now: the bodyless transaction contract already carries the same information without an empty body, and hold's existing body is a forced-fact channel, not a postcondition channel. Also rejected the proposed hold name [guard] parse because it is syntactically ambiguous with the existing hold array[index] guard.

## Scope and documentation

Electronics prelude scoping, bodyless contract warning policy, component-definition diagnostics, LED contract example/SPEC, and regression coverage for BOM, connectivity, 1 mA rejection, and missing types

## Verification

- Build the LED circuit in bodyless-contract and braced forms; require identical schematics, three BOM rows, nonempty outputs, rejection at 1 mA for the 4.4 mA solve, and no unfired-callable warning. Build an import-less electronics-only Resistor circuit to prove prelude scoping. Build an instance of an undeclared component type and require a named diagnostic. Run quick, conformance-sweep, build, Praetor coverage, and HIR/AST electronics parity.

## Results and evidence

The bodyless `txn powered` contract is now the named electronics proof declaration; its build emits no dead-callable warning. The LED example emits a three-row BOM (D1, J1, R1) and a nonempty schematic whose bytes match the braced-body form. Lowering the bound to 1 mA fails with the 4.4 mA solved current. Import-less instance-only `.ebv` roots now receive `std/electronics.bv`; undeclared component types and `--no-std` standard types fail with a named definition diagnostic and no empty board. The AST and HIR analyses carry identical `component_errors`, and `conformance_sweep` plus the 4,335 non-sweep library tests pass. Four `daily_use_smoke` socket tests fail in the restricted verification sandbox because its network is blocked; all four emitted bind-failure outputs. Evidence: `/home/randozart/Desktop/Projects/briev-lang/target/issue290-gate-quick/20261218T181534Z-64738587fe7a/manifest.json`, plus `cargo nextest run -p briev-compiler --test electronics_contracts` (6 passed) and the targeted electronics tests (5 passed).

## Change history

- 2026-12-18T18:18:32+01:00 — Plan created before implementation.

- 2026-12-18T19:29:20+01:00 — Implemented: bodyless explicit txn contracts are the named proof surface; electronics builds skip the dead-callable warning for bodyless txns; prelude-electronics anchors on the first top-level item when no import/typedef exists; AST and HIR electronics analyses record missing component definitions and the KiCad gate refuses empty boards. LED example and SPEC use txn powered; tests cover three BOM rows, byte-identical bodyless/braced schematics and BOM, 1 mA rejection at 4.4 mA, import-less prelude scoping, unknown and --no-std component diagnostics, hold-fact non-substitution, per-clause proof reporting, and the warning policy. Evidence: 5 targeted lib tests pass; 6 integration tests in tests/electronics_contracts.rs pass; conformance_sweep_every_active_source_parses_and_checks passes (297.9s); cargo check --all-targets passes; quick gate ran 4533 passing tests with 4 pre-existing network/loopback-dependent daily_use_smoke failures in the restricted sandbox (recorded under target/issue290-gate-quick/20261218T181534Z-64738587fe7a); Praetor reports only pre-existing diagnostics and none on the added functions.

- 2026-12-18T19:30:45+01:00 — Registered tests/electronics_contracts.rs in QUICK_INTEGRATIONS (gate_census passes) so the new BOM/connectivity/proof coverage runs per commit rather than falling into the unselected T1 corpus.
