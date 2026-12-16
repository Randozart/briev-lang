# Upstream issue triage for #292–299

Created 2026-12-16T12:06:52+01:00 (Europe/Amsterdam). Baseline 5e29ef4be.
Updates [the open-issue execution plan](2026-12-16-093816-open-issue-execution.md).

## Scope

GitHub reported 41 open issues, including eight added since #291.
Four DeepSeek 4.1 Flash workers reviewed the public issue text. Separate
their proposals from tests run against the local compiler. Correct the
#295 documentation row after assembly verification. Keep the remaining
compiler and language work in the existing roadmap with the entry points
below. No GitHub state changes.

## Work and verification

| Issue | Next implementation or decision | Acceptance evidence |
| --- | --- | --- |
| #292 | Improve the bare script-marker diagnostic using the existing script and node forms. An explicit marker remains a language decision. | Current script and node controls run. Plain and formatted scripts get an applicable diagnostic. |
| #293 | Decide when formatting evaluates arguments relative to output. | Pin nested and multiple arguments, once-only evaluation, and early-exit output. |
| #294 | Queue late load and DOMContentLoaded replay through boot and listener installation. | Browser early and late controls preserve seeded state, request handles and exactly-once callbacks. |
| #295 | Use an x86 row that computes the same result and assembles with the emitted register spelling. Document its flag boundary. | Extract the row from the docs and assemble both the x86 and fallback forms. |
| #296 | Diagnose recognizable direct writes omitted from explicit raw clobbers. | Valid listed and missing cases; hidden effects retain the existing explicit contract. |
| #297 | Fix the lower-bound evidence at the range reload. An upper-bound comparison alone does not establish a zero lower bound. | Compile and run negative values with bounds around zero and verify LLVM metadata. |
| #298 | Use the scheduler and target operands for cancellation in shared AST/HIR lowering. | The victim produces no output, an uncancelled control runs, and the sample terminates. |
| #299 | Track visible saves, restores and stack effects. Distinguish proof, trusted effects and unknown effects across opaque regions. | Balanced and unbalanced controls, target and default rows, and unsupported raw effects. |

## Baseline results

The local release CLI reproduced #292's reserved-name diagnostic, #293's
streamed prefix, #297's empty LLVM range, and #298's one-argument cancellation
call. The old #295 row fails Clang assembly. A result-only AT&T `leaq` row
assembles and adds the source registers. It preserves flags, so a caller
that observes flags needs a different row. Browser and contract-lint
recommendations above are still probe designs.

## 2026-12-16 verification

Extracted the corrected `opt_add` directly from the Markdown. The compiler
emitted `leaq (%rax,%rcx), %rax` for x86-64 and `add x0, x0, x1` for the
AArch64 default row. Clang assembled both. The pre-edit x86 row failed
assembly. Probes and worker reviews are in /tmp/briev-upstream-292.RmPmaS.
