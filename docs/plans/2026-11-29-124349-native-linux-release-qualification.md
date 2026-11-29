---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T12:43:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b70aa0b33d8d6287deb292c975eabbc78e1c7a18"
supersedes: []
superseded_by: []
related: ["2026-11-29-114936-native-web-readiness-and-artifacts.md"]
---

# Native Linux release qualification

## Purpose

Qualify an x86-64 Linux compiler archive that a user can unpack and run from their own project.

## Approach and alternatives

Fix the reproduced compiler and distribution defects, then qualify one immutable package on a clean supported host.

The proposed support floor is native x86-64 Linux with a named LLVM toolchain. AArch64 has compile-time corpus coverage; runtime support would need its own execution evidence. Browser qualification is tracked separately.

## Scope and documentation

The compiler reports 0.3.0, the changelog opens at 0.5.0, and release notes and packaging defaults say 0.1.0-preview. GitHub already distributes a v0.2.0 tarball. Choose the intended version, minimum Linux/toolchain requirements, and support surface before tagging. Use the same version in the binary, archive, notes and tag. [Existing release](https://github.com/Randozart/briev-lang/releases/tag/v0.2.0)

## Verification

- Use exact outputs, archive inventory and checksums, post-merge ownership controls, and CI results for the tagged revision.

## Results and evidence

Assessment of `b70aa0b33` on 29 November 2026. Local audit artifacts are in `/tmp/briev-native-qual.X1dzHb/`. The archive was built from the working checkout, and its checksum verified. These are the remaining decisions and acceptance checks.

| Finding | Release acceptance |
|---|---|
| The [pointer reflection reproducer](../../BUGS.md) still fails in the packaged release compiler. Storing `s::Ptr as Int` produces an SSA pointer where an integer is required. | Fix lowering. Require the native program to verify, link and behave correctly at O0 and O3. Compare pointer round-trip behavior without pinning a process address. |
| The extracted compiler printed `hello from briev` when invoked from the unpacked directory. The same binary, input and options from a sibling working directory failed to find the prelude plugins. Setting `BRIEV_HOME` explicitly made it pass. | Either resolve packaged resources relative to the executable or make the environment requirement explicit in the installation instructions. Exercise the real archive from a separate project with an empty cache on a supported host. The existing [packaging test](../../tests/release_package.rs) uses a fixture compiler. |
| The [packager](../../scripts/package_release.sh) picked up 311 machine-local Cargo build files (129,809,001 bytes before compression) under `lib/ffi/native/target`. | Package from a controlled manifest; assert the archive contains the required compiler resources and no build caches. Build twice on clean inputs, compare hashes and download/extract the exact candidate archive. Pin the release build’s dependency resolution; the root Cargo.lock is currently ignored. |
| The source-checkout compiler produced `1.25` natively and `1.25000` through the interpreter for the same Float-to-String cast. Building the shipped `lib/ffi/init.bv` also failed because two imported modules export `count_char_loop`. | Add exact-output parity for the cast. Repair the import conflict or explicitly exclude the module from the supported distribution. |
| The [ownership regression](../../tests/list_struct_return.rs) passed on the merged source with both emitters at O0 and O3. The native [Float64 fixture](../../tests/tier1/float64_precision.bv) also matched its golden output. | Keep both checks. Triage open numeric issues against their original reproducers, including fractional JSON at binary64 precision. |
| At audit time the bodies census had passed. Main CI, emitted IR verification and fuzzing were in progress. The [scheduled memory campaign](../../.github/workflows/memory.yml) covers families 0–4 and allows family 1 to fail. | Record final candidate CI results, run the ownership families 0–7 with detectors active, and classify failures. Run one representative downstream native application with the extracted toolchain and verify its observable output. [Candidate CI](https://github.com/Randozart/briev-lang/actions/runs/46258207792) |

The clean-host install, independent reproducibility build, full detector campaign and downstream qualification remain open. The scope of this audit was diagnosis; none of those gates has been signed off.

## Change history

- 2026-11-29T12:43:49+01:00 — Plan created before implementation.
