# Signed guard assumptions and range metadata (#297)

Created 2026-12-16T12:22:34+01:00 (Europe/Amsterdam). Baseline 061d5a1b4.

A strict upper bound on a signed value does not establish a lower bound
of zero. The checked branch proves the predicate against its sampled
value. Its special metadata reload creates a stronger, unproved range
and emits an invalid empty range at bound zero. Use the already-emitted
condition for the same assume path as other guards. Retain the separate
precondition and type range paths, and reject empty intervals at their
metadata emission boundary.

A fresh tagged load with the signed storage minimum is possible, but
would require proving the tag applies to the reloaded value. The existing
condition is already available. DeepSeek independently identified the
invented lower bound and proposed the existing assume fallback.

The original repro fails LLVM validation. Exercise signed bounds -1, 0,
and 1, check returned values via native CLI, and retain a positive typed
range metadata control. Run opt verification, quick, complementary
conformance, cargo build, and Praetor. Check any affected IR pins and
keep the architectural rationale and bug record.
