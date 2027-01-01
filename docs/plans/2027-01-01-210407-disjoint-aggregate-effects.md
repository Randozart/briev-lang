# Disjoint aggregate effects and grouped ownership reads

Created 2027-01-01T21:04:07+01:00 Europe/Amsterdam at 46bd6a55e.
Follows [loop measures](2027-01-01-183939-loop-measures-and-slot-costs.md).

For #351, distinguish independent literal collections and checked aliases
by HIR binding identity. Preserve measures through known reads and disjoint
writes, decline unknown call effects and ambiguous replacements. Do not
derive physical storage from source names. Test aliases, shadowing, loop
back edges and false postconditions against a baseline report.

In a disposable build compare grouping repeated cached raw identities
against plain lookup on the two archived roots. Keep slot order and
reference-check every wide answer. A low hit rate, mismatched answer or
lack of repeatable end-to-end benefit rejects adoption. No optimization
is scheduled for production. Retain rationale, update verifier architecture
and roadmap, and keep language semantics unchanged.

Verify focused CLI and library tests, build warnings, Praetor deltas,
offline links, quick gate, conformance and full workspace in a matching
isolated index. Evidence in ~/.cache/briev-aggregate-2104.

## 21:15 CET · Integration

Five DeepSeek Flash briefs covered implementation, controls, grouped
lookups and adversarial reviews. The initial ten CLI declarations all
skipped at 46bd6a55e. The [expanded fixture](../../tests/fixtures/verification_aggregate_measures.bv)
produced seven independent proofs, three concrete violations and six
skips. See red.json and finalprobe.json. Interpreter and optimized LLVM
both returned nine after assigning nine into slot zero of a one-item
list. Indexed assignment can dispatch to SetAt, so use the existing
growable collection admission that excludes custom behavior. Verify
the write occurrence and index as well as receiver, bounds, element and
literal value. No implication about contents or physical sharing follows.

A review questioned mutation before a helper's terminal read. The
existing returned extractor requires a single statement and the
hidden_write control stays skipped. Another suggested an applied string
could enter the indexed path. BodyTypeModel only admits ordinary custom
types as opaque handles and rejects overridden scalar chains. Applied
collections enter solely through the compiler-managed collection gate.
No new type-name or helper-name recognition is needed.

Retain checked local identities for direct copies. Block rebinding
either member after copying, even if a future liveness proof could
establish independence. Accept in-range scalar slot writes because
they preserve count. A different literal local can supply a loop bound
only through its own checked measure. No general write summaries,
dynamic slot proof or interprocedural alias analysis is claimed.

Final commands in the isolated matching index are cargo build,
cargo test -p briev-compiler --lib analysis::verify_bodies,
cargo test -p briev-verify, cargo test -p briev-compiler --test verify_report,
bash scripts/gate.sh quick, complementary nextest conformance_sweep,
bash scripts/gate.sh full, Praetor and offline lychee. No device or
runtime code changes. Kani remains opt-in.

## 21:18 CET · Grouped raw visits

Instrumented disposable release build of 46bd6a55e with that tree's
standard library. Verified the archived de20a868 inputs against the
previous 39-file checksum list. Pin each fresh check to CPU 3. Require
exit zero and exactly OK. Within a single wide read, remember the last
raw slot's cached representative. Skip the contribution call only
when the next raw slot has that same known ID. An uncached raw slot
clears the candidate. Intervening fields still contribute in order
and cannot release identities during a read. No grouping crosses reads.
The raw ID lookup itself remains.

Both modes separately checked every wide result against contents_since.
Each had 7,669 client reads with nine bypasses and 8,480 application
reads with 57 bypasses. Grouping skipped 12,879,163 of 13,150,291 raw
contributions on the client and 18,026,790 of 18,389,777 on the application.
All 32,298 comparisons matched. Then disable reference checks and counters
and alternate control-first and grouped-first pairs. Measure process
wall seconds with Python monotonic time, including startup and shutdown.

| Root | Control seconds | Grouped seconds | Median change |
|---|---|---|---|
| Client | 4.203, 4.268, 4.316, 4.229, 4.231, 4.258 | 4.198, 4.158, 4.138, 4.164, 4.115, 4.138 | 4.245 to 4.148, down 2.3% |
| Application | 6.937, 6.949, 6.999, 6.956, 6.937, 6.929 | 6.840, 6.909, 6.895, 6.912, 6.754, 6.755 | 6.943 to 6.867, down 1.1% |

Both modes carried instrumentation branches. Keep these exploratory
numbers separate from production timings. Next compare separate clean
binaries, exercise representative reuse, epochs, bypass and write
invalidation, and check memory and small inputs before adopting.
The experiment is retained privately as instrument.diff, compare,
results and per-mode logs. No cache code is included in this change.
