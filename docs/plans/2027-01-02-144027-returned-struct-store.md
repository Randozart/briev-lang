# Returned aggregates in object fields (#356)

Created 2027-01-02T14:40:27+01:00 Europe/Amsterdam at 5514ba0de. Related to
[layout contracts](../architecture/layout-contracts.md).

The reported example emits a handle as a pointer store. Compare construction
and member assignment against the checked destination. A pointer cast alone
would overwrite only one field. Reuse the aggregate image store and preserve
the scalar, packed, atomic and pointer paths. Check the original fixture,
a multi-field nonzero-offset update and both emission modes at O0 and O3.
The hypothesis fails if the destination actually holds a handle or post-write
reads disagree. Scope diagnostic traces to the instruction's function and
test repeated register names and unavailable locations.

Update rationale comments, layout contracts, BUGS and roadmap. No syntax
change. Compare build warnings and Praetor against the parent. Run focused
tests, width census, quick, complementary conformance, full workspace and
link checks. Keep logs under ~/.cache/briev-356-1439.

## 2027-01-02 14:44 CET · reproduction and decision

The rebuilt parent failed at line 4201 and cited an unrelated definition at
267. The second fixture failed at 4202. Construction already copied 16 bytes.
Share that copy alone, keeping ordinary pointer representation and enum
ownership decisions intact. The original executable printed new after this
change. Repeat it with the factored store and verify both wasm32 modules.

## 2027-01-02 15:14 CET · parallel PR #357

The upstream review after f4c15a67e identified a concurrent implementation
of the same copy. Its mixed string and integer golden test passed against
main. Merge the contributor history and test, retaining the already checked
implementation and single bug entry with both test links. Require identical
compiler sources, run the golden test, links, quick, conformance and full.
