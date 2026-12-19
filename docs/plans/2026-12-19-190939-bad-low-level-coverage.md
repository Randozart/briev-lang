---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T19:09:39+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "469c65ac0f32af90b78c5a180b17b36967b4fe07"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-10-19-bad-assembly-plus.md"]
---

# .bad low-level coverage

## Purpose

Record the deferred .bad coverage design discussed with AssemBLOCK and the existing constraints.

## Approach and alternatives

Use representative assembly workloads to define target coverage, document portability and explicit native escape, then specify SIMD, stdlib and Wasm acceptance.

- A catalogue-first approach can list mnemonics without exercising ABI, feature or memory effects. Use complete workload fixtures to prioritize and qualify coverage.

## Scope and documentation

Briev design documentation and discovery links only. Baseline 469c65ac0 plus concurrent unrelated work. Keep AssemBLOCK ABI-001 first.

## Verification

- Check relative links, inspect current .bad site and raw behavior, compare the design with the AssemBLOCK roadmap, and run whitespace checks.

## Deferred design

Qualify targets with complete assembly workloads. [Pico startup](https://github.com/raspberrypi/pico-sdk/blob/master/src/rp2_common/pico_crt0/crt0.S)
and [Linux entry code](https://codebrowser.dev/linux/linux/arch/x86/entry/entry_64.S.html)
exercise reset, image layout, and privileged state. [Go stack switching](https://github.com/golang/go/blob/master/src/runtime/asm_amd64.s)
exercises ABI, stack, and register preservation. [FFmpeg's VP9 dispatch](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/x86/vp9dsp_init.c)
exercises CPU feature selection and interchangeable optimized routines.

1. **Native coverage and effects.** Record instruction forms, widths,
   register banks and aliases, flags, stack and memory effects, privilege
   requirements, and ISA extensions. Include sections, alignment,
   relocations and exact encodings where a workload requires them. Use
   portable operations for equivalent observable behavior and expose
   target-only forms explicitly. Keep `raw <target>` available for exact
   assembler text and treat its effects as unknown wherever the verifier
   lacks evidence.
2. **SIMD.** Start with fixed-width vectors on x86-64 and AArch64. Begin
   with unsigned saturating byte add, then use a sprite blitter to exercise
   shuffles, alignment and tails. Current `site` rows choose by family.
   Variants within a family need explicit feature requirements and a
   selection rule. Qualify SVE and RVV separately with tests for vector
   length, predicates and inactive lanes.
3. **Standard library.** Extend the existing `std/bad` modules with
   inspectable routines such as byte search, overlap-safe move, saturating
   byte arithmetic, and pixel blending. Make ABI, inputs, outputs, memory
   effects and clobbers visible. Compare every optimized variant against a
   scalar reference on the same fixtures, including odd lengths, aliasing
   where allowed, and missing CPU features. Let AssemBLOCK expose the
   routine's source and selected implementation.
4. **WebAssembly.** Evaluate a backend that models typed locals, the operand
   stack, structured branches, calls and linear memory. Qualify a standalone
   scalar module in a Wasm engine before adding `v128` operations. The
   current native register-mapping tables do not provide this lowering.

AssemBLOCK's active ABI-001 package comes first. Its roadmap places
inspectable library routines under LIB-001, native capabilities under
SYS-002 and NATIVE-001, the sprite blitter under PERF-002, and privileged
machine control under the boot milestones. AssemBLOCK can offer Wasm once
Briev qualifies the backend. An emitted variant that differs from the
reference on declared observables fails qualification. Performance claims
require native measurements.

## Results and evidence

Documentation-only design capture completed on 2026-12-19. The plan and its
links to the AssemBLOCK coverage roadmap record deferred workloads, SIMD,
stdlib and Wasm requirements without changing compiler behavior. All three
touched Markdown files passed local relative-link checking (zero missing
targets) and `git diff --check`. The baseline checkout also contains unrelated
in-progress language work, which is preserved outside this documentation slice.

## Change history

- 2026-12-19T19:09:39+01:00 — Plan created before implementation.

- 2026-12-19T19:55:00+01:00 — Completed the documentation slice after local relative-link and whitespace checks.
