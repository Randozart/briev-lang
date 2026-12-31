# Exact ownership page reuse experiment

Created 2026-12-31T20:22:37+01:00 Europe/Amsterdam at 0eef85964.
Related [field traffic](2026-12-31-185910-verification-and-field-reads.md).

Test whether avoiding identical input payloads pays for identifying them.
Use a release archive and the same Codebender revision, library, check
arguments and roots as the previous probe. Compare wall time, CPU, peak
RSS, ordered errors and exact solver facts. Interleave controls and trials.
Reject a candidate on any semantic mismatch, inconsistent savings on either
root or disproportionate memory. Alternatives include per-page comparisons,
whole-set sharing and leaving the solver alone. No persistent graph cache.
No changes to generated programs, language contracts or optimization policy.

The system lacks GNU time. Measure individual children with wait4 and a
monotonic timer. Store scripts and evidence in ~/.cache/briev-pages-2022.
Use the full runtime matrix before and after any production optimization.
Keep research instrumentation outside the checkout. Update the roadmap
and architecture evidence, retaining existing rationale. Check diff and
links for research. For compiler changes require differential controls,
build, Praetor, quick, complementary conformance and full gates before push.

## 20:35 CET — Release experiment design

Briev 0eef85964, Codebender de20a8687bdf979c533e05f7238f3d354fc62aae,
rustc 1.94.1, Xeon E5-2697A v4. Two independent DeepSeek Flash reviews
suggested checking exact coverage separately from allocation identity.
Build each archive with cargo build --release --bin brievc. Run each
compiler from the unchanged control directory with BRIEV_HOME pointing
there, check the absolute src/client.bv or src/codebender.bv and supply
the same absolute lib directory with --stdlib-path.

* Base is the unmodified release compiler.
* Inline keeps the dense OR in a build with optional auditing and a
  once-per-wide-read switch. This controls for instrumentation and
  differences in the resulting machine code.
* Sub uses that same binary. Skip the OR when all four source words
  contain no bits absent from the corresponding accumulator words.
* Arc stores each four-word page behind a shared pointer. The first
  contributor supplies the page. Test pointer identity, equality and
  exact containment before copying on mutation. Sparse merges use
  the same checks. All mutators preserve isolation. No interning.

Outside timing, replay every wide read into an independent zeroed
bitmap with four unconditional word ORs. Compare ordered nonempty
pages and population. Compare the resulting graph dumps byte for byte
across inline, sub and Arc, including points, memory (raw, fields, all
and epochs), constants, inexact flags, escapes and the initializer
decision with ordered errors. A positive read count, solve and decision
are required per input. The standalone set suite covers sparse high IDs,
partial and complete subtraction, pending order, copies, duplicate inputs,
independent equal allocations and changes after cloning. Five tests passed
per experimental build with auditing both disabled and enabled.

## Wide reads across all transfer classes

Count each input page against its index in this read immediately before
merging. Equal includes the same-address subset, measured against the
first contributor while the accumulated value still equals that page.
Strict subsets omit some known bits and add none. Growth excludes first
contributors. These totals include ordinary loads as well as field loads,
so they exceed the earlier field-only counts.

| Root | Reads | First | Equal | Of equal, same address in Arc | Strict subset | Growth |
|---|---:|---:|---:|---:|---:|---:|
| client | 7,669 | 497,736 | 1,447,429,647 | 16,829,644 | 42,610,120 | 12,333 |
| codebender | 8,480 | 717,272 | 2,662,368,128 | 39,846,646 | 77,036,448 | 16,238 |

## 20:43 CET — Decision

Keep the existing dense read. All six audits and 16 timed checks exited
successfully with exactly OK on stdout. All 16,149 reads per variant
matched the reference. Both sets of graph comparisons were byte-identical.
Both initializer decisions reported no escape and empty error lists.
This does not exercise ordering of multiple nonempty diagnostics.

Run client then application for each arm, base → inline → sub → Arc,
then reverse the arms. Each cell gives forward / reverse measurements
from separate processes. Audits were disabled throughout timing.

| Root | Arm | Wall s | CPU s | Peak RSS KiB |
|---|---|---:|---:|---:|
| client | Base | 9.614 / 10.085 | 9.565 / 10.043 | 392020 / 393872 |
| client | Inline | 9.372 / 9.563 | 9.339 / 9.528 | 392940 / 395172 |
| client | Sub | 10.588 / 10.314 | 10.549 / 10.270 | 392488 / 392448 |
| client | Arc | 15.598 / 15.730 | 15.535 / 15.666 | 396680 / 397440 |
| codebender | Base | 16.987 / 18.008 | 16.917 / 17.926 | 507452 / 507508 |
| codebender | Inline | 17.201 / 17.920 | 17.134 / 17.855 | 506748 / 506500 |
| codebender | Sub | 18.383 / 18.926 | 18.313 / 18.849 | 506848 / 505960 |
| codebender | Arc | 37.423 / 38.522 | 37.258 / 38.365 | 569740 / 570692 |

Equal contents accounted for 97.11% and 97.16% of visits. Identity
accounted for only 1.13% and 1.45%. Both alternatives still visit every
page. Sub still reads the words to prove coverage. Arc adds indirection
and changes mutation costs across the solver. This test cannot separate
those costs. Both alternatives lost on both inputs in both orders, and
Arc also increased application peak RSS by roughly 62 MiB. Two samples
per arm on a shared host support rejection here, with limited precision.
These are compiler check times. No application runtime claim follows.

Next measure how many complete raw and field sets are equal within
each wide read and how often the same sets change between reads.
Group by exact ordered pages and length in an offline probe. Count the
pages avoidable if the first occurrence of each set were sufficient.
Charge the cost of establishing and maintaining any identity in a
separate timed trial only if the upper bound warrants it. A mutation
must invalidate identity before reuse. Preserve slot selection, epoch
filtering and sparse fallback. Include nonempty foreign errors in future
acceptance checks. This result leaves whole-set reuse an open question.

Research only. No compiler edits or runtime matrix. Check the staged
diff and offline links with fragments before committing.
