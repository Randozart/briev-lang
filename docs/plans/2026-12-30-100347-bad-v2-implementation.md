---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T10:03:47+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fa4e5d1c1eee46123ba9a90b86b42067e8f59c30"
supersedes: []
superseded_by: []
related: []
---

# bad-v2-implementation

## Purpose

Deliver progressive specialization in dependency order across Briev, example library, website and AssemBLOCK. Begin inventory, reproducible compiler baseline and staged observable semantics.

## Approach and alternatives

Isolate at fa4e5d1c1, integrate small verified packages. Reuse strict lowering as a differential baseline, avoid a second dialect fork or a simultaneous unverified rewrite.


## Scope and documentation

See [the approved design direction](../architecture/bad-progressive-specialization.md) and [optimization requirements](2026-12-30-095910-bad-optimization-contracts.md). This plan owns package assignments. [The roadmap](../ROADMAP.md) owns status and [SPEC §20.1](../../spec/SPEC.md) owns semantics.

## Verification

- Check staged text and offline links, compare clean compiler outputs, inventory tracked consumer inputs and execute applicable .bad tests. Any unexpected divergence in observable effects invalidates a rewrite.

## Results and evidence

Private evidence directory bad2.l5TbQ2 in the local cache. Use git diff --check and Lychee offline with fragments for each prose commit. Keep tool outputs and build artifacts outside tracked sources.

## Change history

- 2026-12-30T10:03:47+01:00 — Plan created before implementation.

## Charter and integration order

Use `feature/bad-progressive-specialization` in the dedicated Briev worktree.
At kickoff origin/main was 5ceac71b8 and local main added five design commits.
Uncommitted compiler work remains in its original checkout. Branch consumers
from their own reconciled heads when editing them. Recheck drift, including
parallel edits to SPEC and ROADMAP, before integrating each package. Never
resolve unrelated changes by replacing a whole file.

Ship vertical slices. Preserve strict output for unchanged inputs. A language
cutover includes matching parser, diagnostics, tests, documentation, examples
and generated sources. Do not retain obsolete aliases. Keep current applications
on their known compiler revision until compatible builds pass. Roll back with
the last qualified application/compiler pair. Record the revision, target,
feature set and failing fixture when reopening a package.

**30 December grammar decision.** A specialization must have an explicit owner.
Only parenthesized parameters may specialize one operation or binding inline.
An alternate instruction or sequence requires `target`. Reject unattached
`x86_64 => instr` and `x86_64: instr` even inside a definition. Never look
back for a preceding instruction. Migrate branch definitions as well as blocks.
Keep native raw text, unrelated Briev match arms, strings and comments intact.

## Work packages

An owner can take one row with its prerequisites, paths and exit test. Each
number is stable. A new SPEC chapter may be staged ahead of implementation.
Each capability needs separate implemented, tested and target-qualified evidence.

