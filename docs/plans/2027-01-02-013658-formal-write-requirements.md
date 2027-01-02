# Checked write requirements across arguments

Created 2027-01-02T01:36:58+01:00 Europe/Amsterdam at 8ea16e8a7. Follows
[live versions](2027-01-02-001927-live-versions-and-helper-effects.md).

Extend #351 from a single sequence formal to multiple checked same-type
sequences. Derive a minimum count per formal from every checked store,
compose through resolved calls in argument order, and check actual
versions independently. Compare with specializing the graph per tuple
of arguments, which risks combinatorial expansion. Reject the design
if a swapped or repeated edge can hide an invalid slot or a cycle.
No element, allocation, storage, return-value or purity claim follows.

Keep the verifier rationale, update architecture and roadmap. Probe
mixed lengths, transitive calls, repeated actuals, cycles, aliases and
wrong counts before and after. Compare interpreter and optimized native
results on executable examples. Record build warnings, Praetor deltas,
link checks, focused tests, quick, complementary conformance and full
gates in ~/.cache/briev-formals-0137 against an isolated matching tree.

## 01:41 CET · Baseline and review

Three DeepSeek Flash briefs provided graph code, tests and counterexamples.
The original compiler skipped all 17 probes. Without postconditions, the
interpreter and optimized native code agreed on eight executions. The
first returned one and the other seven returned two, including a false
claim of one (parity.log). A shared callee reached with both orders of
the same arguments must impose both constraints.

Praetor classified a nested traversal of calls and their own arguments
as quadratic. Each argument belongs to a single edge. Give the edge
responsibility for arity and mapping, leaving the graph responsible
for scheduling and cycle rejection. The work scales with the total
number of arguments, without enumerating tuples of actual versions.

## 01:42 CET · Probe results

The new report (green.json) proves seven cases, detects wrong_formal
and declines nine. These include the diamond in both orders with one
short actual, a swapped recursive cycle and a stale alias. The same
diamond succeeds with a sufficiently long repeated argument. The
read-form check uses a representative literal only to establish
which operation applies to the shared type. Every slot requirement
is checked against the corresponding current argument.
