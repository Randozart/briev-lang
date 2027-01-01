# Checked getter obligations and small-check attribution

Created 2027-01-01T01:06:35+01:00 Europe/Amsterdam on bfc391315.
Follow [field lookup measurements](2026-12-31-233751-wide-ownership-attribution.md)
and [projection safety](2026-12-31-225307-checked-projection-batch.md).

Use checked declaration and parameter identities to discharge a getter
entry condition under the actual caller facts before scalar substitution.
Keep unknown entry obligations unproved. Test stronger and unrelated
guards, ambiguity, watchdog exclusion and a false postcondition. Avoid
assuming a callee contract or synthesizing a stronger caller contract.
Preserve existing rationale, update proof architecture and roadmap.
Separate small-check process time from in-process checking and narrow
storage work in disposable release builds. Reject a solver explanation
if the small input never executes the changed path. No performance edit
without a separate controlled trial and matrix. Run focused tests,
build, Praetor, quick, conformance, full and link checks. Evidence in
~/.cache/briev-guard-0106.

## 2027-01-01 01:15 CET · Decisions and evidence

Six DeepSeek Flash assignments covered proof design, binding resolution,
CLI controls, measurement design and two independent reviews. Integrated
the supported subset in the existing projection and interval modules.
The checked target, owner, parameter occurrence and scalar field must
agree. Restrict admission to an unchanged one-statement return. Replay
the entry before substitution with the signed 64-bit interval model and
retain exact disequalities. Leave watchdogs and unsupported guards unknown.
The AST scalar rewrite remains private. No language or lowering change.

At bfc391315 the CLI accepted a forwarding declaration promising zero
under a field greater than five because the getter required a positive
field and the proof was skipped. The candidate rejects that postcondition,
proves the honest caller and skips a caller allowing zero. The existing
mixed evidence fixture returned failure as expected on both builds with
byte-identical JSON. A separate global with the same field type does not
authorize substitution. Exercise these controls with the verify_report
integration suite. Use the standard quick, complementary conformance and
full gates before publication. Compare Praetor against 149 existing HIR
and 35 verifier diagnostics.

### One-node attribution

Compare instrumented release copies of 1cad93b9f and bfc391315 with a
shared working directory and standard library. The source was
`node run [beginprogram][true] { endprogram 0; }`. Pin each series to
one CPU. Alternate order, discard two warmup pairs per mode, then run
64 fresh pairs and ten pairs of 12 checks in one process. Require one
OK and one counter record per check. Measure wall time around the CLI
and inner time around check_source_with_options. Warm numbers use the
median of calls 2 through 12 per process. All times below are ms.

| CPU | Fresh wall old → new | Paired wall median [Q1, Q3] | Inner old → new | Outside old → new | Warm inner old → new |
|---|---|---|---|---|---|
| 12 | 54.063 → 53.852 | −0.148 [−4.882, 3.517] | 50.589 → 50.504 | 3.284 → 3.258 | 44.550 → 44.619 |
| 9 | 53.798 → 53.075 | −0.123 [−8.272, 7.242] | 50.414 → 49.781 | 3.178 → 3.117 | 41.914 → 44.770 |

All 736 measured checks recorded zero narrow and wide reads on the
calling thread. Two ring_buffer checks per build each recorded 625 narrow
and 124 wide reads. This rules out direct cost in those calls on that
thread. Outside time includes file handling, pipes and teardown along
with startup. Host contention and wide paired spreads prevent resolving
the earlier 0.3–0.4 ms difference. No production speed change. Reprofile
the two large roots next.
