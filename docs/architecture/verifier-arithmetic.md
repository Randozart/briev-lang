# Verifier integer arithmetic

The body prover's symbolic evaluator and `eval_symbolic_expr` share the
constant-word fold in `briev-verify/src/const_eval.rs`. Addition, subtraction
and multiplication use wrapping i64 arithmetic, matching
`src/interpreter/eval.rs` and the 64-bit
`bvadd`/`bvsub`/`bvmul` encoding in `briev-verify/src/smt.rs`. This contract covers
the verifier's current 64-bit integer model, not arbitrary target word widths.

For symbolic sums and products, order comparisons require evidence
that the mathematical range fits a signed 64-bit word. Check both sum
endpoints and all four product corners. Compare the resulting interval
with the requested limit, including when the constant is on the left.
If an extremum overflows, defer the comparison to bit-vector reasoning
or leave it unproven. Saturating an endpoint can hide a wrapped result.
These checks apply equally to a masked operand plus a constant offset.

With that range evidence, adding a nonnegative amount preserves the
lower bound of the original operand. Multiplying a nonnegative value
preserves that bound when the multiplier is at least one. For example,
`n >= 0` alone cannot establish `n + 1 > 0`. Adding `n < 9223372036854775807`
excludes the wrapping endpoint. A fixed input of signed MAX exposes
the concrete violation. See the [signed order controls](../../tests/fixtures/verification_wrapping_order.bv).

Literal division folds only when `checked_div` succeeds. Zero divisors and
`MIN / -1` remain symbolic rather than panicking or inventing a native result.
This is a local folding rule: SMT bitvector division is total, so retaining a
symbolic division does **not** establish trap safety for the whole body prover.
Native division and remainder require explicit domain obligations before an
exported guarantee can include them.

`briev-verify/tests/arithmetic_boundary.rs` exercises both public evaluators
at wrapping boundaries and checks signed truncating division. The explicit-Z3
`wrapping_addition_cannot_prove_unbounded_monotonicity` regression rejects the
false universal contract `x + 1 > x`, whose counterexample is signed MAX.

A shared constant-word evaluator (`briev-verify/src/const_eval.rs`) gives bound
extraction, symbolic evaluation and SMT encoding one interpretation of fully
constant subtrees. It matches signed 64-bit wrapping addition/subtraction/
multiplication, folds bitwise operations and shift counts in `0..64`, and
returns no value for division/remainder by zero or `MIN / -1`, or for shift
counts outside `0..64`. Keeping those exceptional forms undecidable is
deliberate: the runtime clamp and interpreter mask do not agree there. Source
spellings such as
`mant < 1 << 52` therefore produce the same bounds as their decimal equivalents
in preconditions, guards, postconditions, point pinning and result-bound call
summaries. `briev-verify` unit tests cover the folding boundary, the issue #313
proof shape, constant equality pinning and out-of-range non-proof; the compiler
CLI regression `tests/issue313_const_shift_bounds.rs` compares shifted and
decimal bounds through `--verify-report`.

Kani harnesses call the production fold with arbitrary i64 inputs. Add/sub and
multiply compare with exact i128 arithmetic truncated to 64 bits; the exceptional
division harness checks the two excluded cases. A harness's presence does not
mean it passed: execution results and timeouts are retained in external evidence.

## Native wrapping repair and remaining correspondence obligations

