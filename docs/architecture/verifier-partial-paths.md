# Refutation with incomplete body coverage

`verify_body` keeps the original admission failure when checking an incomplete
body. Only a feasible violation can replace that skip. This rule applies to
body obligations, not to summary construction: a partial body cannot provide
a caller with a value summary.

For a call with no value summary or intrinsic model, `verify/partial.rs`
stops the containing statement's continuation using the walker's non-returning
`Halt`. It never chooses an unknown result. A missing guard blocks both possible
outcomes, while a blocked statement inside a guarded block leaves the untaken
branch intact. In a first-match table, a blocked guard consumes the remaining
unmatched paths, not paths already selected by earlier arms.

The projected body must still pass admission, contract and sort checks, and
inlining. The ordinary path walker and feasibility checks then apply. The
projection is deliberately conservative: it does not split expressions on
short-circuit operators and cannot establish a proof even if a blocked call
is unreachable. Any new path-local blocker must preserve the same invariant:
every return retained by the projection must be a return of the original body
under the same path conditions.
