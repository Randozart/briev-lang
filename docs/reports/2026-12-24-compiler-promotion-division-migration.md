# Compiler promotion gate — integer-division proof migration

Date: 2026-12-24 (Europe/Amsterdam)  
Candidate: compiler `main` `a5feaf765`  
Gate baseline: unchanged AssemBLOCK `75f13208d83b306ee6d83f2954423bf092cb2b`  
Status: **blocked on source migration; no compiler false positive established**

## Gate result

Built the candidate `brievc` and ran:

```text
python3 scripts/verify_compiler_upgrade.py \
  --brievc <candidate>/target/release/brievc \
  --assemblock-repo /home/randozart/Desktop/Projects/AssemBLOCK \
  --briev-home /home/randozart/Desktop/Projects/briev-lang-promotion \
  --node-path /home/randozart/Desktop/Projects/briev-lang/node_modules \
  --evidence-dir <outside-checkout>/promotion-compat-20261224 --json
```

The prerequisites phase passed once `--node-path` supplied Playwright. The `check`
phase failed after 131.54 seconds with exit code 1 and 16
`UnprovenIntegerDivision` diagnostics. Build, QEMU and Chromium stages therefore
did not run.

Both the compiler build and the check use the current candidate; no proof gate
was bypassed and no AssemBLOCK-specific compiler branch was added.

## Classification

Every diagnostic corresponds to an actual integer `/` or `%` in AssemBLOCK or an
imported library. None is the literal-zero diagnostic. The divisions fall into
two groups:

1. **Missing local proof in a callable body.** The function has a dynamic
   parameter or result whose nonzero property is not established locally.
   Callers may know the value is valid, but the function itself is compiled for
   every input. The SPEC §2.4 obligation is genuine until the function states a
   precondition/contract or checks the value itself.
2. **Conservative compiler limits around helper contracts and control flow.**
   A caller-side check or constant helper exists, but the frontend does not
   propagate that property through a helper call, an `&&` fallthrough
   disjunction, an assignment-based clamp, or a mutation that may change a list
   length. These are soundness-preserving limitations, not acceptance of unsafe
   divisions; source-side contracts/guards are the intended migration route.

No compiler change is justified by this run alone. Weakening the obligation or
inferring an unchecked helper result would violate SPEC §2.4.

## Migration matrix

| Site | Divisor | Why the proof is missing | Recommended source migration |
|---|---|---|---|
| `src/encoding.bv:82` (`encodingBitAt`) | `encodingPow2(bit)` | Pure helper result is not known nonzero at the call site | Guard `encodingPow2(bit) != 0` or state and prove a nonzero postcondition on `encodingPow2` |
| `lib/graphics/framebuffer.bv:161-166` (`pixelOver`) | `weight` | Alpha-range invariants and `front + back > 0` require nonlinear/range reasoning not present in the linear prover | Establish alpha range in the function and guard `weight > 0`, or trap on `weight == 0` before division |
| `lib/input/recording.bv:70` (`normalizeInput`) | `view.width` | `viewportValid(view)` is a helper predicate; its implication is not propagated across the call | Add an explicit `view.width > 0` guard (and `view.height > 0` for the companion division) or inline the proof |
| `lib/audio/mixer.bv:35-36` (`sampleAtTick`) | `hz` | No precondition on the exported helper; callers hold the range fact | Add `[hz != 0]` (or positive) precondition and prove it at call sites, or guard inside the helper |
| `lib/audio/mixer.bv:44-48` (`voiceSample`) | `voice.period` | `voiceValid(voice)` is not propagated into this helper's body | Add a `voice.period != 0` precondition/guard; caller should establish it directly |
| `lessons/arcade/match.bv:68-82` (`playMatch`) | `presentationRate` | Early-exit guard uses `&&`; fallthrough is a disjunction (`rate == 30 || rate == 60`), which the prover does not store | Add a direct `when presentationRate == 0 { ... };` proof guard or restructure so a conjunctive nonzero fact dominates the division |
| `lib/math/fixed.bv:30-34` (`fixedRound`) | `divisor` | Exported helper has no precondition; internal callers know `scale != 0` | State `[divisor != 0]` on `fixedRound` and prove callers, or add a zero check |
| `src/memory.bv:294` (`joinMapRegion`) | `region.alignment` | `validAlignment` is a helper predicate; its post-call implication is not propagated | Add direct `region.alignment > 0` proof after validation, or give `validAlignment` a contract |
| `src/memory.bv:497-506` (`pageIndexForOffset`, `pageSlotForOffset`) | `pageSize()` | Constant-return helper is not inlined into the proof obligation | Add a postcondition on `pageSize` proving `term > 0`, or bind and guard the local result |
| `lib/guests/routes.bv:33-34` (`routeNeighbors`) | `world.width` | Helper does not require a valid `CrowdMap`; `routeMapValid` implication is not local | State a `world.width > 0` precondition and prove callers, or handle invalid width before division |
| `lib/rides/crowd.bv:86,134` (`advanceCrowd`) | `guests::Length` | Entry guard establishes nonzero, but later `guests = crowdReplace(...)` assignments may change the list and invalidate the fact | Establish a length-preserving postcondition on `crowdReplace`, or re-check `guests::Length != 0` after the mutation |
| `src/editor.bv:121-150` (`window`) | `rowH` | Clamp assignment `when rowH < 1 { rowH = 1; };` is not turned into a nonzero fact for later divisions | Add a direct nonzero guard/contract, or extract a clamped-row helper with a proven positive result |
| `src/layout.bv:109-111` (`alignUp`) | `alignment` | Exported layout helper lacks a positive-alignment precondition | Add `[alignment > 0]` and prove callers, or reject `alignment <= 0` before division |
| `lib/pixel.bv:62-63` (`pixChannel`) | `shift` | No precondition; internal callers pass `1`, `256`, `65536` | Add `[shift != 0]` precondition (constant call sites prove) or guard inside |
| `index.rbv:2484` (editor row calculation) | `zoom` | `canvasZoom()` returns a value not proven nonzero by the call site | Add a proven-positive contract to `canvasZoom` or clamp to a positive local before dividing |

Imported modules repeat a few of these diagnostics inside `index.rbv`
(for example `pageSize` through `lib/graphics/framebuffer.bv` and `hz`/`voice.period`
through the mixer import); those are the same source sites above, not extra
obligations.

## Next action

The promotion gate is behaving correctly. Complete the division-proof migration
in AssemBLOCK using explicit guards, preconditions/postconditions, or
length/invariant-preserving helpers; then rerun the gate. A new baseline commit
may be pinned only after its migration and verification are reviewed, and the
candidate compiler still must not gain AssemBLOCK-specific logic.