The original general expression emitter used `add nuw nsw`, `sub nsw` and
`mul nsw`; shared integer templates also promised `nsw` for add/sub/mul/neg.
LLVM specifies poison on overflow with these flags
([LLVM Language Reference](https://llvm.org/docs/LangRef.html#add-instruction),
consulted 2026-11-14). At signed MAX, O3 could replace `(x + 1) > x` by true,
contradicting wrapping evaluation. A full Briev executable now reproduces this
failure on the old compiler, rather than only an isolated IR experiment.

General expressions and shared templates now emit ordinary integer add/sub/mul
and negation via ordinary subtraction. The legacy bindings table agrees.
Width selection is unchanged. Existing loop-engine counter flags are a separate
path: this repair neither adds such flags nor proves all counter domains safe.
No-wrap flags require an operation-specific non-overflow premise; they are not
an unconditional property of integer operators.

`tests/integer_wrapping.rs` builds the maintained runtime-input fixture, links the
whole emitted module and runtime at O0/O3, and checks seven input pairs under
both AST and HIR emission. It checks four arithmetic results and three signed
comparisons against Rust wrapping reference operations. The quick gate includes
this regression. Backend unit tests cover shared templates at 8/16/32/64 bits
and ordinary function-expression emission at 64 bits. Those width checks inspect IR;
the native executable regression is x86-64, not a cross-target execution proof.

Division/remainder domains, specialized loop-counter arithmetic, target-width
semantics and Rust/Lean/native refinement remain separate obligations. The
passing native regression repairs the demonstrated failure; it is not a proof
of every lowering or optimization pass.

## Floating integration regressions

The 2026-11-14 Float zero-divisor guard exposed a physical-type boundary: an
integer-spelled literal could be accepted in a Float expression while its
emitted register still needed numeric promotion. The guard was retired on
2026-12-13 when float division became IEEE; the shared promotion adapter it
motivated remains and resolves the promoted operand's actual Float LLVM type.
The language's explicit-cast rule for Int variables is retained. Float64 binary
division/printing regressions cover the declaration ABI and stdout flush
ordering with raw exit. The CLI integration binary runs in the quick gate.
These are native regressions; the Lean integer VC model contains no floating
semantics or precision guarantee. Direct intrinsic division and exceptional
integer division remain separate obligations.

## Source integer division proof obligation (2026-12-23)

SPEC §2.4 now makes a nonzero divisor a compile-time proof obligation for
integer `/` and `%`. The checked frontend discharges it from dominating guards
and contracts, bounded ranges, let equalities, and short-circuit `&&`/`||`
facts; the linear prover also proves a reversed difference nonzero from a strict
order (`lo < hi` gives `hi - lo != 0`). Top-level `const` and `init` initializers
reach the same checked-binding surface as `let`, so they cannot bypass the
obligation. A discharged operation lowers directly and the LLVM backend emits no
2026-12-13 runtime zero-divisor guard. A literal zero or unproven dynamic
divisor is rejected with the missing proof and fix; an explicit `trap` path
remains opt-in. Float `/` stays IEEE-754. Compile-time `$` expression evaluation
returns a division-by-zero diagnostic instead of panicking. This source
obligation is separate from the body prover's conservative literal-domain
restriction and from raw `Div#`/`Rem#` intrinsic use.

## Typed admission and exceptional domains

Body proofs now retain declaration types before helper summarization and loop
obligation extraction. The compiler supplies its resolved type universe and
actual LLVM target width, including profile/triple/layout overrides. Admission
requires standard signed 64-bit word or Boolean semantics. Floating,
unsigned, narrower, structured, unresolved and operator-overridden types are
explicitly skipped. Fixed-width storage metadata must agree with the model even
when the casting graph would fall back to a target-wide integer. Other backends
currently receive no arithmetic model. The [literal projection](../plans/2026-12-31-121319-checked-constants-methods-policies.md)
substitutes unique immutable signed 64-bit decimal and Boolean literals
in scalar reads before admission, summary construction and contract
collection. A negative decimal must fit the model. Projection borrows
unaffected items and retains the original declaration indices. Every
remaining global reference still faces the state-free admission check.
Mutable storage, ambiguous bindings, expressions requiring evaluation,
unsupported scalar types and assignment targets receive no substitution.
A condition table can use literals in wildcard guards and arm bodies.
Unmodelled patterns remain subject to the ordinary admission rules. Scope-aware
admission resolves parameters and locals before globals: parameters shadow
same-named globals throughout the contract and body, a `let` shadows after its
initializer, and the admission walk treats guard, block and foreach bodies as
nested scopes whose bindings do not leak outward.

The standalone `briev_verify::verify::verify_bodies` API admits untyped
mathematical word ASTs. Source consumers must preserve their types and use
`verify_bodies_with_types`, whose resolver declares the actual scalar semantics.
The compiler wrapper resolves metadata instead of matching user type names.
Unrecognized declarations cannot acquire a word proof through a helper summary.

Integer division/remainder are admitted only with a literal divisor other than
zero or minus one. The restriction is conservative: dynamic safe divisions and
some valid minus-one operations are skipped until definedness obligations exist.
SMT bitvector division is total, which cannot by itself establish source/native
exceptional behavior. Generated loop contracts are rechecked at this boundary.

The regressions reproduce two previously accepted Float proofs (a nonzero
increment and cancellation through a Float local). Their f32 rounding
counterexamples demonstrate the missing type boundary; they do not establish
that every optimized native floating path has identical rounding behavior.

A subsequent native probe exposed `Bool + 1`: the typechecker borrowed the
right-hand integer's operator while retaining a Boolean result, and LLVM
returned an i64 sum as i8. Clang rejected that IR even though body verification
reported an identity proof. Resolution now requires the receiver's own declared,
inherited or protocol operator. Explicit cross-type declarations remain valid.
Declared Boolean parameters, locals and results are conservatively skipped by
the word prover until a separate expression/storage model exists. Boolean
literals, comparisons and connectives in contracts remain available.

## Symbolic value and path-fact snapshots

`SymbolicValue::Identifier` denotes an immutable entry atom inside an evaluated
value. `eval_symbolic` already eagerly copies the current symbolic value on
assignment. The production converter in `briev-verify/src/symbolic/snapshot.rs`
therefore consults current bindings only for leaves in the AST expression being
evaluated. Converting a saved symbolic value never follows that mutable map.
The same conversion serves SMT goals, helper summaries and guard/check facts.
Facts are frozen when encountered; an unknown value supplies no fact. Omitting
such a constraint weakens the VC conservatively. Known guards keep only their
feasible branch. The saved-tree depth cap remains eight and rejects oversized
values rather than guessing a free identifier.

The previous transitive substitution certified a copied input as zero after its
source parameter was overwritten. It also corrupted helper summaries. Raw guard
facts could contradict the entry precondition after a write and make an arbitrary
postcondition vacuously SMT-valid. Package and compiler CLI regressions cover these
false proofs, valid copies and known-state branches. A maintained external native
witness returns 7 at input 7 on AST/HIR at O0/O3 while the baseline reports the
false `term == 0` contract proven. Native generation is unchanged by this repair.
Input-dependent SAT counterexamples remain advisory, as in the existing API.

This repair establishes a concrete snapshot discipline, not a universal proof of
the full symbolic executor, recursive AST conversion, bound inference or solver
encoding. The Lean assignment model separately proves that a copied slot survives
an overwrite of its distinct source. Implementation proof attempts and their
bounds/unavailable outcomes are recorded in the dated
[state-snapshot plan](../plans/2026-11-15-132215-symbolic-value-snapshots.md).

The bounded Kani obligation `snapshot_leaf_conversion_is_exact` checks the actual
production leaf converter for arbitrary 64-bit literals, a fixed saved input
atom and Unknown. It reports zero failed checks with all four cover properties
satisfied. A private zero-for-identifier mutant fails the intended assertion.
The harness excludes cleanup of its proof-owned recursive enums; recursive AST
conversion, arbitrary identifier strings, HashMap state transitions and caller
soundness remain outside this proof. The five existing production kernels now
include this narrow obligation; this is not a full symbolic-executor theorem.


## Interval boundaries and feasible violations

The production `verify/interval.rs` kernel represents closed signed-i64 ranges;
`lower > upper` denotes emptiness. Strict restrictions use checked arithmetic:
`x > MAX` and `x < MIN` are empty. Equality/order restrictions are exact;
interior disequalities keep their interval hull and therefore overapproximate.
Literal-left comparisons use `Relation::mirror`, and negated comparisons use
`Relation::negate`. Both adapters share the production proof obligations.

Known inconsistent range facts make the implication vacuous. A fast negative
verdict becomes a hard violation only when its path is feasible. The adapter
first tries a concrete assignment satisfying every supported recorded fact,
then asks Z3 if needed. Unknown feasibility remains advisory. This prevents an
unreachable constant-return branch from refuting a valid contract. These facts
remain snapshots under the assignment discipline above.

Five Kani harnesses check actual production intersection, restriction,
classification, mirroring and negation for arbitrary i64 endpoints, literals and
witnesses. They establish membership/verdict properties without proving the
whole fact extractor, symbolic executor, witness adapter or solver. Together
with the previous five kernels and the SMT byte codec, the discharged production
kernel count is eleven. Deliberate wrapping-endpoint and incorrect-mirror copies
must fail their corresponding obligations. Debug/release API and compiler CLI
regressions cover the adapters. The constructed-false-contract unit fixture now
uses `Expr::Bool(true)` rather than a free identifier spelled `true`; its hard
violation assertion is retained.


Directly tracked field postconditions remain available in the standalone word
AST API. Their sort inference treats a field of a plain variable as a word, but
does not serialize fields into SMT or widen typed source admission. Field reads
use the lexical base name; following its saved entry atom would read another
variable's stale field. Every common assignment invalidates that base's field
entries after reading its RHS, including declaration callers. The field snapshot
regressions preserve latest writes and reject rebound stale values. Structural
equality recursively rejects Unknown, including pointer-identical trees. Field
maps, object alias semantics and these adapters are not covered by the eleven
primitive Kani obligations.


## Contract-call fact timing and scope

The private `verify/calls.rs` lowering phase turns supported contracted calls
into per-occurrence result atoms. It emits their Gate facts at the statement's
execution point, before that statement changes an argument. Gate conversion
freezes values through the shared snapshot converter. A call inside a guarded
body cannot constrain a path that skips that body. The RHS of `&&` contributes
facts only when its rewritten left operand holds; `||` uses its negation. Prefix
paths contain only proof facts, and do not change generated native code.

The prior global-prefix implementation applied future call facts to entry values
and to branches that never executed them. Contradictory assumptions could make
arbitrary postconditions vacuously true. The required `call_fact_scope` API suite
and compiler `verify_report` regressions reject those false proofs and preserve
valid live/saved/nested call results. Result atoms avoid user binding names; a
callee's unrelated identifier cannot become an allowed fact by sharing `call#`.

`contracted_rhs_guard_matches_short_circuit_execution` checks the production
RHS guard constructor for arbitrary Boolean leaves and AND/OR/eager-add cases,
with three cover obligations. Its recursive AST destructors are outside that
harness. The complete lowering, symbolic state transitions and callee body
correctness are separate obligations. Modular declared contracts and source
call-precondition checks remain premises; a Proven caller is not a closed
call-graph or native refinement certificate. Input-dependent SMT SAT results
remain advisory, while the two concrete repaired cases remain hard violations.

## Statement-position condition tables

The parser lowers a no-subject `when { cond => body, ... }` table to
`Statement::Expression(Expr::Match(0, arms))`, so the verifier and every target
share one control-flow representation. Body proof supports the statement-position
subset whose patterns are wildcards, whose non-final arms are guarded and whose
final arm is an unguarded fallback. The path walker forks in source order from
the match-entry state, adds the negated guards of all earlier arms to each later
arm's path, and executes block bodies through the ordinary statement walker.
This preserves first-match semantics, `term` exits and assignments that fall
through the match.

Value-position matches and non-wildcard patterns remain outside the word model
and are reported as explicit skips rather than approximated. The regression
surface is `briev-verify/tests/when_tables.rs` plus the compiler CLI report test
for issue #320.

## Convergent txn loop invariants and length atoms (2026-12-20)

The body prover treats a callable `txn` as the convergent loop described in
SPEC §9.3/§10.5, not as a straight-line function that must satisfy `[post]`
after one pass. For an unannotated loop it first runs the ordinary one-pass
check, so a one-pass exit proves directly and a concrete violation remains a
hard error. If that walk is undecided, it infers candidate relations from the
precondition and exit postcondition (including non-strict weakenings such as
`i < s::Length` -> `i <= s::Length`), keeps only candidates established at
entry and preserved under `I && !post` without assuming the entry precondition
still holds on retries, and runs the existing `_init`/`_preserve` obligations.
This mirrors the `foreach` Houdini filter and does not claim termination without
a variant.

The symbolic evaluator and SMT encoder use separate namespaces for
stored length (`len#`) and character count (`chars#`). The query header
declares the corresponding symbols independently, even on one handle. A length atom whose handle is not a declared
contract parameter/`#Self` still fails closed in contract queries.

For an unannotated convergent `txn` where no invariant can be inferred (or
whose body contains a convergence gate whose retry path is outside the
single-pass walker), the verifier reports an explicit skip naming the loop
limitation rather than a misleading one-pass "could not prove the
postcondition" warning. The full postcondition remains the loop exit condition;
it is never weakened.

## Early returns in loop obligations (2026-12-26)

A `foreach` with an explicit or inferred invariant now keeps its induction
obligations separate from its return paths. `_init` runs the supported prefix
and `_preserve` runs the loop body with every returning statement replaced by a
dead path, so neither continuation obligation assumes a path that already
returned. The range endpoints are snapshotted after the prefix; a loop body that
writes a variable named by the range does not change the frozen bound. Neither
`_preserve` nor `_exit` re-assumes the entry precondition, because the loop may
have mutated a parameter it describes. Reachable `term`/tail returns before the
loop (`<fn>_return_prefix`) and inside its body (`<fn>_return_loop`) are
discharged against the callable's postcondition. The invariant inference filter
uses the same return-stripped and endpoint-frozen paths, so an early return
does not poison candidate selection.

An abstract invariant state can prove a return theorem, but it is not by itself
a concrete counterexample. A failing `_return_loop` VC becomes a hard violation
only when bounded symbolic replay from the executed prefix (16 iterations and
64 paths, failing closed beyond either budget) reaches a failing return;
otherwise the obligation is left unresolved. The prefix itself is replayed from
the precondition rather than assumed, which keeps a weak invariant from
inventing an unobservable `acc == 1` state.

A `txn` or `node` is a convergent loop: `term` ends the current pass and the
body runs again when the postcondition still fails, so pass-end states remain
`_preserve` obligations against the invariant rather than postcondition returns.
Source convergence gates (`[cond];`) can branch back to the loop header before
the postcondition is checked, so they veto loop-obligation proof credit for a
transaction; concrete violations are still reported. The source scan descends
into foreach bodies and expression blocks so a nested gate cannot hide from the
veto.

The obligation bundle is a conjunction. If any obligation is violated, unproven
or skipped, `verify_obligations` withholds the `proven` report entries for its
siblings; a partial set must not be read as a proof of the callable. The
controls live in `tests/pe6_verify_return_coverage.rs` and
`tests/pe6_verify_loop_entry.rs` (explicit and inferred early-return
refutations, valid early returns, unsupported returns, condition tables, gated
transactions, prefix mutation, written parameters, snapshot bounds, and the
weak-invariant non-counterexample).

## Independent returns in partially supported definitions

After declaration and scalar admission, an unsupported statement can
block a path without affecting a previously returned value. When ordinary
verification skips a definition, replay its independent paths to look for
a feasible counterexample. An unsupported operation ends that continuation
in the private replay. A supported guard retains both its true and false
constraints. An unknown table guard blocks the remaining alternatives.
A process exit contributes no callable result.

The replay uses the ordinary contract, sort, inlining and feasibility
checks. Only a violation can replace the original skip. Generated loop
obligations and transaction convergence retain their own rules. See
[issue #339 and the controls](../plans/2026-12-31-092120-independent-return-obligations.md).

## Call-site linear deduction

The [call-site checker](../plans/2026-12-31-095913-graph-edit-profile-hir.md) uses checked i128 arithmetic
internally for integer linear bounds. A missing graph path has no weight.
Facts and goals use the same directed edge conversion. An equality goal
requires both directions, and a goal with no representable requirements
cannot succeed by vacuous agreement. Only exact path sums participate in
closure. An overflowing path leaves other paths available.

Elimination requires exact scaling and addition of every coefficient and
right-hand side. An unrepresentable elimination cannot establish infeasibility.
When reversing a fact fails, any independently representable direction
remains usable. These constraints govern proof bookkeeping only. They
do not establish equivalence between mathematical integers and arbitrary
machine arithmetic.

## Body proof evidence and checked projections

The driver accepts `brievc build file.bv --llvm --verify-bodies --verify-report report.json`.
The original four verdict arrays and summary remain available. The added
`declarations` array groups reported obligations under their actual parent.
Use `complete` for the whole declaration. A missing sibling in an incomplete
group carries no positive evidence. The legacy arrays suppress successful
siblings when another obligation fails.

Each declaration has an opaque `id`, a resolved `name`, a logical `module`
and an `obligations` array with IDs, names and verdicts. The resolver captures
module paths relative to the root directory where possible and otherwise
uses the import specifier. Missing attribution is null and duplicate names
can be ambiguous. IDs include the checked unit's item position. They survive
relocation of the same relative import tree but can change after source edits.

The [evidence collector](../../briev-verify/src/verify/evidence.rs) records
the ordered synthetic postcondition gates in `facts`. Each has a callee,
target declaration ID when unique, substituted fact and replay status.
It replays the body with one more gate removed, retaining the original
result atoms, source guards and order. The cumulative process prevents two
identical facts from each being dismissed in reliance on the other.

- `unused` means the complete proof survived removal.
- `retained` means the verifier reported an unproven or violated obligation
  without the fact. This measures dependence of this proof procedure in
  this order. A solver timeout can also prevent discharge.
- `unknown` covers incomplete original proofs, skipped replays and mismatched
  fact sequences. No inference of mathematical necessity follows from a failed replay.

Each declaration lists incoming `reverse_edges` by caller ID, zero-based
fact index and replay status. Exclude unused facts and ambiguous targets.
The additive `diagnostics` array identifies reachable dependency cycles
with `proof.dependency_cycle`, the reporting declaration ID and the target
of the back edge. A cycle supplies no evidence of induction or termination.

[Direct induction](../plans/2027-01-02-173123-checked-recursion.md)
checks a single recursive definition against its original body before
accepting any self fact. Each guard must return one value. Check the
postcondition with that value substituted under entry, all earlier guards
false and this guard true. On the remaining path require a final call to
the same definition, with all parameters identical except one signed
64-bit word advanced by a positive literal through addition or subtraction.
Require both the substituted precondition and strict signed progress in
that direction. A finite ordered word cannot advance strictly forever.
A step through either signed endpoint fails the bitvector comparison.
No potentially overflowing distance is computed.

The result predicate refers only to the returned word. A tail return
therefore transfers it unchanged. The solver must discharge every query.
The report adds an `induction` object only on success. Its
`partial_correctness` and `termination` fields both read `proven`.
This establishes mathematical termination under the entry condition,
with no physical stack or allocation guarantee. Other cycles retain
ordinary dependency diagnostics.

For refutation, replay the first guarded return with zero and minus one
on up to six trailing argument positions, zero on earlier words and
empty handles. Require concrete entry, guard, return and contradictory
postcondition. A later opaque call cannot change that exit. Failure to
find a witness never establishes validity. See the [executable controls](../../tests/fixtures/verification_recursive_returns.bv).

Following retained edges produces `unresolved` IDs. A complete proof is
`independent` if this traversal discharges all dependencies, `conditional`
if it reaches incomplete bodies, and `unknown` on cycles, ambiguous targets
or uncertain replay. Incomplete declarations are unknown. This graph concerns
modular postcondition assumptions. Pure value substitution and ordinary
calls without a synthetic gate do not add edges. Reporting has no authority
to change verification outcomes.

| Supported read | Evidence | Exclusions |
|---|---|---|
| Boolean helper | Parameter-only summary retaining literals, comparisons, negation, conjunction and disjunction in snapshots. Arguments are substituted before path checking. | Unresolved helpers, unsupported operands even on lazy paths, unmodelled effects and recursion do not supply summaries. |
| Range endpoint | Direct stored length of a unique opaque handle parameter in the checked signature. The existing range machinery freezes bounds for entry, iteration, exit and early returns. | Rebinding, shadowing, possible alias writes, methods, calls and complex bases veto the new proof. Compound bounds retain wrapping arithmetic. |
| Scalar field | One ordinary object slot resolving to a signed 64-bit word. Direct read or one direct forwarding call to a unique matching getter with a discharged entry and no watchdog. | Custom behavior, constrained layouts, generics, writes, aliases and other aggregate operations stay outside this projection. No fixed physical offset is assumed. |
| Collection count | A growable compiler-managed parameter or local initialized with an empty list or integer, Boolean, character or byte literals, read through `Count#()`. | Fixed storage, user operators, escapes and unverified mutation invalidate this model. |
| String measures | Exact standard UTF-8 literals, checked concatenations and contiguous byte slices. Count bytes for `::Length` and Unicode scalars for `CharCount#`. | No decoding assumption for unknown bytes or partial scalars. |

For a read-only first collection parameter, replace each checked `Count#()`
read of that binding in the body and contracts with the same private signed
word. Admit zero through the signed maximum; never assume that adding one
fits. This requires the 64-bit `Int` model, an `Int` result, and only `Int`
parameters after the collection. The element may be a record: its contents
are never projected. Reject shadowing, watchdogs, calls, collection writes
and escapes. Half-open `foreach` ranges use the ordinary loop obligations,
including separate early returns. A literal equality for the upper bound
can be proposed as an invariant (not assumed at exit): the prefix and step
must establish it. This covers a known empty range as well as a symbolic
traversal. An index inequality is not evidence that an element was loaded.

For literal-backed locals, update the count only on normal completion of a
compiler-scaffolded insertion of a checked scalar or a discarded extraction
from a nonempty collection. Check the resulting range. Reject resize through
a view or while another binding shares the original storage. A contiguous
slice with literal or omitted endpoints requires `0 <= start <= end <= count`;
its count is `end - start`. Strides and unknown endpoints are unsupported.
No rule proves allocation success or a write's payload. See the
[CLI controls](../../tests/fixtures/verification_collection_counts.bv), including
`wrong_append`: appending one element to `[]` returns count 1, not 0.

Both literal projections allow intervening discarded calls on tracked
bindings. Resolve a unique definition at every step. Require trivial
contracts, no watchdog and an acyclic graph of checked operations.
Check local effects separately from each forwarded edge.
A checked terminal measure supplies its own read witness because general
method dispatch has unknown effects. This proves no call result, allocation
success or equality of sequence contents. [Call controls](../../tests/fixtures/verification_measures.bv).

For a straight-line assignment of another supported literal to the
same checked local, recompute its measure and discard the old fact.
The assignment target supplies the collection type when the list
expression has no annotation. A conflicting annotation blocks the proof.
Separate signed-word and Boolean locals may be initialized and assigned
same-type literals or checked scalar copies. Each write must resolve to the recorded local
declaration.

Track each sequence local by its HIR declaration key and exact checked type. A
fresh literal gives the binding a version with a checked measure. Copy
the source version on declaration or straight-line assignment. Read the
right-hand side before updating only the target. For example, after
copying a pair from `a` into `b`, replacing `a` with a singleton leaves
slot one valid on `b` and invalid on `a`. Both bindings may remain live.
Select the final measure from the actual return receiver. This tracks
logical values independently of whether storage is shared. It grants
no facts about element contents or addresses.

An indexed assignment through a tracked collection preserves its count
when the compiler supplies the growable collection writer, the checked
target has the element type, the index is a nonnegative signed-word
literal below the current count and the value is a matching signed-word
or Boolean literal, tracked scalar local or checked scalar parameter.
The proof covers only the count. Custom writers, unknown indices and
unchecked computations stay outside the projection.
See [aggregate controls](../../tests/fixtures/verification_aggregate_measures.bv).

A discarded helper may take tracked sequences of different types
alongside signed 64-bit words and Booleans in any position. Resolve
the writer from the indexed base and its element type. At each call
edge, check the exact type of every argument against its own formal.
A helper writing `flags[1]` still requires two Booleans even if another
parameter supplies a longer integer list.

Keep collection slots separate from validated UTF-8 text. The receiver
and operation together select the measure at each use. For example,
the same `"é"` yields two bytes for `::Length` and one character for
`CharCount#`. Neither result can discharge a collection slot bound.
Resolve the receiver separately for a loop bound, a helper's terminal
read and the enclosing return.
[Different sequence types](../../tests/fixtures/verification_heterogeneous_sequences.bv).

On successful return, [exact text observations](../../tests/fixtures/verification_text.bv)
can also yield a Boolean or byte on the signed 64-bit model. Checked HIR
retains a matching result type after rewriting text addition to concatenation.
Track immutable versions by binding through assignments and aliases. Share
contiguous bounds checks with collections, then require both byte endpoints
to lie on UTF-8 scalar boundaries. Compare all bytes including embedded zeros
for equality or inequality. A slice compared with a literal can therefore
prove a prefix or suffix. Equal lengths alone supply no equality evidence.

Accept a one-byte `Load#` from `StringData#` directly or through one checked
word bitcast with an optional nonnegative literal offset strictly below
the byte length. No terminator, allocator success or numerical address is
assumed. An unknown call or possible alias write stops the projection.
Only proven preserving operations let the version survive. Mutable buffers
retain their separate slot rules. Limit each observation to 64 recursive
levels per expression and 1 MiB cumulative text materialization across
the flow. Exceeding either limit drops the projection.

A helper may mix checked stores with discarded calls on its parameters,
then return an inert literal, a parameter's measure or another direct
call. Resolve each callee through checked HIR and require an unconstrained
helper without a watchdog. Rebinding inside the helper, unknown right-hand
sides and early returns remain ineligible.

A scalar argument can be a matching literal or a local initialized and
updated only from such literals or tracked scalar copies. Nested helpers
can forward their own matching parameters or supply literals. Resolve
each identifier by HIR binding and check the exact type at either end
of every call edge. Scalar positions cannot carry slot requirements.
For example, `x[1] = v` can preserve count with a checked scalar `v`.
The same evidence cannot establish that `x[v] = 1` is in bounds.
Decline unknown expressions even in ignored positions.
[Mixed argument controls](../../tests/fixtures/verification_mixed_arguments.bv).

Derive the minimum count required by each sequence parameter. A store at
slot `i` requires at least `i + 1` elements on the parameter it writes.
For example, writing `x[0]` and `y[1]` requires counts of at least
`(1, 2)`. A wrapper forwarding `(y, x)` requires `(2, 1)`. Passing
`(x, x)` requires two elements on `x` because both writes preserve
the count. Combine all requirements on the same formal by maximum.

Visit helpers iteratively, rejecting cycles. Reuse a completed vector
of requirements within the traversal, applying it separately at every
call edge. At the outer call, compare every tracked argument's current
count against its own requirement. Even an unused parameter needs a
tracked argument so an effectful expression cannot slip through.
A helper returning seven after two writes says nothing about whether
the collection has seven elements.
[Multi-argument controls](../../tests/fixtures/verification_formal_writes.bv).
[Lifetime and helper controls](../../tests/fixtures/verification_alias_lifetimes.bv).

A half-open range over nonnegative integer literals may also use a
checked measure of any tracked sequence as its upper bound. Prove each
loop body preserves the observed version by checking every statement,
recursively including nested loops. Discarded helper calls, separate scalar writes and the checked
indexed assignments above qualify inside loops.
Reject early exits, unknown calls, other bounds and replacements on
a back edge. No trip count or helper result is needed.

Separately, when a definition returns a signed-word or Boolean parameter
directly, discarded nullary inputs can leave that parameter unchanged.
Require the HIR parameter identity and an unshadowed registered intrinsic
with no arguments, a native return, no variadic parameters and no
observable effects in its signature. The proof concerns the returned
parameter on normal completion. It assigns no value to an input and
does not establish that two clock reads agree. No code is removed from
execution. [Loop and write controls](../../tests/fixtures/verification_loop_measures.bv).

For a single direct return, the unchanged argument carries the caller's
entry facts to the call. A literal true getter entry needs no facts.
Otherwise both entries must consist of signed comparisons of that same
parameter field with integer literals, optionally joined with `&&`. Mirror
literal-first comparisons. Intersect the caller bounds and require each
getter predicate to be an exact premise or true throughout the resulting
nonempty interval. An interior `!=` excludes a point that an interval
cannot encode, so retain the original predicate too. Unsupported or
insufficient evidence leaves the forwarding proof unknown. The caller
must still establish its own postcondition from the returned field.

[Compiler projections](../../src/analysis/verify_bodies/projections.rs) use
the current checked HIR and collection storage classifier. The compiler
uses `verify_with_source_evidence` to check original contract occurrences
before specializing immutable scalar globals on the private copy.
Existing indexed and unindexed callbacks retain normalized input.
The scalar bridge follows paired operators, calls, tuples, casts,
conditionals and checked field matches. A single unguarded wildcard or
plain binding over the projected field can reduce to its arm expression.
A block can reduce to its final expression after zero or more plain
single-name aliases of that field. Explicit alias types must match
the field. Each use needs its checked declaration identity. Writes,
shadowing, modified declarations, control transfers and refutable
patterns decline this single-arm reduction.

For an ordered match with at most 64 arms, each non-final arm must be
a guarded wildcard, a guarded plain binding, an integer literal or
an integer range. Literals and ranges may have guards. The last must be
an unguarded wildcard. An integer literal pattern requires the same decimal value in source and HIR and the
literal must have the field's checked type. The effective condition
is equality with that field, conjoined with the guard when present.
A failed guard leaves later occurrences of the same literal eligible.
A range needs two checked endpoint witnesses and matching source and HIR
range kinds. For a field value `v`, use `v >= lo && v < hi` for `lo..hi`
and `v >= lo && v <= hi` for `lo..=hi`. Compare the upper bound directly
even at the largest signed word. Equal half-open bounds and descending
bounds never select an arm. The guard further restricts membership.
[Dynamic endpoints](../../spec/SPEC.md#1131-dynamic-range-patterns) may
also read additional parameters of the same scalar type in a single-return
getter. Require matching declaration identities at every occurrence.
Alternatives and computed bounds remain outside this projection.
See the [range controls](../../tests/verify_report.rs) and
[interpreter and native checks](../../tests/interpreter_corpus_parity.rs).

Each projected guard and arm result can combine Boolean literals and
scalar comparisons with `!`, `&&` and `||`. Comparisons take the checked
field, checked scalar parameters, integer literals or the return value as operands. Inspect both
sides even when one side determines the answer. Arithmetic, calls and
other unsupported operands still prevent this reduction.

Each projected predicate admits up to 256 Boolean nodes on at most
64 levels, counting a comparison as one leaf. This private proof budget
is checked after alias rewriting and before guard copying. It also
bounds the cost of copying a nested match that already expanded into a
Boolean expression. Exhaustion declines projection without changing
language validity. Fold backwards
from the fallback using `(guard && body) || (!guard && remainder)`.
Each selection copies its pure guard once and uses the remainder once. The arm limit bounds the added expression depth. A guard never
becomes a global premise. Input-dependent SMT counterexamples remain
advisory. A definite contradiction still fails verification.

A watchdog fallback
requires the same evidence as its condition. This check grants no new
authority to use a watched getter as a forwarding target. The projected
signature exists for one proof only. Summary and call-contract tables retain
the original declarations. See the [CLI controls](../../tests/verify_report.rs)
and [mixed positive and negative fixture](../../tests/fixtures/verification_evidence.bv).
