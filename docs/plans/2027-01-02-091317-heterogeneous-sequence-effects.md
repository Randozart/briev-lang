# Independent measures for different sequence types

Created 2027-01-02T09:13:17+01:00 Europe/Amsterdam at f859f3038. Follows
[mixed arguments](2027-01-02-082417-mixed-helper-effects.md).

Extend #351 to helpers mixing sequences of different element types.
Use each binding's checked HIR type and literal, validate every formal
and resolve the terminal receiver independently. Keep positional slot
bounds and reject unknown effects. A short sequence gaining proof from
another argument's length, conflated byte and character counts, or a
stale copy invalidates the approach. Avoid specializing by argument
tuple or relying on the first sequence type.

Keep existing rationale, update architecture and roadmap. Probe baseline
and final reports, compare interpreter and optimized native executions,
check build warnings, Praetor deltas, links, focused tests, quick,
complementary conformance and full in ~/.cache/briev-hetero-0913 on
an isolated matching index. No syntax, layout or optimization changes.

## 09:21 CET · Baseline and disproof

Four DeepSeek Flash briefs supplied flow and graph proposals, probes
and a challenge. Keep iterative per-helper composition. Recursive
specialization on input tuples would revisit shared callees. The
original compiler skipped all 16 cases (red.json). With contracts
removed for execution, the interpreter and optimized native code
agreed in ten cases (parity.log), including the two deliberately false
claims. Both wrong_receiver and wrong_chars returned one.

The first candidate resolved seven cases and detected two violations.
Requiring every replacement list expression to carry its own annotation
lost six report tests (precli), including copy_ok. Use the checked
assignment target for an unannotated list only. A supplied conflicting
annotation still blocks the projection. No fallback to another local
or to the first argument is valid.

## 09:23 CET · Updated candidate

All 26 report tests pass, including the six failures above. updated.json
has eight independent proofs, two violations and six unresolved cases.
The latter cover short lists in either call order, a direct invalid
write, unknown effects and recursion. All ten interpreter and optimized
native results repeated on this build. No assumption about the return
value of a discarded call enters the proof.
