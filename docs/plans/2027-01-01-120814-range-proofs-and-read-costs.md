# Checked integer ranges and ownership read costs

Created 2027-01-01T12:08:14+01:00 Europe/Amsterdam at 43ac6ae64.
Follow [literal patterns and page traversal](2027-01-01-110305-literal-patterns-and-page-cursors.md).

Compare interpreter and native behavior at both endpoints, equal and
descending bounds, guards and overlap. Only project agreeing cases.
Use direct bounds on checked word literals to avoid overflow at the
maximum. Require both witnesses and preserve the wildcard fallback.
Pin rejected patterns and false claims. Update verifier rationale, HIR
authority, bugs and roadmap. No grammar change.

Measure raw selection, field and identity probes and union costs on the
two archived Codebender roots with complete reference checks. Separate
instrumentation overhead from evidence. Reject a claim of dominance
without repeatable results on both roots. This is diagnostic work only.
No production performance or codegen change is planned.

Verify focused CLI and library tests, mixed fixture, native LLVM,
build warning delta, Praetor, links, quick, complementary conformance
and full workspace. Evidence in ~/.cache/briev-ranges-1207.

## 2027-01-01 · Additional boundary probe

A DeepSeek reviewer identified the possibility that the parser accepts
nonliteral endpoints. Native execution of classify(2, 3) with pattern
1..high returned seven. The reference matcher only examines literal
values. Check the same program in the interpreter before extending
any nonliteral admission. This is a separate language decision.

## 2027-01-01 · Literal range decision

The nonliteral probe returned zero under the reference interpreter
and seven from optimized LLVM. Keep these endpoints outside projection.
For decimal integers, the interpreter and native code both returned
39 for the combined endpoint, ordering and empty interval fixture.
The optimized module verified and returned 39 as well. Use direct
signed comparisons without incrementing the inclusive upper endpoint.

Four DeepSeek V4.1 Flash briefs contributed the shared literal check,
CLI cases, an independent endpoint audit and the split profile design.
The baseline CLI test failed with skipped for open_edge. Local validation
proved the valid open, guarded, empty and maximum cases and reported
both false endpoint claims as unproven. Forged endpoint values, wrong
or absent types and a flipped range kind declined projection. All 94
focused library, 18 report and two differential tests passed. The mixed
evidence fixture kept its failing exit and byte-identical JSON.

## 2027-01-01T12:16:55+01:00 Europe/Amsterdam · Approved dynamic bounds

The author approved runtime expressions for both endpoints. This
supersedes the earlier no-grammar-change scope for documentation.
Record the rule in SPEC §11.3, reconcile exhaustiveness, and mark the
implementation gap in the roadmap. Keep ordinary effect restrictions.
No additional endpoint-only purity rule was settled. Check links and
probe the normative example against the current parser. Keep syntax
and execution support distinct from the literal proof implemented here.

The normative example with low..high failed current parsing at the
first range operator (expected FatArrow). The variable-bound cases
are staged under [SPEC §11.3.1](../../spec/SPEC.md#1131-dynamic-range-patterns).
The author approved runtime bounds after the initial literal-only work.
The compiler must preserve each reached evaluation and may exploit
proven coverage. This batch does not claim general dynamic execution.

## 2027-01-01 · Ownership profile

Use the previous two archived Codebender roots with verified checksums.
A disposable release build of 43ac6ae64 ran three fresh processes
per mode and root, pinned to CPU 3, reversing mode order on round two.
Every check required OK and compared every wide result with
contents_since outside the timed interval. All 96,894 comparisons
matched. The two roots exercised 9 and 57 fallback reads per run.

Measure the original streaming loop against a split loop in the same
binary. Start after cache setup and stop after fallback, before logging.
In split mode collect selected slots, then collect contributing references
in order, stopping at bypass, then perform read_union. Time the three
loops separately. Selection includes raw slots, epoch checks and field
presence. Contribution includes source lookups, exact identity checks,
admission and duplicate suppression. Union includes dense scratch,
accumulation and extraction. Retry measures the complete reference
fallback. No per-slot clocks. Report independent medians of totals
in milliseconds across three runs. They need not sum to the median
elapsed time. Allocation, instrumentation and destruction add overhead.

| Root | Wide reads | Streaming | Split | Selection | Contribution | Union | Retry |
|---|---:|---:|---:|---:|---:|---:|---:|
| Client | 7,669 | 1525.18 | 1637.13 | 590.52 | 960.85 | 63.82 | 2.86 |
| Application | 8,480 | 2359.20 | 2564.05 | 849.55 | 1582.76 | 96.07 | 17.55 |

The split introduced about 7–9% elapsed overhead and can select beyond
a bypass point. It changes locality and includes buffer writes. Treat
the ranking as diagnostic. Contribution exceeded selection in all six
split runs, even excluding retries. Named reads without retries account
for 860 and 1,397 ms of the contribution totals. These include raw
slots too. Separate raw, positive field and aggregate identity work
before attributing the result to a specific map or changing storage.
No optimization or end-to-end speed claim follows from this experiment.
