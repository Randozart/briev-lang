# Live sequence versions and nested helper effects

Created 2027-01-02T00:19:27+01:00 Europe/Amsterdam at 17d790817. Follows
[alias lifetimes](2027-01-01-230940-alias-lifetimes-and-grouped-reads.md).

For #351, distinguish a binding replacement from a mutation of the old
value. Probe live copies with the interpreter and optimized native code
before allowing independent count witnesses. Disagreement blocks promotion.
Use checked HIR identities, preserve ordinary binding semantics, reject
uncertain operations and loop-carried replacements. Compose helper writes
and discarded calls against the actual argument, declining cycles, unknown
effects and invalid slots. Avoid inferring purity from call names or
reusing a result as a state fact.

Keep the verifier rationale, update architecture and roadmap, and exercise
old and new versions, wrong counts, bounds, forwarding and recursion.
Record baseline failures and parity, build warnings, Praetor deltas, link
checks, focused tests, quick, complementary conformance and full results
outside the checkout in ~/.cache/briev-versions-0019. No change to syntax,
layout, production caching or runtime optimization.

## 00:25 CET · Evidence and limits

Three DeepSeek V4.1 Flash briefs proposed binding snapshots, iterative
helper traversal and adversarial cases. Use separate active and proved
sets scoped to a single actual argument. Keep the existing read check
for simple forwarders. Decline arbitrary discarded inputs inside helpers.
Replacing the last-use veto removes the extra whole-body walk.

In the combined 23-case probe at the baseline, five obligations proved,
three failed and fifteen skipped (red.json). With the change, nine proved,
six failed and eight skipped (green.json). The new cases exercise a shared
callee through multiple edges, a cycle, an effectful nested store, copy
assignment, and the same slot on opposite sides of a replacement.

With contracts stripped for execution, the interpreter and optimized
native LLVM agreed on all seven probes. In order, stale_alias,
replace_alias, live_bound, live_third, copied_again, old_slot and
nested_wrong returned 2, 2, 1, 1, 3, 2 and 2. See parity.log.
Counts alone grant no authority over contents, successful allocation,
shared writes across different arguments or loop-carried versions.
