# Guarded tail returns

LLVM statement emission tracks whether a terminal recursive call emitted a
tail-loop backedge. That state belongs to the emitted path. A guarded body can
take the backedge while its false continuation reaches later terminal calls.
At the guarded merge, reset both termination and backedge state before emitting
the continuation. Otherwise the later call's return is suppressed and the
function receives a default zero return.

The regression uses a guarded recursive call followed by a distinct terminal
call on wasm32. This is the shape that made float digit extraction return zero
and caused recommendation cards to display `0 / 5 predicted` for valid scores.

## 2026-12-18 — statement-level match tails

`match` is parsed as an expression statement (`Statement::Expression(Expr::Match)`),
so explicit `term self(...)` exits inside its arms were previously invisible
to the tail analysis. The AST and HIR tail plans (and `hir::tail_calls`) now
walk statement-position match/if expressions and count only their explicit
`term` exits; a discarded bare arm value is not treated as a tail position.
`json_parse_core` consequently lowers to one loop instead of 13 recursive
self-calls. Regression: `webstack_statement_match_tail_recursion_loops_without_stack_growth`.
