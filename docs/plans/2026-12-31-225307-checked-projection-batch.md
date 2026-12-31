# Checked projection evidence and parallel investigations

Created 2026-12-31T22:53:07+01:00 Europe/Amsterdam on 1948cb1d9.
Follow [ownership integration](2026-12-31-213357-shared-ownership-identities.md)
and [body proof evidence](2026-12-31-185910-verification-and-field-reads.md).

Prioritize checked HIR declaration, field and getter identities in the
body verifier. Preserve the scalar proof boundary and diagnostic order.
Compare old and new proof admissions, include positive and ambiguous
controls and test a deliberate invalid witness. Avoid guessed overloads.
Profile remaining Codebender work and small controls in isolated builds.
Separate read costs and retention from solver overhead. Investigate policy
consumers, runtime gaps and native differential coverage in parallel.
Reject changes unsupported by exact evidence or requiring unsettled
language semantics. No runtime optimization without IR experiments and
a full matrix. Preserve rationale and update architecture and roadmap.
Check build, Praetor, focused tests, quick, conformance, full and links.
Private logs in ~/.cache/briev-next-2253.

## 22:54 CET — Measurement choices

perf is absent. Use deterministic sampling with two different offsets
in a disposable release archive. Measure inclusive wide-read and solve
time, sample lookup, comparison and invalidation separately. Charge
timing overhead to the probe and compare against stock. Reject estimates
if sample counts are too small or placement gives contradictory answers.
The runtime brief initially lacked C sources due to the _c suffix.
Check the actual references before accepting any proposed experiment.

## 23:00 CET — Native probe setup

The archive of tracked sources omits the built accelerator runtimes.
Without them the driver announces CPU-only execution but the link fails
on probe, init, launch and residency symbols. Repeat with the checkout
archives and force CPU selection. Separate this driver defect from the
benchmark question. Also test final import origin alignment, strict policy
inheritance and escape processing after graph convergence.

## 23:02 CET — Link decision

The native driver only looked in the checkout for non-imported kernels,
although the ABV path knows both installed and checkout archives. Return
the emitted kernel requirement with code generation. Use the existing
archive resolver for native dispatch, report missing runtimes before
invoking the linker and leave ordinary hosts and IR-only output independent.
Exercise installed, absent and checkout paths. No device indexing changes.

## 23:05 CET — Findings and handoff

Eight DeepSeek Flash reviews covered HIR, proof, profiling, memory,
small inputs, policy, runtime and native behavior. Their suggestions
were checked against source and probes. The branch at 1948cb1d9
warned about a call to a getter requiring a positive field but reported
the unconstrained caller independently proved. The revised report skips
the caller and retains the getter proof. The mixed evidence fixture,
a getter without explicit contracts and a constant inside a literal
list produced identical before/after JSON (the last remains skipped).
The ambiguous-target control inserts another same-spelled declaration
after lowering and loses admission. No proof gained in these controls.

The policy diamond now tests inherited-only, inherited plus local,
unrelated and root declarations, then removal of all check markers.
Both directions of a length mismatch are errors in release too.
EscapeContents reads the final graph after convergence. A late alias
test sees both raw and field stores and excludes unrelated storage.
Queueing escape constraints as suggested would duplicate this work.

### Compilation profile

Release builds at 1948cb1d9 with Codebender de20a8687bdf979c533e05f7238f3d354fc62aae.
Check client.bv then codebender.bv using the stock library. Each row
orders stock, instrumented offsets 3 and 19, then stock. All eight
checks printed OK. Compilation elsewhere on the host overlapped these
runs. Use these as cost attribution, never as speedup estimates.

| Root | Check wall s | AST initializer solve s | Inclusive wide read s | Reads / bypasses | Cached / admitted | Peak pages / slots |
| --- | --- | --- | --- | --- | --- | --- |
| client | 7.88 / 9.61 / 9.66 / 10.66 | 7.88 / 8.27 | 5.77 / 5.94 | 7669 / 123 | 21269171 / 21845196 | 4257 / 21674 |
| application | 16.23 / 17.19 / 16.69 / 15.25 | 14.88 / 13.88 | 11.03 / 10.10 | 8480 / 474 | 29863697 / 30641565 | 7046 / 27150 |

Measure every wide read. Time every 1024th first lookup and every
32nd intern, equality scan, invalidation and release. Multiply sampled
time by events divided by samples. In that order the client estimates
in seconds were 3.05–3.14, 0.31–0.36, 0.25–0.28, 0.14–0.16 and
0.017–0.020. Application estimates were 4.99–5.25, 0.50–0.51,
0.41–0.43, 0.20–0.21 and 0.024–0.025. These are nested intervals
with timer overhead. Offsets can under-sample rare misses. Do not
sum them or extrapolate to the separate HIR solve.

Next split slot selection by raw, aggregate and field, count strings
and allocated field entries, and measure dense union and retry work.
A partial result may survive during retry. Measure overlap before
changing it. Representative pages exclude field metadata. Raw stores
already invalidate aggregate and raw slots, and raw and field facts
are selected separately. Do not invalidate unrelated precise fields.
Reject a cache expansion if the distribution or end-to-end trials
fail to justify its space or small-input cost.

Small input was a single beginprogram node exiting with zero. Compare
release 80aab7429 to 1948cb1d9 with identical libraries, four warmup
pairs then 100 alternating pairs on each of CPUs 10 and 2, chosen by
three-second sibling load. All checks printed OK. Median wall went
48.05 to 47.80 ms and 48.80 to 48.70 ms. Paired median differences
were −0.20 and −0.15 ms with interquartile intervals [−0.70, +0.20]
and [−0.70, +0.40]. Paired peak RSS rose 144 and 146 KiB. Concurrent
builds preclude an idle-host claim. The previous +0.25 ms effect did
not repeat. No small-program fast path justified.

### Native controls

Stock release, LLVM default O3 verification and linked disassembly,
Clang O3 native with contraction off and Briev LTO, identical stdout
against each matching C reference for bounds 0, 1, 2 and 1025.
Arena allocation calls survive linking in both binaries. Count dynamic
allocation traffic and compare observable arena behavior before changing
lowering. SPSC retains acquire, monotonic and release operations even
though the x86 binary needs no locked instruction for those accesses.
Preserve ordering. The accelerated many-body run used two bodies.
Vulkan was available despite masking CUDA and OpenCL. All seven
recorded probe decisions preferred CPU. This checks fallback results
only. No runtime or GPU performance claim and no optimizer edits.

The first isolated package test lacked plugins and correctly failed
before linking. Supply the actual resource tree with only runtime
archives absent. The driver now accepts IR-only output, diagnoses
missing runtime before linking dispatch, and links with installed
archives. Keep optional archive discovery for ordinary foreign users.
