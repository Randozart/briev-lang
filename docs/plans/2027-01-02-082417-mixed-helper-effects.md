# Mixed helper arguments and checked sequence effects

Created 2027-01-02T08:24:17+01:00 Europe/Amsterdam at 5d99ec4a7. Follows
[formal bounds](2027-01-02-013658-formal-write-requirements.md).

For #351 admit tracked sequences together with checked scalar inputs
in discarded calls. Preserve each formal's type, identity and required
count through direct forwarding. Allow scalar data as stored values
when evaluation and type are checked. Never infer index bounds from
mere scalar type or ignore evaluation of an unused argument. Reject
if swapping positions, forwarding unknowns or reusing a callee can
launder a bad write. Prefer composable summaries over enumerating
argument combinations. No syntax, layout or optimization changes.

Preserve existing rationale, update verifier architecture and roadmap.
Compare baseline reports and interpreter versus optimized native on
mixed calls. Run focused report, verifier and body tests, build warning
and Praetor comparisons, link checks, quick, complementary conformance
and full gates in ~/.cache/briev-mixed-0824 on a matching isolated tree.

## 08:29 CET · Probe and review

Three DeepSeek Flash briefs supplied the implementation proposal,
adversarial cases and a soundness review. The baseline skipped all
15 original probes. On eight examples stripped of postconditions,
the interpreter and optimized native code agreed on 2, 2, 1, 1, 2,
1, 1 and 2 in parity.log order. The fourth claim incorrectly expects
two. Preserve argument order and check scalar evaluation even when
the callee ignores it. A scalar formal supplies data, never a proof
of a slot bound.

Praetor flagged the six inputs to the shared store check. Pass the
checked assignment statement intact and destructure it once in the
validator. Keep both local and formal scalar provenance checks.

## 08:32 CET · Results before final gates

The original 15 cases now have seven independent proofs, one violation
and seven skips. The expanded fixture also proves a tracked scalar
copy through a direct store and a helper, and declines an unchecked
overwrite. All eight parity results repeated on the updated build.
The scope remains one tracked sequence type per traversal, with checked
scalar arguments in any position. General effect summaries remain open.
