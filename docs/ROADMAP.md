# Briev compiler roadmap

**Current delivery status and priorities · 2 January 2027 · [compiler work and proof evidence](plans/2026-12-27-152006-parallel-hir-evidence-and-compiler-cost.md)**
Start here for the eight tracks and 72 objectives. The [SPEC](../spec/SPEC.md) defines language semantics. [Dated plans](plans/INDEX.md) preserve decisions and experiments. The [original programme](plans/2026-12-26-195257-native-stability-hir-programme.md) records the first assignments and integration constraints.

[Next batch](#next-batch) · [Stability](#i-correctness-and-native-stability) · [HIR](#ii-authoritative-semantic-hir) · [Lowering](#iii-compiler-structure-and-lowering) · [Syntax](#iv-semantic-transparency) · [Environments](#v-environments-and-task-lifetime) · [Build times](#vi-compilation-and-test-feedback) · [Runtime](#vii-runtime-performance) · [Qualification](#viii-verification-and-applications) · [Maintenance](#keeping-this-current)

## Current position

**[Checked recursion](plans/2027-01-02-173123-checked-recursion.md).**
#349 checks direct tail calls with one strictly advancing signed word,
guarded base returns and an unchanged result predicate. The proof report
separates termination from partial correctness. Mutual induction, changing
accumulators and general relational postconditions remain open.

**[Immutable text proofs](plans/2027-01-02-162611-immutable-text-proofs.md).**
#348 preserves checked concatenation types in HIR. Exact UTF-8 versions
support byte and scalar counts, contiguous slices, prefix and suffix
comparisons and single-byte loads. Unknown effects and possible alias
writes block these proofs. General symbolic text algebra remains open.

**[Returned records in object fields](plans/2027-01-02-144027-returned-struct-store.md).**
#356 shares the inline copy between construction and ordinary member
assignment. The emitted-module checker now resolves register definitions
within the failing function, including for its own operand diagnostics.

**[Collection count proofs](plans/2027-01-02-115435-collection-count-integration.md).**
#347 covers compiler-managed growable collections on the signed 64-bit
model. Checked literal updates and contiguous slices preserve exact counts.
Read-only parameter counts support half-open traversal, including zero and
signed MAX. Unknown effects, resizing through aliases or views, and strided
proofs remain outside this projection. Native growable slices now use the
logical count and own their backing. The interpreter retains the collection
after a positional extraction.

**[Signed order proofs](plans/2027-01-02-103624-wrapping-postconditions.md).**
#353 removes the false universal increment proof blocking the #347
overflow control. The verifier checks signed extrema before using
addition or multiplication to establish order. The exact wrapping
input still reports a violation. This resolves the arithmetic control
only. See #347 above for collection mutation and traversal.

**[Different sequence types](plans/2027-01-02-091317-heterogeneous-sequence-effects.md).**
#351 tracks sequences of different element types in one helper call.
Each write uses the target's own slot bound. Terminal reads distinguish
list slots, UTF-8 bytes and Unicode scalar counts, including through
copies, nested forwarding and finite loops.

**[Mixed helper effects](plans/2027-01-02-082417-mixed-helper-effects.md).**
#351 now accepts signed 64-bit words and Booleans alongside tracked
sequences of a single type. Checked scalar values may be forwarded
or stored in existing slots. Unknown arguments block a proof even
when unused. Scalar type alone does not establish an index bound.

**[Write requirements across arguments](plans/2027-01-02-013658-formal-write-requirements.md).**
#351 now checks each argument of a discarded helper taking same-type
sequences. Nested calls can reorder, repeat or omit parameters.
Seven of 17 previously skipped cases now prove independently and one
false contract is detected. Nine remain unresolved by design, including
an invalid slot on an old copy and a cycle swapping arguments.

**[Live versions and nested helpers](plans/2027-01-02-001927-live-versions-and-helper-effects.md).**
#351 now follows simultaneous live copies through straight-line
replacement and reassignment. Discarded helpers may combine checked
stores and calls. Seven previously skipped obligations yield four
proofs and three violations. Unknown effects, cycles and invalid
slots still block the proof.

**[Alias lifetimes and helper writes](plans/2027-01-01-230940-alias-lifetimes-and-grouped-reads.md).**
#351 now permits literal replacement after the last use of other
copies. Discarded helpers can preserve count through checked in-range
scalar stores and direct forwarding. The expanded fixture yields five
proofs, three violations and seven unresolved cases. Grouped raw reads
remain experimental. Application check time rose 3.2% in the first
clean comparison and fell 1.1% in the repeat.

**[Aggregate measures and grouped reads](plans/2027-01-01-210407-disjoint-aggregate-effects.md).**
#351 tracks direct same-type sequence copies and distinct literal locals.
Checked in-range scalar element writes preserve count. Replacing a shared
binding remains unresolved. A disposable grouped raw-read experiment
matched all 32,298 reference comparisons. Median check time fell 2.3%
on the client and 1.1% on the application in the instrumented binary.
Production cache behavior is unchanged.

**[Loop measures and ownership costs](plans/2027-01-01-183939-loop-measures-and-slot-costs.md).**
#351 now covers finite read-only loops, disjoint literal scalar writes,
straight-line literal replacements and unchanged scalar parameters
after discarded nullary inputs. The verifier still declines uncertain
alias writes and loop-carried replacements. Both application profiles
matched all 16,149 reference reads. Over 98% of raw visits reached
an already visited cached identity on each root.

**[Checked measures and call effects](plans/2027-01-01-173610-checked-call-effects-and-proof-frontier.md).**
Scalar field range proofs now accept stable same-type parameter bounds.
String byte length and character count have distinct proof symbols.
A checked chain of discarded read-only helpers can preserve a literal
collection count. Reports identify reverse proof dependencies and cycles.
These are partial steps for #347–#352. Recursive induction, general
alias-aware invalidation and nested variant projections remain open.

**[Dynamic range execution](plans/2027-01-01-143218-dynamic-range-execution.md).**
Scalar [range patterns](../spec/SPEC.md#1131-dynamic-range-patterns)
accept expressions on both sides. Interpreter and native tests cover
evaluation order, exits, guards, alternatives and integer contract coverage.
[Scalar field proofs](plans/2027-01-01-120814-range-proofs-and-read-costs.md)
initially covered literal endpoints.

**[Integer patterns and ordered page experiment](plans/2027-01-01-110305-literal-patterns-and-page-cursors.md).**
The private scalar verifier checks literal equality and optional guards
in source order. The ownership cursor preserved reference answers but
the client failed to repeat the application gain. Keep binary search.

**[Compound guards and sparse fields](plans/2027-01-01-101534-compound-guards-and-sparse-fields.md).**
Checked scalar field matches admit bounded combinations of `!`, `&&`
and `||`. The two Codebender profiles matched all 16,149 reference
unions. About one fifth of named probes belonged to scans with no
misses. Keep the existing index pending a measured alternative.

**[Ordered field contracts and sparse presence](plans/2027-01-01-090616-guarded-arms-and-presence.md).**
Checked scalar predicates now respect the first true arm of a total
guarded field match. The ownership solver indexes populated slots.
Across six interleaved pairs per Codebender root, median check time
fell from 5.106 to 4.056 seconds on the client and 8.049 to 6.602
on the application. Median peak RSS fell slightly on both.

**[Scoped proofs and bounded ownership reads](plans/2027-01-01-031534-field-misses-retries-contract-scopes.md).**
The verifier now handles lexical aliases and single irrefutable matches
of a checked field. A previously skipped contradiction fails. On six
pairs per root the bounded candidate reduced median Codebender check
wall time from 4.806 to 4.694 seconds for the client and 8.375 to 7.665
for the application. Median peak RSS increased by under 0.5% on each.


**[Checked contract occurrences and Codebender profile](plans/2027-01-01-015904-contract-occurrences-and-cost.md).**
Scalar field proofs now check original contract occurrences against HIR
before constant specialization. Structural checks include callable
contract IDs. On 4cfc6e4f1 wide ownership reads occupied 59–60% of
instrumented solve time on both roots. Roughly half the named probes
missed. Bypass retries accounted for 18–20% of application wide time
and 3–4% on the client.

**[Guarded getters and small checks](plans/2027-01-01-010635-getter-obligations-and-small-checks.md).**
Checked HIR now authorizes one direct getter substitution when the
caller's field comparisons imply the getter entry. A false caller post
is rejected. The one-node check executed no ownership reads on the
measured thread in 736 checks. The earlier wall-time difference remains
unexplained.

**[Sparse ownership field lookups](plans/2026-12-31-233751-wide-ownership-attribution.md).**
Both solvers now resolve a field name once per wide cache lookup.
Median Codebender check time fell 27% for the client and 24% for the
application across six paired runs each against 1cad93b9f. All 42
raw and optimized runtime modules matched. A one-node check incurred
0.3–0.4 ms more median paired wall time over two 100-pair runs.

**[Checked body projections and compiler profile](plans/2026-12-31-225307-checked-projection-batch.md).**
A getter call with a precondition can no longer yield an independent
caller proof by discarding the call. Checked HIR supplies direct call
and binding identities for the supported projections. Import provenance
alignment is enforced in release builds. Native dispatch finds installed
runtime archives. Wide reads still occupy 72–74% of the instrumented
initializer solve on the two Codebender roots.

**[Ownership read reuse](plans/2026-12-31-213357-shared-ownership-identities.md).**
Both solvers now share exact multi-page identities within a solve.
Median Codebender check times fell 37% on client and 43% on the
application over four pairs. Peak RSS increased by 4.4 and 10.1 MiB.
The small control showed a 0.25 ms median paired increase over 100
pairs. These results cover compilation checks on one machine.

**[Proof reporting and checked reads](plans/2026-12-31-185910-verification-and-field-reads.md).**
The report now groups obligations by declaration, records assumption
replay and follows unresolved dependencies (#343). The verifier accepts
checked immutable handle length endpoints (#344), Boolean helper summaries
(#345), and a narrow HIR-backed field and literal count model (#346).
See [admission limits](architecture/verifier-arithmetic.md#body-proof-evidence-and-checked-projections).

**[Native extensions and ownership costs](plans/2026-12-31-182427-jni-ownership-profile.md).**
Java now copies borrowed string results before releasing inputs and
handles Boolean exports (#342). Native descriptors must supply their
required conversions. Field loads took 76.3% of client ownership solve
time and 75.3% on the full Codebender root in instrumented runs.

**[Initializer ownership and final member typing](plans/2026-12-31-142237-initializer-cost.md).**
Both ownership solvers now aggregate overlapping inputs in a bounded
temporary bitmap on wide reads. The declaration index took only 10–12 ms
on the two Codebender roots. Final HIR consults declared members before
intrinsic fallback even for suffixed calls. Repeated local and inherited
contract requirements now share one marker. Fresh overload identity and
general compile-time policy composition remain open.

**[Scalar constants, checked calls and object policies](plans/2026-12-31-121319-checked-constants-methods-policies.md).**
PR #340 adds regression coverage for independent returns. Body verification
now uses immutable scalar literal globals in supported reads (#341).
Checked HIR call targets distinguish declared signatures for pointer
analysis. Preserve this identity across later revisions only after
rechecking it. Local DBV requirements now reach object members and
survive import edits. Additional setting families and compile-time policy
composition remain open.

**[Member results and call-site arithmetic](plans/2026-12-31-095913-graph-edit-profile-hir.md).**
Typed HIR specializes object method results from the receiver and checks
them again during verification. Changes in receiver eligibility invalidate
session results. Typed results for overloads and method-local generics still need
checked identity after rewriting. Unreachable paths and arithmetic
overflow can no longer supply invented weights or coefficients to the
linear call-site checker.

**[Independent returns and contextual list types](plans/2026-12-31-092120-independent-return-obligations.md).**
A feasible return can refute a definition even when another path reaches
an unsupported call (#339). Partial checks cannot prove a body. Typed HIR
now checks list construction types against local and global binding types.
Declared object methods contextualize empty list arguments. A registered
contract requirement can cover a cell's callable members. General member
prefixes and full HIR replacement of typed blocks remain open.

**[Native list literals (#337)](plans/2026-12-31-083958-recursive-list-validation.md).**
Bare lists retain their inferred type through lowering at foreach and method
boundaries. These sites and generic list arguments check nested elements
before lowering. The typed block remains a bridge until HIR carries that
fact directly.

**[BAD 2.0 delivery plan](plans/2026-12-30-100347-bad-v2-implementation.md) · baseline recorded.**
BAD-000 at fa4e5d1c1 covers three CPU targets. The original park example failed on retired syntax. BAD-001 observability, [BAD-002–004 entry, registers and widths](plans/2026-12-30-124534-bad-script-register-width.md)
and BAD-005 exception ownership are staged in SPEC §20.1. The [label guard](plans/2026-12-30-101006-bad-label-tail-guard.md)
rejects ignored code-label suffixes. [CORE-01](plans/2026-12-30-124821-bad-scalar-reference.md)
compares full-width results and Linux exit codes with the reference model.
[CORE-02, first slice](plans/2026-12-30-125652-bad-linux-script.md) runs flat and paired
integer scripts on x86-64, AArch64 and RV64. [BAD-006 and CORE-02](plans/2026-12-30-140155-bad-script-functions.md)
add private integer definitions, default inline expansion, INLINE and explicit
CALL to a leaf. Namespaces and exports remain open.
[CORE-03](plans/2026-12-30-154236-bad-target-cutover.md) requires explicit target
blocks and colon rows in strict assembly. Scalar Linux scripts accept inline
width lists. [CORE-04, first slice](plans/2026-12-30-161531-playground-and-bad-placement.md)
adds script entry pins, native exceptions, repinning, release and call
preservation. [Scoped placement](plans/2026-12-30-165233-bad-placement-lifetimes.md)
restores updated values, reuses released locations and adds R16–R25 on
AArch64 and RV64. [CORE-04b/c](plans/2026-12-30-173859-bad-forward-joins.md)
adds forward label edges, full-width comparisons and explicit placement
reconciliation. [CORE-04d](plans/2026-12-30-180636-bad-script-loops.md)
adds script loops, conditional back edges and loop header placement groups.
[CORE-04e](plans/2026-12-30-182437-bad-scope-boundaries.md)
adds scoped exits in entries and local pins in inline and callable helpers.
[Private control flow](plans/2026-12-30-185253-bad-private-control.md)
adds local labels per expansion, loops and acyclic nested machine calls.
[Callable frames and selection](plans/2026-12-30-191554-bad-call-selection.md)
adds spill slots in private callees and preserves reload registers across calls.
Additional register classes remain open. Integrate the matching AssemBLOCK
and Briev-Site revisions together.

**[DATA-01 first slice](plans/2026-12-30-223129-bad-script-data.md).**
Linux scripts now support typed static arrays, encoded text, explicit
alignment, address properties, narrow memory access and single-transfer
stdin and stdout calls. [upper.bad](../examples/bad/upper.bad) handles
multiple chunks and short writes. [Structured memory](plans/2026-12-30-230610-bad-structured-memory.md)
adds naturally aligned records, field offsets, scalar and record indexing
and scaled byte addressing. [Embedded resources and addressing](plans/2026-12-30-232701-bad-assets-addressing.md)
adds byte snapshots, call-ledger dependencies and native addressing forms.
[System and hardware imports](plans/2026-12-31-001159-bad-system-hardware.md)
add Linux process identity, scheduler yield, monotonic timestamps and an
inline memory fence. [Cache contracts](plans/2026-12-31-071903-bad-cache-contracts.md)
add compile-time prefetch queries, optional hints and mandatory recipes.
[Runtime write-prefetch dispatch](plans/2026-12-31-092245-bad-runtime-prefetch.md)
adds opt-in x86_64 PREFETCHW and RV64 Zicbop probes. [Fixed-width addition](plans/2026-12-31-095938-bad-packed-add.md)
covers four and eight wrapping 32-bit lanes with explicit AVX2 dispatch.
[Named vectors](plans/2026-12-31-120139-bad-vector-values.md) add LOAD,
STORE, SUB, MUL, AND, OR and XOR with private storage.
[Local vector allocation](plans/2026-12-31-123929-bad-vector-allocation.md)
keeps closed packed sequences in XMM or NEON registers.
[Selective spills](plans/2026-12-31-141502-bad-vector-spills.md) handle
register pressure and allow independent scalar arithmetic in the sequence.
[Fixed vector registers](plans/2026-12-31-144832-bad-vector-flow.md)
carry values across branches and loop iterations in eligible integer bodies.
[Packed basic blocks](plans/2026-12-31-150516-bad-vector-blocks.md)
combine adjacent operations and spill excess names across control edges.
[Counted arrays](plans/2026-12-31-182422-bad-vector-tails.md) lower
six `.nx32` operations with runtime extents and scalar tails.
[Counted reductions](plans/2026-12-31-185717-bad-vector-reductions.md)
combine a range into a scalar with ADD, MUL, AND, OR or XOR.
[Masked arrays](plans/2026-12-31-194328-bad-vector-masks.md)
skip disabled data accesses for all six counted binary operations.
[Comparison masks](plans/2026-12-31-195926-bad-vector-comparisons.md)
support equality and signed or unsigned ordering across counted arrays.
[Scalar thresholds](plans/2026-12-31-201855-bad-scalar-thresholds.md)
let all ten counted comparisons share one right-hand value across lanes.
[Arithmetic broadcasts](plans/2026-12-31-211802-bad-pipelines-and-broadcasts.md)
extend this to all six counted binary operations, including masked forms.
Native scalable-vector backends, hardware counters,
cache maintenance and device-specific access remain separate work.

**BAD-009 · scalar and counted value pipelines implemented.** See [§20.1](../spec/SPEC.md#201-the-bad-assembly-dialect)
and the [implementation plan](plans/2026-12-31-211802-bad-pipelines-and-broadcasts.md).
The [scalar implementation](plans/2026-12-31-213505-bad-scalar-pipelines.md) covers steps 1 and 2.

1. Implemented. Parse `result = a |> ADD b |> MUL 8 |> XOR mask` in `.bad` only.
   Test inline and leading-pipe forms, comments, statement boundaries,
   invalid arity, orphan stages, widths and neighboring operator spellings.
   Keep the core language rejection in §4.4.
2. Implemented. Lower pure scalar stages to the same value operations used for ordinary
   instructions. Compare explicit temporaries against pipelines for SUB
   order, wrapping, destination reuse, pins and target selections. Report
   stage order and width in the ledger. Fusion remains future work.
3. [Counted pipelines](plans/2026-12-31-225412-bad-counted-pipelines.md)
   infer equal direct 32-bit extents or accept a checked count.
   [Longer and masked pipelines](plans/2026-12-31-231636-bad-wide-masked-pipelines.md)
   lift the two-input restriction and guard the entire lane. Preserve
   forward dependencies through every operand including the mask.
   [Register reuse](plans/2026-12-31-233937-bad-pipeline-register-reuse.md)
   keeps repeated inputs within enabled groups or lanes and preloads
   SIMD broadcasts where space permits. Prove dependency and fault
   equivalence before combining separate array passes.
4. In AssemBLOCK, connect output to input for data flow and keep vertical
   placement for instruction order. Round-trip both through source and
   the ledger. Teach the difference with one computation written both ways.

**Unqualified calls and OPT-01.** The compiler now compares a bounded set
of whole-program lowerings per target. Explicit CALL and INLINE remain fixed.
The [call ledger](architecture/bad-dialect.md#private-integer-functions) explains
estimates and rejected alternatives. Next evaluate stack budgets, profile
frequencies, encoded sizes, constant specialization and instruction cache
costs. Keep measured data separate from estimates. Later evaluate partial
inlining and tail calls under the same observability constraints.

**[F2 import resolution](plans/2026-12-30-141637-resolver-declaration-cost.md).**
The resolver now compares declaration dumps only for cross-origin name
matches, borrows keys and skips reference closure for unrestricted imports.
[Module publication and splicing](plans/2026-12-30-154128-module-publication-and-splicing.md)
now move the full module into the per-root cache and replace each import
in one splice per vector. [Selective imports](plans/2026-12-30-161647-selective-import-closure.md)
now collect dependencies once per reached declaration per selection.
The cache boundary is unchanged. Swapping two of 32 equal-sized
imports reused 480 of 512 callable annotations. Adding one function at
either end invalidated all annotations. Even full hits were slower
than fresh checked lowering on this small-body graph. Keep replay opt-in.
The [HIR replay profile](plans/2026-12-30-165137-hir-replay-cost.md)
measures comparison, transfer and invalidation across body sizes.
On shared changes, equal raw callables now reuse storage while every
annotation is recomputed. [Annotation and typed verification](plans/2026-12-30-174017-borrowed-hir-bindings.md)
now borrow program bindings and [enclosing locals](plans/2026-12-30-182317-hir-local-scopes.md).
Fresh checked HIR took 57% less time on a synthetic 16-level workload
with 64 locals. Shallow scopes with repeated outer reads can still cost
more. On four repository body edits, replay reused over 99% of callable
annotations but changed median frontend time by less than 0.5% either way.
Keep it opt-in. The [four-edit frontend profile](plans/2026-12-30-190531-frontend-edit-profile.md)
puts 74–79% of pre-HIR frontend time in the checker. [Casting graphs](plans/2026-12-30-192530-casting-graph-seed.md)
now share immutable seed tables while retaining graph-local registrations
and the owned public API. The shorter paired repeat reduced warm frontend
edit medians by 19.9–22.1%. The first run had inconsistent timings,
including a first-compile slowdown that did not recur.
[Proof preparation](plans/2026-12-30-215451-proof-preparation.md)
now looks up visible constants at their uses and updates a private
expression copy. Preparing goals and facts fell from 3.76–6.44 ms
to 0.80–0.87 ms. On the same four edits, median time through checked
HIR fell a further 5.5–9.4%. [Checker initialization](plans/2026-12-30-223030-checker-seeds.md)
now classifies globals once per revision and gives members the same
read-only rules for hardware inputs and initialized globals. Literal
Boolean contract pairs skip temporary scope setup. Together these changes
reduced median time through checked HIR by 3.0–9.1% on the four edits.
[Call-site proof search](plans/2026-12-31-001102-proof-search-cost.md)
now reuses normalized facts within a query and no longer treats a
contradicted alternative as proof of a disjunction. Normalization calls
fell 76%. No SMT handoffs occurred on these four workloads. The lower-load
repeat reduced edit time through checked HIR by 7.2–7.8%. Earlier runs
varied. The no-stdlib first compile regressed by 0.022 ms even though
it made no call-site proof queries. On the follow-up control, changing link layout reversed the sign of
the difference. Keep the control and avoid attributing that cost to proof
search. Graph setup took 87% of measured setup and traversal in a synthetic
probe. On [four real edits](plans/2026-12-31-095913-graph-edit-profile-hir.md),
repeated setup and closure took 0.53–0.60% of frontend time. Defer graph
caching. The large import profile above redirects the next investigation to ownership.

**[Scoped contract policies and import profiling](plans/2026-12-30-124550-scoped-policies-and-frontend-profile.md).**
Native check and build accept DBV-backed verification policies on top-level
callables and module headers. A shared import accumulates mandatory checks
through every incoming path. Other settings, full declaration coverage,
source definitions and explanations remain open.

**[F2, H4 and T11](plans/2026-12-30-094442-frontend-session-and-proof-controls.md).**
An opt-in resolver reuses raw imported Briev parses and repeats lookup.
Lifetime proofs now follow possible offset addresses and raw indexed
children. The [native policy API](architecture/policy-annotations.md#native-library-subset--30-december-2026)
can strengthen call and explicit check verification for a whole check.
No CLI default changes or automatic proof reuse.

**[T11–T16 policy annotations](architecture/policy-annotations.md) · partial.**
The [SPEC](../spec/SPEC.md#26-policy-annotations-staged) now covers
declaration and header policies, including policies defined in Briev
itself and external DBV defaults. The compiler at `d63c9d8b5` does not
implement this surface. The [documentation decision](plans/2026-12-30-092330-policy-annotations.md)
records the scope. GitHub showed no open issues or pull requests on
30 December at review.

**[F4 checked annotation sessions](plans/2026-12-30-064249-incremental-hir-annotations.md).**
An opt-in library session reuses expression types for unchanged callables
within one universe. Structural lowering, cast resolution and verification
run every time. Malformed imports now stop resolution. Next, measure real
edit cycles including frontend work before adopting a resident session.

**[H4, H6 and F5 lifetime dependencies](plans/2026-12-30-000232-lifetime-proof-dependencies.md).**
An unknown indexed read carries possible child origins. A narrowed address
cannot prove null. Changed lifetime summaries wake their recorded readers.
The generic cache records resolved import edges and invalidates transitive
readers. The session tests now cover imported body edits and resolution changes. Persistent proof reuse remains disabled.

**[H1 and S3 affine regions](plans/2026-12-29-223304-hir-affine-region-joins.md).**
The region evaluator now walks prepared HIR bodies and lowered guards.
It checks callee identity and invalidates loop-carried offsets before
analyzing a body. Shadowing writes preserve the enclosing declaration.
Unproven cast conversions and unknown pointer projections lose precision.

**[H1 writes and region joins](plans/2026-12-29-183252-hir-authority-and-native-qualification.md).**
Prepared HIR bodies resolve assignment targets through lexical keys and
converged aliases, including assignments in expression blocks. A lost
pointer offset at a branch now blocks a disjointness proof. A private
fixed array can still coexist with disjoint shared writes. Function-value
rewrites come from the same preparation pass and force a fresh check.
Neither persistent proof reuse nor a wall-time improvement is established.

**[H1 function values and reads](plans/2026-12-29-165215-hir-function-values.md).**
HIR resolves call-only copies of a unique free definition in the outer
body of a free callable. Both native routes consume the direct call.
Lexical reads distinguish parameters from globals, and conditional
pointer rebindings propagate all possible read roots to callers.

**[H1 cell dispatch](plans/2026-12-29-161657-borrowed-member-dispatch.md).**
Cell transactions and definitions now keep the checked receiver when
pre-guard HIR computes pointer effects. Both accept safe aliases and
reject the overlapping writer in the regression case.

**[H1 checked calls](plans/2026-12-29-153652-checked-dispatch.md).**
Pre-guard pointer analysis uses checked member signatures for inferred
receivers and nested results. Calls through function values carry possible
pointer reads and writes through forwarding. Affine region checks refuse
to use a free function's proof for a shadowing callback.

**[H1 declaration effects](plans/2026-12-29-143423-hir-callable-effects.md).**
Pre-guard return and write checks share call targets keyed by HIR node.
Parameter effects follow actual arguments through recursion, export wrappers
and declared receivers. Name-only queries retain a conservative union.
A narrowly proven fresh buffer can pass through an initialization helper.

**[Portable stages and pre-guard callable identity](plans/2026-12-29-132857-portable-only-hir-callables.md).**
Only the seven [language milestones](../spec/SPEC.md#183-stages) remain.
Typed closes program edits. Bridge generators moved to Typed. Native late
observers support literal diagnostics. General reflection and automatic
law scheduling remain open under T9–T10. The early pointer pass now shares
one HIR callable across escape, borrow and overlap checks, with real
parameter IDs and arity-aware return summaries.

**[Shared check revision](plans/2026-12-29-102422-checked-advisory-owner.md).**
Watchdog, termination, casing and checked validation share one whole-program
lowering in the check probe, down from three. Build shares the typed audit with
advisories before rewrites. Allocation lifetime follows negated null comparisons
on either edge. No elapsed-time improvement has been established.

**[HIR declaration and memory effects](plans/2026-12-28-104630-hir-alias-provenance.md).** Reactor loop facts now check the guard, bound, update read and target against their declarations. Pointer reads keep the address and an unresolved memory access. [Direct pointer stores](plans/2026-12-28-123030-hir-pointee-writes.md) now preserve unrelated integer facts through reordered calls. Address exposure follows a declaration across assignments and joins. [Local pointer copies](plans/2026-12-28-160722-hir-local-pointer-lifetime.md) preserve formal pointee identity through direct forwarding. [Structured integer borrows](plans/2026-12-28-173615-hir-branch-loop-borrows.md) allow fresh ranges after the last enclosing guard, simple match or range loop. The [early return checker](plans/2026-12-28-193409-typed-return-provenance-batch.md) now shares the typed scalar transfer. Match arms preserve address origins and expression blocks restore enclosing types. Early [pointer escape origins](plans/2026-12-29-070510-hir-pointer-origin-identity.md) now resolve uses through the same immutable HIR body; the AST occurrence index is retired. [Mutable writes and call arguments](plans/2026-12-29-093813-hir-alias-overlap.md) now use that same declaration map and retain multiple possible roots. Earlier path-specific retirement, retained calls, aggregate aliases and durable cross-pass declaration IDs remain open.

**Compiler `66f822226` · 28 December 2026.** GitHub listed no open issues or pull requests at review. The [qualification record](plans/2026-12-28-102025-reactor-qualification-record.md) covers the native reactor fixes, applications and device limitations. The [current wave](plans/2026-12-28-085350-semantic-transparency-wave.md) includes all 44 runtime checks. Generated LLVM matched the baseline in all 42 modules.

**Guarded binding regressions pass locally.** All four previously ignored [regressions](../tests/guarded_lexical_bindings.rs) are active. Elaboration, checking and both LLVM paths now share a lexical scope mechanism. Durable declaration identity across passes remains H1. The [integration record](plans/2026-12-27-132331-guarded-bindings-and-parallel-qualification.md) tracks tests, application profiles, nightly failures and remaining experiments. Native stability remains open.

| Evidence through this revision | Remaining limit |
|---|---|
| Full default workspace passed 5,900 tests with 26 skipped. An earlier AST opt-out run passed 5,837 with 26 skipped. The 166-program debug and release O0/O2/O3 comparison was on `0b387f528`. | Account for skipped cases and reproduce the [bug ledger](../BUGS.md) on named targets. |
| `52a8761cf` repaired boxed comparisons and integrated the [local residual guard proof](../src/hir/loop_descriptor.rs). [RBV controls](../tests/issue331_333_browser.rs) exercise Boolean equality. | [#335](https://github.com/Randozart/briev-lang/issues/335) closed as completed on 27 December. GitHub then listed zero open issues and zero open PRs. Native truth tables passed in both modes and Chromium accepted all four application interactions. The rebuilt bundle passed with an inverted expectation as a negative control. Counted fallback still needs P1. |
| `6734a0874` connected lifetime analysis to final HIR identities, bounded optional proof work and deferred resource summaries until needed. [Regression tests](../tests/allocation_lifetime.rs) cover pointer choice and repeated allocations. | Inconclusive proofs retain tracking. [Lifetime and resource plan](plans/2026-12-27-091939-hir-lifetime-proofs-and-resource-demand.md) and [authority boundaries](architecture/hir-authority.md) describe the scope. Shared ownership and task evidence remain incomplete. |
| The full AssemBLOCK build previously aborted under a 24 GiB address-space cap. The release candidate for `6734a0874` completed in 353.5 s with 1,294,336 KiB peak RSS. Four stage-42 interactions matched in Chromium. | The cap and RSS measure different things. 73 of 77 sampled LLVM stacks included register-width harvesting. The [new application probe](plans/2026-12-27-152006-parallel-hir-evidence-and-compiler-cost.md) measured 19.0 GB parsed for 29.8 MB of LLVM. HTML matched and four browser interactions passed. The [fragment and helper fix](plans/2026-12-27-162533-width-fragment-evidence.md) reduced that to 59.1 MB with identical HTML and four browser checks. See the [application protocol](plans/2026-12-26-224951-native-stability-parallel-batch.md). |

**Status key.** Verified means the stated criterion has evidence on the named revision. Partial means a subset has evidence. Open means completion still needs evidence. Staged means the SPEC settles the design and complete compiler support is pending. Blocked names a prerequisite. A queued assignment does not imply a running worker.

## Next batch

**Verification.** Extend #351 to checked index arguments. Carry the
origin of each index through forwarding and require a nonnegative
in-range value for every affected sequence before accepting a write. Keep loop-carried replacements
unresolved until the loop invariant accounts for every version. Require a decreasing measure before accepting recursive proofs.
Never replay a bound to prove it.
Prove additional unguarded coverage across alternatives and guards only
when effects cannot invalidate the facts. Support nested ranges after
tuple and variant tests can dispatch on the extracted payloads.

**Compilation speed.** Separate lookup, admission and duplicate suppression
costs before revisiting grouping on an idle host.
In a controlled 256-root probe the named read held 512 references
against 256 for the aggregate, both with one representative and two pages. Lookup, admission and duplicate suppression together
cost more than selection or union in all six instrumented runs. Measure
each before changing the identity cache. Keep persistent graph caching
deferred.

**Policy delivery alongside the HIR work.** Extend T11 and T12 beyond the contract gate. Agree on the source policy value and constructor API against
§18.1 before implementing T13. T14 can test import graphs against
normalized settings while T13 implements compile-time composition.
Integrate both before T15. Add T16 explanations and invalidation tests
as each consumer lands. Keep the existing F4 cold-build comparison and
native qualification work active. No annotation grants proof authority.

**29 December · [Full HIR migration](architecture/hir-authority.md#full-hir-migration).**
Track completeness, authority and exclusivity separately. Start H1 with
[declaration coverage inside expression blocks](plans/2026-12-29-002220-full-hir-declaration-coverage.md).
Extend target identity to nested and escaping values where provable. Keep duplicate
direct declarations conservative. Migrate remaining opaque reads and writes. Carry checked
conversion and field provenance into HIR regions. Measure the cost of
preparing scalar bodies before expanding frontend reuse. Keep pre-guard
IDs local to their revision
and share checked callables with other consumers only on an exact match.
The check revision now has one owner. Measure per-owner reclamation separately
and distinguish pre-guard, normalized and final revisions before further reuse.
Keep persistent proof hits disabled pending checked replay.


The [semantic transparency wave](plans/2026-12-28-085350-semantic-transparency-wave.md)
starts at `315d524fe`. H1–H3 and native qualification take priority after
linked probes reproduced a skipped countdown, a truncated inclusive loop
and observable output under a false guard. The first slice separates
progress from permission to replace a guard and update. Still open are
full declaration identity, aliases, control-flow coverage, proof reuse,
ownership and the staged language and application work listed below.

[28 December integration](plans/2026-12-28-073614-proof-driven-native-batch.md)
starts at `9907e8edb`, with no open GitHub issues or PRs at review.
H1–H3 now carry callable identity into reactor nodes, refuse shadowed
progress earlier, and translate parameter writes through direct calls.
The independent checks remain necessary for conditional flow, opaque
storage and aliases. The remaining assignments below are open unless
supported by dated evidence.

[Reusable ownership evidence and worktree lifecycle](plans/2026-12-27-215124-reusable-evidence-and-worktree-lifecycle.md)
records the [HIR lifetime solver](architecture/hir-authority.md#allocation-lifetime-certificates)
and its differential checks. Across three provisional application comparisons,
median explicit-free analysis fell from 21.11 to 14.84 seconds. The direct
destination and changed-root experiments remain unshipped. All 42 non-bridge
benchmark LLVM files were identical. The [qualification and ownership wave](plans/2026-12-27-225426-qualification-and-ownership-wave.md)
now shares declaration IDs across roots, checks counter assignments against
HIR identities and restricts return transfers to actual producer frames.
The [worktree policy](../AGENTS.md#working-rules) protects the locked
baseline. AssemBLOCK `404e198` passed its browser checks with this candidate. The promoted compiler pin remains unchanged.

Next, prove that a leaf cannot observe or change the current
region before eliding suspension. Extend declaration identity to individual transition reads and writes. Preserve which contract sides were written before
enabling asymmetric delimiters across parsing, formatting and verification.
Keep proof replay revision-bound.

**27 December 2026** · [Ownership and parallel qualification](plans/2026-12-27-194920-ownership-edge-propagation-and-parallel-qualification.md) follows the [Compiler feedback and HIR batch](plans/2026-12-27-190846-compiler-feedback-and-hir-batch.md). The [fragment replay fix](plans/2026-12-27-162533-width-fragment-evidence.md) landed. The current batch starts from `e39c5caf9` after 5,876 workspace tests passed with 26 skipped. GitHub listed no open issues or pull requests at review. Focus on the cost of ownership propagation, durable binding identities and incremental feedback. Keep the [earlier measurements](plans/2026-12-27-160223-llvm-width-replay-and-ownership-cost.md) for comparison.

These assignments track the active batch and outstanding dependencies. Keep the [previous batch](plans/2026-12-26-224951-native-stability-parallel-batch.md) for reproduction details. The IDs below refer to the acceptance tables further down.

| Slot | IDs | Next result and dependencies |
|---|---|---|
| 01 | S1, S8, V2 | Native truth tables, rebuilt application and deliberate failures verified. #335 closed. Retain the application regression. |
| 02 | S2, H1 | Nested shadow initializers and restoration passed on both native routes. Both checker cases enabled. HIR now checks a shadow initializer and the prior outer write. Loop items and body locals now restore enclosing declarations. Carry resolved declaration identity across elaboration and lowering. |
| 03 | S2, C1, C2 | Both native cases enabled. Member scopes isolated. IR checks confirmed three slots moved outside the reactor loop. |
| 04 | S4, H4 | Move and terminating-edge controls active. Extend proof to mutually exclusive conditional uses. |
| 05 | S3, H2 | Nested reset, shadow and early break passed for six bounds on both routes. A conditional reset leaves header and exit unproved. Entry-only, mutable endpoint, inclusive count and self-shadow bounds now have negative controls. Audit remaining backedges and termination paths. |
| 06 | H3, H8 | Reclamation and paired arithmetic and allocation sites now share HIR evidence. Audit unpaired expressions and competing effect producers. H6 needs entry evidence. The [warning-policy control](../tests/contract_gate_parity.rs) shows why a declared bound alone is unsound. |
| 07 | T1 | Preserve authored contract sides through parsing and HIR. A release probe accepts `[[x, x][0] == x]` as an ordinary precondition. A [parser regression](../tests/test_contract.rs) pins that interpretation. A leading double bracket alone cannot disambiguate it. |
| 08 | T1, T5 | Use 07 for verifier, formatter, BEAST, tutorial and highlighting checks. |
| 09 | F1, C2, C5 | Fragment isolation and fresh helper offsets reduced application parsing from 636.7× to 1.98×. Extend typed value coverage and independent width verification. |
| 10 | H4, F1 | Unchanged unions received 97.7% of source pages. Copy edges borrow disjoint fact sets. Late interior aliases now wake consumers. FieldLoad accounts for 79.8% of pages and Load another 15.2%. Temporary merges account for 99.5% of read pages. [Field-specific wakeups](plans/2026-12-27-205541-field-read-propagation.md) preserved all three plans and LLVM IR but increased time and memory. Compare direct destination merges and root deltas next. |
| 11 | F4, F5, H6 | Import resolution matches cold lookup on creation, replacement and deletion. Repeat at typed HIR and proof cache boundaries. |
| 12 | P10 | Six retained pairs were byte identical. Requalify differing fallback code under controlled load. |
| 13 | P1, H5 | Extend the [fallback proof](plans/2026-12-26-153929-accelerator-cpu-fallback-ssa.md) after 05 and 06 establish progress and interference facts. |
| 14 | P2, P7 | Isolate allocation and synchronization costs in linked code using 12’s controls. |
| 15 | E1, E2 | Exercise registry resolution, missing and ambiguous providers and environment aliases. |
| 16 | S5, V1–V6 | Large-string stack overflow repaired. Eight AST regressions pass locally. The [nightly freshness check](plans/2026-12-27-143034-optout-proof-and-artifact-parity.md) now follows a local build. Confirm hosted results. Continue ledger and device checks. |
| 17 | T11, T12 | Validate a project-defined DBV vocabulary and round-trip both annotation forms. Preserve existing intrinsic and hashword parsing. |
| 18 | T13, T14 | Use 17 for source-defined policies, typed arguments and order-independent import resolution. |
| 19 | T15, T16, F4, F5 | Compare effective HIR settings, evidence, interface artifacts and diagnostics after edits against fresh builds. |

## I. Correctness and native stability

| ID | Status | Outcome | Evidence required |
|---|---|---|---|
| S1 | Verified · `0b387f528` | Repair #335 at the first incorrect representation boundary | AssemBLOCK reproducer and independent Boolean truth-table cases build and run with valid Wasm and native IR |
| S2 | Verified · `0b387f528` | Resolve guarded locals throughout elaboration, checking and lowering | All four original controls active and both branches agree with the interpreter |
| S3 | Partial | Audit loop-carried HIR facts | Zero, one and several trips, nested loops, resets and unaffected facts pass |
| S4 | Partial | Preserve conditional ownership | Reject possible use after consumption, accept exclusive safe use and independent shadows |
| S5 | Open | Requalify historical findings | Each ledger entry has a revision, reproducer, disposition and hardware availability |
| S6 | Verified · `52a8761cf` | Review and integrate the narrow residual proof | Supported witnesses and refusal controls pass on main without selecting new emission |
| S7 | Partial | Reconcile upstream and isolated work | Reviewed commit inventory, full gate on the intended revision, explicit remaining drift |
| S8 | Partial | Strengthen cross-target IR checks | Verify before and after optimization with a positive module count and a forced invalid case |

## II. Authoritative semantic HIR

The [decision guide](architecture/hir-authority.md) records producers, bypasses and invalidation. The loop-header correction in `47fb8268a` and [early-return controls](plans/2026-12-26-152418-verify-return-coverage.md) in `b4e60cf72` cover specific cases. Transitive guarantees still require H6.

| ID | Status | Deliverable | Completion test |
|---|---|---|---|
| H1 | Partial · [nested declarations](plans/2026-12-29-002220-full-hir-declaration-coverage.md) · [reactor identities](plans/2026-12-28-104630-hir-alias-provenance.md) | Stable declaration identities | Shadowing, aliases and operator elaboration resolve the same binding throughout |
| H2 | Partial · [address exposure](plans/2026-12-28-123030-hir-pointee-writes.md) · [direction and guard checks](../tests/hir_transition_graph_parity.rs) | Versioned values and control flow | Joins distinguish entering, carried, mutated, terminating and skipped paths |
| H3 | Partial · [indirect accesses](architecture/hir-authority.md#reactor-identities-and-memory-effects) | Unified transitive effects | Direct calls, callbacks, opaque boundaries and cleanup reach the same summaries |
| H4 | Partial | Ownership and lifetime evidence | Reclamation, escape diagnostics and task capture consume the same lifetime facts |
| H5 | Partial | Logical access regions | Strided, nested, partially initialized, aliased and device regions retain their roots and extents |
| H6 | Partial | Interprocedural proof dependencies | A proven chain is usable, a false, cyclic or unresolved premise cannot authorize removal |
| H7 | Open | Independent transformation verification | Deliberately corrupt a premise at the consuming pass and observe the correct refusal |
| H8 | Partial | Inventory of bypasses and consumers | Count producers, remaining AST reads, name lookups, duplicates, unused facts and unsupported paths with coverage floors |

## III. Compiler structure and lowering

**Proposed experiment for C1–C5.** [BIRD — Briev Intermediate Representation Dialect](architecture/bird.md)
would lower checked HIR into typed SSA shared by LLVM and portable assembly.
The [proposed textual dialect](architecture/bird-syntax.md) covers compact and expanded SSA, proof inspection and target lowering.
Start with pure integer functions and compare both paths with an independent
evaluator. LLVM remains the production path during qualification. This
[design record](plans/2027-01-01-030647-bird-lowering-dialect.md) leaves the delivery queue unchanged.

| ID | Status | Deliverable | Completion test |
|---|---|---|---|
| C1 | Partial | Carry representation with each emitted value | Width, semantic identity and actual definition agree across calls and joins |
| C2 | Open | Bound emission state to its function | Repeat register spellings in neighboring functions with differing widths without contamination |
| C3 | Open | Centralize representation selection | ABI, Boolean, integer, float, aggregate destination and addressability controls preserve value-specific layouts |
| C4 | Open | Separate legality from target selection | Backends consume checked decisions and explicitly decline unsupported realizations |
| C5 | Partial | Independently verify lowering | Dominance, widths, alignment, initialization, provenance, resource and host/device obligations survive optimization |
| C6 | Partial | Measure Rust dependency boundaries | Retain per-unit and linker evidence before proposing a crate split. Reject added complexity without repeated gains |

## IV. Semantic transparency

The [worked language examples](architecture/semantic-transparency.md) distinguish existing foundations from staged commitments. Use the linked SPEC sections for exact grammar. The examples below identify the intended surface. A working subset does not certify every spelling or target.

* **T1, T5** — [Contracts](../spec/SPEC.md#101-contracts) preserve omitted sides alongside `[pre]`, `[pre][post]` and authored truth. `e77cbc91b` preserves a single precondition in the formatter. The [round-trip matrix](plans/2026-12-26-224951-native-stability-parallel-batch.md#e-carry-authored-contract-sides-through-the-pipeline) remains open. A consumer can require `check !decode::Allocates;`.
* **T2–T4** — [Frame descriptors](../spec/SPEC.md#172-compile-time-descriptor-access) distinguish `::Effects.Allocation` from physical `::Allocates`, `::Releases`, `::Blocks` and `value::Materialized`. Logical effects include `::Reads`, `::Writes`, `::IO` and `::Spawns`. Querying a descriptor must preserve layout freedom.
* **T6–T8** — Track `value::Owner`, `::Ownership`, `::Borrowed`, `::Shared`, `::Lifetime` and `::Escapes`. [Region checks](../spec/SPEC.md#145-transitive-effects-and-logical-regions-staged) include `::Initialized`, `a.Disjoint#(b)`, `a::Region.Disjoint#(b::Region)`, `Overlaps#`, `Within#`, `Contains#` and `Subset#`. Prove peak `::StackBytes` and `::HeapBytes`.
* **T9, T10** — [Compile-time control](../spec/SPEC.md#181-compile-time-only-bindings) includes `$foreach operation in AudioEngine::Ops` inside `$hold realtime`. Changing interface membership invalidates the law. [Evidence](../spec/SPEC.md#237-verification-evidence-staged) must explain the resulting decision.

| ID | Status | Language delivery | Acceptance |
|---|---|---|---|
| T1 | Partial | Restore `[[post]` and `[pre]]` consistently | Preserve `[pre]`, inversion, nested brackets, watchdogs and omission provenance through round trips |
| T2 | Staged | Current-frame `::Property` | Resolve nested callable versus ordinary block correctly and reject absent receivers |
| T3 | Staged | Semantic `::Effects` | Expose input-dependent effects, including nonreturning paths |
| T4 | Staged | Physical descriptors | Distinguish an eliminated allocation from a backend-introduced heap temporary |
| T5 | Staged | Contracts and external `check` | Both reject the same violated guarantee, including through an imported helper |
| T6 | Staged | Ownership and lifetime reflection | Retain logical relationships when physical storage disappears |
| T7 | Staged | Region predicates and access sets | Both predicate spellings agree. Shadowed declarations remain distinct |
| T8 | Staged | Resource upper bounds | Cover nested calls and concurrent lifetimes. Unknown usage cannot certify a limit |
| T9 | Staged | `$when`, `$foreach` and `$hold` | Changed membership and specialization invalidate affected checks and maintained laws |
| T10 | Staged | Explanations and structured output | Text and JSON report the actual proof, refusal and selected implementation |
| T11 | Partial | [Typed policy registry](../spec/SPEC.md#229-policy-registry-staged) and project defaults | Rename a policy without rebuilding the compiler. Reject unknown settings, invalid ranges, conflicting combinations and hidden transformation requests. |
| T12 | Partial | [Policy syntax](../spec/SPEC.md#45-policy-annotation-syntax-staged) on all declaration kinds | Round-trip `#name(args)` and `#!name` through parser, formatter, vocabulary, highlighting, tutorial and LSP. Reject dangling and inapplicable annotations. |
| T13 | Staged | [Source-defined policies](../spec/SPEC.md#source-defined-policies-staged) and compile-time composition | Source and DBV equivalents normalize alike. Test visibility, defaults, binding hygiene, work limits, mixed cycles and requests for unavailable facts. |
| T14 | Partial | [Root, module and declaration inheritance](../spec/SPEC.md#77-policy-inheritance-staged) | Reversed diamonds, re-exports, aliases and provider instances yield the same decisions or conflicts. Overrides cannot weaken requirements. |
| T15 | Partial | [Checked consumers](../spec/SPEC.md#26-policy-annotations-staged) for preferences, reports, additional proofs and interfaces | Show distinct legal tradeoffs, reject unknown required bounds and unauthorized providers, verify ABI wrappers and preserve private layout freedom and policy-free behavior. |
| T16 | Staged | [Policy evidence and reuse](../spec/SPEC.md#236-explanations-and-verified-reuse-staged) | Text and JSON explain origins, conflicts and outcomes. Compare edits to definitions, defaults, arguments, imports, targets and providers against cold HIR, diagnostics, native output and artifacts. |

## V. Environments and task lifetime

* **E1–E5** — [Register](../spec/SPEC.md#228-environment-registry-staged) an interface, [import it](../spec/SPEC.md#76-environment-namespaces-staged) with `env clock: Clock;` and bind a provider per instance with `import application: "./application.bv" { clock: simulated };`. Reflect on `clock::Environment`, `clock::Interface` and `clock::Provider`. Intrinsics retain `PascalCase#()`.
* **E6–E8** — [Ownership](../spec/SPEC.md#141-universal-ownership-algebra) and [task containment](../spec/SPEC.md#124-task-containment-and-conditional-cleanup-staged) govern transfer, conditional cleanup and cancellation. The allocation proof in H4 alone cannot establish task safety.

| ID | Status | Language delivery | Acceptance |
|---|---|---|---|
| E1 | Staged | `environment.dbvl` | Explicit and inferred interfaces, configuration precedence, missing and ambiguous target rows |
| E2 | Staged | `env clock: Clock;` | Alias-independent resolution, ordinary identifiers preserved, no implicit namespace |
| E3 | Staged | Provider verification | Reject stronger preconditions, weaker guarantees, retention violations and unsupported capabilities |
| E4 | Staged | Instance substitution | Two instances can use different providers without capturing private imports or sharing stale evidence |
| E5 | Staged | System linkage migration | Verify target and ABI parity before converting sources and retiring `#System`. Preserve `#Link<name>` and PascalCase intrinsics |
| E6 | Partial | Complete the ownership algebra | Prove visible borrow, consume, owned result, returned view and shared policy cases, record opaque trust |
| E7 | Staged | Conditional `defer free` | Pending cleanup runs exactly once across consumption, transfer, shadow and early exit |
| E8 | Staged | `scope` cancellation | Join outstanding cleanup before releasing captures. Test blocked children, failures and foreign-call boundaries |

## VI. Compilation and test feedback

Keep compiler development latency separate from the time Briev users wait for their own builds. The [pilot](plans/2026-12-26-173155-blood-performance-baseline-probes.md) attributed about 94 of 117 ms to import resolution and typing and about 7 ms to final HIR phases. The binary was fingerprinted without an independently established source revision. One shared-host Cargo pilot measured 192.53 s clean, 0.40 s unchanged, 1.73 s for a CLI edit and 16.42 s for an analysis edit. The [F8 investigation](plans/2026-12-27-183817-rust-build-and-clone-investigation.md) traced most analysis rebuild time to the Rust library. Removing unused type registry copies separately reduced Briev backend work on large array probes in debug builds.

| ID | Status | Experiment | Required control |
|---|---|---|---|
| F1 | Partial | Profile larger import graphs | Pin compiler revision, graph size, phase counts, memory and cold/warm state |
| F2 | Partial | Cache parsed modules | Source, dialect and parser changes invalidate results |
| F3 | Open | Reuse resolution | Adding a missing higher-priority candidate changes the resolution |
| F4 | Partial | [Callable annotation reuse](architecture/incremental-compilation.md#session-boundary--30-december-2026) in a library session | Qualify real edit cycles, target changes, diagnostics and native output before enabling by default |
| F5 | Partial | [Callable summaries](architecture/incremental-compilation.md#persistent-proof-boundary--27-december-2026) are reused within one lifetime solve. Disk flags cannot prove claims. | Independently check persisted evidence, reprove changed guarantees and distinguish unchanged interfaces from inlined bodies |
| F6 | Open | Cache compile-time evaluation | Track permissions, budgets, target, effects, files, missing inputs and provider |
| F7 | Open | Investigate reusable native units | Proceed only where LLVM or linking dominates. Compare linked output and execution |
| F8 | Partial | Qualify the opt-in dev-fast profile and optional static archive production | Interleave real edits on an idle host, preserve packaging and full debugging, measure aggregate memory |
| F9 | Open | Reduce redundant test builds | Same selected tests, devices, verifier obligations and freshness checks |
| F10 | Open | Evaluate a resident compiler | Warm results equal fresh processes after graph edits, session isolation and bounded memory |

## VII. Runtime performance

The five-sample release candidate sweep for `6734a0874` used the [runtime reference protocol](plans/2026-12-27-091939-hir-lifetime-proofs-and-resource-demand.md#runtime-reference-before-implementation). Of 38 timed comparisons, Briev used less user CPU in 20 and C in 18. Across 44 rows, 41 matched and two passed. `bridge_multi` was unavailable because Node Koffi was missing. The largest Briev/C ratios were `nbody_newton_accel` 7.24×, `arena_bump` 2.12× and `spsc_ring` 2.07×. These separate runs leave regression attribution open for P10.

The [recorded release sweep](plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md#runtime-evidence) at `e8470a3a5` covered 44 rows, including 38 timed comparisons. Briev used less CPU time in 21, C in 17. A separate [linked experiment](plans/2026-12-26-142705-pe6-and-compiler-measurement.md) reduced one CPU fallback from 0.901788 s to 0.171803 s, about 5.25×. The sweep's C comparison was 0.105660 s. This estimates an opportunity and says nothing about shipped GPU throughput.

| ID | Status | General mechanism | Evidence before selection |
|---|---|---|---|
| P1 | Partial | Counted accelerator CPU fallback | Progress, guards, runtime extents, effects, counter visibility, stalled and nonpositive cases, linked benefit and forced-device parity |
| P2 | Partial | Allocation elimination and arena reuse | Escape, lifetime and last use plus actual allocation counts |
| P3 | Open | Reduce memory traffic | Alias and interference proofs with observable accesses preserved |
| P4 | Open | Loop transformations | Valid induction, range and progress facts on every continuation |
| P5 | Open | Interprocedural optimization | Discharged result and effect dependencies, including early exits |
| P6 | Open | Aggregate destinations | ABI, overlap and ownership proofs for direct construction and scalar replacement |
| P7 | Open | Synchronization and ordering | Equivalent observable ordering across interacting workers and foreign calls |
| P8 | Open | Residency and transfer reduction | Prove validity and invalidation on both host and device before pricing alternatives |
| P9 | Open | Floating-point transformations | Exactness proof or applicable permission under `exact`, `approx` and sequential constraints |
| P10 | Partial | Requalify every slower comparison | Full matching before/after tables, interleaved repetitions and a second independent workload per mechanism |

The goal is to surpass C across the suite through general improvements. No benchmark or algorithm spelling may select a compiler path.

## VIII. Verification and applications

| ID | Status | Qualification | Required evidence |
|---|---|---|---|
| V1 | Partial · six Linux reactor cases in both emission modes | Interpreter, native Linux and Windows | Same results, failures, cleanup and observable ordering in supported configurations |
| V2 | Partial · AssemBLOCK `404e198` passed 58 browser checks and portrait Academy through Chapter 14 | Wasm, RBV and AssemBLOCK | Bundle validation and actual interaction alongside reduced regressions |
| V3 | Partial · 12 of 13 local device tests passed, forced Vulkan blocked at initialization | Vulkan, CUDA and OpenCL | Forced device identification, output checks, residency transitions and real shapes |
| V4 | Open | Embedded and hardware generation | Target ABI, resource and layout checks plus applicable hardware or toolchain evidence |
| V5 | Partial · Rubedo `50d7cb3` passed six reference tests and matched 10,240 Escha QKV partials bit for bit | [Rubedo](plans/2026-12-21-185649-rubedo-inference-qualification.md) | Pinned models, multi-prompt logits, tensor initialization, CPU, mixed and device paths, memory, first-token latency, sustained throughput and soak |
| V6 | Partial | Deterministic verification | Generated cases within contracts, replay, shrinking, bounded exploration, simulated time, scheduler integration and mutation controls |

**V2 graphics follow-up · in progress.** [G7 typed graphics hosts](architecture/typed-graphics-host.md)
now has a staged SPEC contract and [explicit WebGL2 uniform groups](plans/2026-12-30-095510-checked-uniforms.md).
G7.2 emits a [typed descriptor and checks bundle freshness](architecture/graphics-pipeline.md#typed-host-descriptor).
G7.3 supports [direct draw imports in RBV](architecture/graphics-pipeline.md#import-a-draw-into-an-rbv-page).
G7.4 will check host binding and stream obligations. Application migration
and physical phone timing remain open.

## Research behind the work

[Blood](architecture/blood-provenance.md) informs boundary ownership, provider substitution, bounded evaluation and deterministic testing. The [adoption plan](plans/2026-12-26-blood-adoption-plan.md) connects these ideas to delivery. SimClock exercises a model. Live scheduler qualification remains open under V6.

The [comparative research](architecture/optimization-prior-art.md) connects Rattle to independent transformation checks (H7), Goose to value-specific proofs (H2, H4), Vx to transfer legality and cost (P8), and Plush to stable resolution (F3). Use the [proof inventory](architecture/proof-efficiency-inventory.md) to identify actual consumers.

## Release decision

Report each track as pending, reproduced, verified on a named revision, blocked with a specific dependency, or rejected by evidence. Stable native qualification requires no unresolved reproduced native miscompilation in scope, an accounted-for bug ledger and fresh application and target evidence. A skipped device is unverified. A passing model cannot substitute for a live scheduler. Measure retired semantic bypasses and compare before/after latency and runtime with preserved correctness. The programme remains open while required guarantees exist only in the SPEC.

The V2 [visibility extension](plans/2026-12-31-190040-rbv-visibility-or.md) adds grouped alternatives to RBV visibility, with [page](../tests/rbv_issue_303_305_browser.mjs) and [keyed row](../tests/rbv_item_expression_controls_browser.mjs) regressions. The broader V2 qualification remains partial.

## Keeping this current

The integrator updates the affected IDs in the same change that alters delivery status, priorities, blockers, syntax coverage or qualification. For a new batch, refresh the review date, compiler revision, GitHub snapshot and queue. Keep each ID stable and link the dated plan, test or measured result. Replace stale current claims while retaining the historical records.

Promote an objective to verified only when its acceptance column has evidence for the stated revision and targets. Name missing prerequisites for blocked work. Reopen affected rows when evidence fails or a dependency changes. Check links and anchors, unique IDs and queue references before committing. A documentation commit may cite the last tested compiler revision.