| Package | Needs | Deliverable and acceptance |
|---|---|---|
| BAD-000 Inventory | Baseline commit | Inventory tracked sources, embedded code and emitters. Record tool versions, strict assembly, diagnostics and runtime results by target. Separate standalone files, libraries, boot images and unsupported profiles. |
| BAD-001 Observability | 000 snapshot | Extend SPEC §20.1. Define observable state, fault order, pins, calls, strict and optimized traces. Give positive and negative differential cases. |
| BAD-002 Grammar and entry | 001 | Define flat scripts, explicit beginprogram/endprogram, library and boot entry, local labels and diagnostics. Exercise mixed delimiters, ambiguous entry and no-stack profiles. |
| BAD-003 Registers | 001 | Specify symbolic, numbered and physical classes, pin/repin/unpin, scopes, aliases and live-through calls. Test swaps, loops, joins and unavailable registers. |
| BAD-004 Widths | 001 | Decide portable default, truncation, extension, shifts, wrapping, traps and FP baseline. Test 255 + 1 and high-bit patterns across widths. |
| BAD-005 Specialization | 002–004 | Define parenthesized selectors, target blocks, raw substitution, default selection and capability precedence. Require failure for old syntax, ties, conflicting defaults and no applicable row. |
| BAD-006 Functions | 001–005 | Define namespaces, exports, inline-by-default calls, forced CALL/INLINE, recursion and ABI effects. Check a foreign caller, local labels expanded twice and stack-free refusal. |
| BAD-007 Data | 002, 004, 006 | Define encoded literals, addresses, payload versus storage lengths, sections, layout and embedding. Verify bytes, padding and relocation after linking. |
| BAD-008 Optimization | 001–007 | Define exact selection, scheduling, goals, hints, strict mode and trace provenance. Compare outputs with live flags, clobbers and observable stores. |
| BAD-009 Vectors | 004, 007, 008 | Specify lane count, scalable extents, masking, reductions, layouts and precision. Check tails, masked faults, packed fields and scalar fallback. |
| BAD-010 Machine effects | 001, 007, 008 | Specify atomics, memory order, device ownership, cache effects, privilege and scope. Check forbidden fallbacks and identify required physical tests. |
| BAD-011 Budgets | 006, 008, 010 | Specify stack, spills, allocation, image bounds and evidence stage. Reject exceeded and unverified obligations. Include 510/511-byte and opaque-callee cases. |
| BAD-012 Tooling | 001 onward | Version capability, diagnostic, source span and ledger contracts. Consumers must distinguish unsupported, proposed, selected and verified forms. |

### Delivery beyond the SPEC

| Leg | Prerequisite | Scope and exit evidence |
|---|---|---|
| CORE-01 | 001–004 | Trace existing parser, verifier and backend. Reuse typed operands and ISA metadata where sufficient. Add the smallest effect-aware portable representation and independent reference executor before enabling rewrites. Preserve strict golden files. |
| CORE-02 | CORE-01, 006 | Deliver flat and delimited triple(6) with two-operand arithmetic, symbolic names and inlining. Observe 18 through a returned result on x86-64, AArch64 and RV64. Check undefined reads and accidental stack use. |
| CORE-03 | CORE-01, 005 | Coordinate the target grammar cutover in parser, verifier, std/bad, examples, inline .bv, highlighter, Learn and consumer fixtures. Compare selected output with pre-migration results. Reject both orphan spellings and mismatched closers. |
| CORE-04 | CORE-02/03 | Allocate full legal classes, enforce pins, exceptions and repinning, preserve live values across ABI boundaries. Inspect physical output and diagnostic paths for impossible constraints. |
| DATA-01 | CORE-02, 007 | Add typed data and portable I/O, memory, text, math, timing, system, hardware and boot library layers incrementally. Reuse existing routines. Verify non-ASCII text, packed samples, linked layout and no hidden allocations. |
| OPT-01 | CORE-04, 008, 012 | Introduce one proved rewrite at a time, then scheduling and loop transforms. Compare strict/reference/optimized results before measuring. Explain removed operations and inserted moves. |
| OPT-02 | OPT-01, 009–010 | Add vector and atomic libraries, cache control and capability checks per architecture. Require hardware evidence for hardware claims. Track Thumb, PTX and prospective Wasm separately. |
| OPT-03 | OPT-01, 011 | Verify budgets against final artifacts and reachable code. Show call paths, failures and unknowns. Measure speed, size and latency separately. |
| EX-01 | Each qualified slice | Rewrite examples in teaching order. Cover foundations, flow, functions, data, algorithms, graphics, optimization, concurrency, systems, target comparisons and capstones. Index source, requirements, expected output and negative cases. Compile in CI and execute where possible. |
| WEB-01 | EX-01, 012 | Consume canonical examples and ledger in Briev-Site. Update Learn, SPEC, dialect cards, source views, highlighting, playground and target comparisons. Build and verify visible examples match compiler inputs. |
| AB-01 | CORE-03, 012 | Update AssemBLOCK import, export, comparisons and generated fixtures. Check block → source → block equality, reject orphan rows and preserve saved projects via explicit conversion before loading. |
| AB-02 | AB-01, CORE-04, OPT packages | Expose placement lifetimes, widths, exceptions, memory and budget evidence on demand. Check desktop/portrait, strict stepping and source maps. Teach through building programs, ending in optimization puzzles and systems capstones. |
| RELEASE | Matching slices | Record coordinated revisions, regression results and rollback pair. Update public claims only after acceptance. Deploy under the applicable release authorization and check live artifacts. |

