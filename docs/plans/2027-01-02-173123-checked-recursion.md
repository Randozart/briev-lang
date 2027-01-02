# Checked direct induction (#349)

Created 2027-01-02T17:31:23+01:00 Europe/Amsterdam at fc028fc01. Related
[immutable observations](2027-01-02-162611-immutable-text-proofs.md).

The initial CLI probe skipped countdown and byte traversal and treated
the traversal caller as conditional. It skipped three false variable
returns despite detecting a literal false base. Reproduce the actual
isolated early branches from the retained Codebender input, preserve the
source contracts and check execution. No inference about wrapper defects.

Check direct tail recursion over signed words with an unchanged result
predicate. Require pure guarded bases, unchanged other arguments, recursive
entry preservation and strict signed progress on every remaining path.
A finite signed order avoids forming an overflowing distance. Refuse to
assume self facts or use a bounded unroll as an induction proof. Keep
mutual dependencies unresolved. Separate termination from modular facts
in report evidence. Reject outside reliance on a nontrivial recursive
precondition without discharge. Search simple concrete base inputs under
the original precondition without depending on later unsupported paths.

Disproofs include wraparound, a bad second base, stalled and mutual cycles,
a false recursive entry, and unsupported effects. Check caller provenance,
solver absence, interpreter and optimized native parity. Update verifier
rationale, architecture, verification status, BUGS and roadmap. Preserve
existing comments and semantics. Run build, Praetor deltas, body verifier,
briev-verify and solver boundary, CLI and parity tests, links, quick,
conformance and full. Evidence in ~/.cache/briev-349-1726.

## 17:36 CET · Standard library findings

The first implementation exposed eight additional violations on the default
import path. These break otherwise valid --verify-bodies runs. Keep the
three Codebender controls unchanged. For internal stdlib helpers make the
existing call domains explicit in both native and portable sources. Caller
audit found allocation results passed through unchanged, a scan starting
at zero, a digit count starting at zero and a task count starting at zero.
Keep every result guarantee. Check recursive preservation including signed
overflow, diagnostics, the native and portable byte paths and the IR
skeletons. No external API or caller contract edits. The interpreter probe
was attempted before cargo had relinked its library and failed E0463.
After the build finished it matched both native emitters (32).

## 17:37 CET · Buffer and counter refinement

A precondition requiring a nonnegative allocation address emitted five
warnings on every build. The compiler cannot assume an arbitrary pointer
has its sign bit clear. State exact buffer identity instead, preserving
the nonnegative result for every nonnegative input, and keep public
wrapper guarantees. Guard signed counter saturation so an extreme starting
count cannot wrap. Refresh structural IR pins only for verified changes.

## 17:39 CET · Scheduler probe

Directly rooting await_one_pass outside a task program reached TaskCall#
in the interpreter but the legacy native normalizer refused the intrinsic.
Exercise the arithmetic helper directly and rely on scheduler programs
for dispatch. Do not treat the direct scheduler probe as native coverage.

## 17:41 CET · Split execution and refusal fixtures

Ordinary compilation correctly rejects the two negative precondition
controls before execution. Keep them in the report suite and share only
the positive cases with the execution probe. The skeleton gate caught
19 changed modules after adding saturation. Audit normalized changes by
function before accepting any refresh.

## 17:43 CET · Acceptance and replay

DeepSeek 4.1 Flash reviewed the finite-order argument and proposed the
two-step overshoot and unchecked caller controls. The integration uses
the existing signed bitvector solver. Two initial briefs supplied no
usable implementation. The original CLI run at fc028fc01 skipped the
counter, text traversal and all three early exits. The caller was
conditional. The new traversal returns the ending byte index, including
3 for "é!". The fixture suite checks signed extremes and refused steps.
The original three inputs returned 0, −1 and −1, checked together by
exit 32 in the interpreter and both native emitters after LLVM O3.
The refreshed 19 skeletons differ only in the two digit counters after
register and label normalization. The skeleton sweep passed on replay.

Run cargo test -p briev-compiler --test verify_report and the
interpreter_corpus_parity suite. Repeat the induction and counterexample
tests without the managed solver. Use cargo test -p briev-compiler --lib
analysis::verify_bodies, cargo test -p briev-verify, the ignored solver
boundary tests, bash scripts/gate.sh quick, conformance and full.
Keep final output in the external evidence directory and commit summary.
