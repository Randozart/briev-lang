# Checked call effects and the verification frontier

Created 2027-01-01T17:36:10+01:00 Europe/Amsterdam at 223484619. Follows
[dynamic execution](2027-01-01-143218-dynamic-range-execution.md) and
[the roadmap](../ROADMAP.md#next-batch).

First separate the ability to preserve state from knowledge of a
call result (#351). Use resolved HIR effects. Reject unknown, cyclic,
aliased or mutable evidence unless proven safe. A name allowlist or
treating missing summaries as pure could prove a stale contract.
Test that a discarded read preserves an independent fact while a write
or a consumed unknown result cannot grant proof. Include red controls.

Parallel work covers #347 collection lengths, #348 immutable byte facts,
#349 recursive induction, #350 projections and variants, #352 additive
diagnostics, HIR identity for bounds and raw versus named read costs.
Integrate independently verifiable slices in dependency order. Keep
partial deliveries open. No timing claims or optimization without
controlled evidence. Equal costs across slot classes would refute a
class-specific bottleneck. Retain all existing provenance and rationale.
Update the architecture, roadmap and bug record with demonstrated
coverage. No language or policy syntax change is intended.

Verify library body tests, briev-verify, CLI reports, offline links,
build warning and Praetor deltas, quick gate, conformance sweep and
full workspace on an isolated tree. Retain logs in ~/.cache/briev-proof-1735.

## 2027-01-01 17:51 CET · Integration evidence

Eight DeepSeek Flash reviews proposed independent experiments. The
first slice keeps the HIR projection narrow. It verifies an acyclic
chain of discarded calls with an exact argument witness per edge.
The terminal read must itself qualify for the same measure projection.
No claim survives on the strength of a method spelling alone. The bridge
does not establish general loop effects, alias disjointness, arbitrary
UTF-8 data, nested variant identities or induction. Keep #347–#352 open.

The baseline report in `red.json` independently proved equal byte and
character counts for arbitrary strings and skipped the parameter range.
The corrected probe separates both counts and proves the range.
`checks2.json` records the forwarding chain, rejection of a false count,
and skipped writes, cycles, unknown results and unmet contracts.
`ev.json` records a retained reverse edge and mutual dependency cycle.
The HIR control removes a type, changes a binding or substitutes another
bound. Every alteration must disable the projection.

The disposable ownership test in `experiment` used 512 roots and
stored {63, 256} both raw and in field x on roots 0 through 255. Read
twice per arm, clearing identities between arms. All four reads matched
`contents_since`, used one representative and visited two pages.
The aggregate held 256 references and the named read 512. This separates
admission counts from page work but cannot predict elapsed time. Remove
the instrumentation before validation. Keep the existing algorithm.

Final commands in the isolated matching index, with evidence under
`~/.cache/briev-proof-1735`:

- `cargo build`, Praetor per affected directory and offline lychee with fragments
- `cargo test -p briev-compiler --lib analysis::verify_bodies`
- `cargo test -p briev-verify`
- `cargo test -p briev-compiler --test verify_report`
- `bash scripts/gate.sh quick`
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`
- `bash scripts/gate.sh full`

Compare build warnings, diagnostic baselines and source hashes. No kernel
addressing, runtime optimization or benchmark change. Kani remains opt-in.

At 17:52 CET the existing SMT encoding test failed because it explicitly
required the false shared atom. Keep the original declaration checks and
require both distinct symbols exactly once in both query builders, plus
rejection of undeclared character-count handles. See `red-shared`.