Independent workers can inventory website references, editor fixtures and
compiler cases in parallel. Keep a single integrator for the grammar, shared
SPEC, generated ledger and cross-project release record. Never delegate
verification by treating a worker suggestion as an executed test.

### Baseline and falsification

Build a fresh locked brievc. Run bad_c_interop, bad_raw_golden,
bad_portability_cli and bad_portability_doc_sync. Compile the same strict
examples twice, compare emitted bytes, assemble and execute with explicit ABI
harnesses where possible. Distinguish QEMU from physical devices. Do not
derive CPU speed from emulation or debug build duration. For performance
claims use stable workloads, identical hardware and build flags, warmups,
repeated measurements and distributions. Slower measured code defeats a
speed claim even if shorter. Preserve unavailable or failed results.

Code packages follow the repository quick, complementary conformance, build,
Praetor and applicable target gates. Keep proofs, device runs and full
pre-push obligations scoped to affected contracts. Update the roadmap and
append evidence with each leg. No rollout is implied by a staged SPEC.

## BAD-000 kickoff evidence · 30 December 2026

Compiler source fa4e5d1c1, locked debug build, existing warnings. No open
GitHub issues or PRs returned at kickoff. DeepSeek V4.1 Flash supplied
independent test ideas on live pins, first faults and grammar ambiguity.
The integrator corrected the arrow spelling and rejected assumptions about
flag preservation across calls. No worker output was executed.

| Consumer revision | Tracked input | Cutover work |
|---|---|---|
| Briev fa4e5d1c1 | 8 examples, 12 benchmark files, 8 library/profile files | Migrate portable-sum and park, engine branch definitions, boot comments, five .bv embedding candidates, raw golden source, parser/verifier fixtures, grammar tests and Learn chapter 18. |
| Briev-Site bb5289d | No tracked .bad files. gallery.mjs references 13 Briev paths. | Check index.rbv, generated source views and preview output against those exact inputs. |
| AssemBLOCK 1789631 | 19 files including 15 legacy goldens, 3 native probes and one lesson | Update src/emit.bv, import.bv, compare.bv, instructions.bv and associated round trips before regeneration. |
| Ars Mutandi 1377954 | Seven .ars sources | Readability comparison only. Preserve game-specific host properties. |

Two strict emissions per example and benchmark per target gave identical
successful assembly bytes and stable success/rejection status. Files copied
to private scratch without changing the checkout. This measures emission
only. A cross-profile boot image emitting text does not qualify it to boot.

| Target | Emitted / 20 | Rejected inputs | Raw/symbolic pairs assembled by parity.sh |
|---|---|---|---|
| x86_64 | 18 | park, boot_plus_rv64 | 6 |
| aarch64 | 15 | park, boot_plus_rv64, boot_plus_x86, both uart_banner inputs | 5 |
| riscv64 | 16 | park, boot_plus_x86, both uart_banner inputs | 5 |

The park failure on line 41 is stale syntax. The remaining rejections
involve target-specific control registers or port I/O. Sixteen pairs
assembled. For example, call_chain raw/symbolic size readings were 80/80,
48/40 and 44/36 bytes respectively. No timing inference. Ten integration
tests passed across the four named suites. A C harness exercised sum and
unpack_sample for the Cartesian product of 0, 1, 6, 12, 32767, 32768,
65535 and the all-ones 64-bit value. Compare unsigned wrapping sum and
sign extension of the low halfword followed by masking. Adapt x86 SysV
RDI/RSI into RAX/RCX before entering the emitted bodies. All 128 checks
per target passed on native x86-64 and qemu-aarch64/qemu-riscv64.
Boot hardware, timing, PTX and full consumer builds remain unverified.

Reproduced silent instruction loss for ordinary and selector-shaped label
tails. Prioritize a parser guard before CORE-03. BAD-001 and BAD-005
ownership are staged in the SPEC. No optimizer or new grammar shipped.
