---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T12:49:27+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f7f236802867f7e17b6d0252aa04ca6bc2456a9e"
supersedes: []
superseded_by: []
related: ["2026-11-29-124349-native-linux-release-qualification.md"]
---

# First intentional stable native release

## Purpose

Deliver the first intentionally stable Briev native release for x86-64 Linux, with evidence for the exact archive users receive.

## Release decision

On 29 November 2026 Randy confirmed that the published v0.2.0 was accidental. Treat this work as the first intentional stability commitment. Choose a fresh version before cutting the candidate. Use the same identifier in Cargo metadata, CLI output, release notes, tag, archive name and checksum file. Explain the old publication in the new notes so existing downloaders can identify the supported artifact. Any change to the existing GitHub release is a separate decision.

The proposed first support tier is hosted x86-64 Linux. Name the oldest distribution, libc and LLVM toolchain actually exercised, and document the install command and supported language surface. Publishing a separate native claim lets browser, GPU, electronics and silicon qualification proceed at their own pace. If native and web are advertised together, both need execution evidence on the candidate.

## Baseline

The [native audit](2026-11-29-124349-native-linux-release-qualification.md) exercised compiler revision `b70aa0b33`. The returned-collection regression passed through both emitters at O0 and O3. The native Float64 fixture matched its golden file. The packaged compiler built hello inside the unpacked directory; a sibling project exposed a resource discovery failure. The origin-story documentation was pushed at `f7f236802`. These results establish starting conditions for the following work.

## Work in order

| Step | Deliverable | Exit evidence |
|---|---|---|
| 1. Fix native pointer conversion | Start with the audit’s `s::Ptr as Int` reproducer. Trace the value and LLVM width across reflection, cast and store. Repair the general conversion path. | The original failure reproduces before the change. Afterward the emitted module verifies, links and executes at O0/O3. Check the converted pointer refers to the original storage, with runtime data and no fixed numerical address. Run the existing cross-target gate for width regressions. |
| 2. Close the other reproduced semantic gaps | Bring interpreter and native Float-to-String formatting into agreement with the specified lane. Resolve the conflicting imports in the shipped FFI initializer or document and enforce a narrower distribution. Triage issues 151 and 153–155 against their original programs, including fractional JSON. | Exact-string comparisons, a build of the affected importer, and a recorded disposition for each reproducer. A reproducible wrong result on the supported surface blocks release. |
| 3. Make the distribution installable and reproducible | Use an explicit package inventory and pinned dependency resolution. Resolve resources from the documented install layout. Put prerequisites and a first build in the packaged instructions. | Two independent clean builds in the declared environment produce identical archive hashes. Inspect membership for required resources and stray caches. On a machine without the checkout or a warm cache, verify the checksum, unpack, build from a separate project directory and compare program output. Record required environment settings. |
| 4. Exercise the stability claim | Freeze a candidate SHA. Run workspace, verifier, native parity, emitted-IR, determinism and applicable toolchain-matrix gates. Exercise ownership families 0–7 with sanitizer/Valgrind execution confirmed. Run a representative downstream program with the extracted compiler, pinned inputs and an output oracle. | Record SHA, tool versions, archive hash, selected and executed counts, detector runs, raw logs and downstream output. Triage skips, crashes, divergences and unexpected diagnostics. The historical [memory workflow](../../.github/workflows/memory.yml) and [ownership test](../../tests/list_struct_return.rs) provide starting points. |
| 5. Release decision | Write candidate-specific release notes with support boundaries, known limitations, install instructions and the accidental-publication clarification. Randy reviews the exact candidate and hash for publication. | On approval, publish those same qualified bytes and checksum, download them from the public release and repeat the install smoke. If the candidate changes, rebuild and requalify before publishing. |

## First implementation task

Run the recorded pointer program with the release compiler and retain the rejected IR. Add a failing native regression with an observable round-trip before changing lowering. The first review should contain the cause, the regression and the general fix. Packaging work can proceed independently once the support and installation layout are chosen.

## Status

Planning complete. The five implementation and release steps are pending. The stable version number and minimum host/toolchain remain open until selected and tested.

- 2026-11-29T12:57:42+01:00 — Randy selected version 1.0.0 and accepted Ubuntu as the support floor. Use the proposed Ubuntu 24.04 x86-64 floor; confirm the system LLVM and libc through clean-host execution before publishing. OpenVINO’s public Ubuntu 24.04 GitHub Actions workflow separates build, package and sample jobs: https://github.com/openvinotoolkit/openvino/blob/master/.github/workflows/ubuntu_24.yml . Use that artifact-consumer pattern for Briev; no private Jenkins configuration was inspected.

### Ubuntu candidate qualification

1. Build the candidate archive on Ubuntu 24.04 x86-64. Record the source SHA, package versions for clang and libc, archive inventory and SHA-256 alongside the artifact.
2. In a separate Ubuntu 24.04 job, download the archive and checksum. Start without the source checkout, install only the documented prerequisites, unpack, and invoke the packaged compiler from a separate project directory with BRIEV_HOME unset. Compile and run the packaged example and compare stdout and exit status with the expected results.
3. Retain both job logs and the digest consumed by the second job. A missing runtime file, a dependency on the checkout, or an output mismatch blocks promotion of those bytes. Rebuilding for publication invalidates the artifact test.

The first pointer regression now passes on the development host with both emitters at O0 and O3. The quick gate passed. These results cover the local fix. Qualification on the proposed Ubuntu floor remains open.

### Local qualification, 2026-11-29

- The reflected local pointer round trip runs at O0/O3 on both emitters.
  The pointer work passed 130 IR checks on each of aarch64 Linux and wasm32
  WASI. With MovieLens 100K supplied, all three native toolchain-matrix rows
  ran on clang 23.1.5.
- The original #151 guard order and node examples check, including the trap
  variant. The #153 explicit Float64 cast needed a second fix. The exact
  trillion now survives both an annotation and an explicit cast, while a
  widened Float32 still differs by 4096. The original #154 formatter and
  #155 fractional JSON programs produced 1e+12 and 900000000.
- The FFI initializer now builds, and the reference formatter trims 1.25
  correctly. An extracted archive compiled hello in a separate project
  with a fresh cache. The kiosk parser at 867b48a62d06908e6b2b8823b96c49db1c241513
  exposed two missing destination bounds in the shipped ONNX library. Its
  conv.onnx program produced x followed by 0 with those bounds declared.
- Valgrind reproduced the residual family 1 leak on the development host.
  The nine-byte reproducer passed with both emitters after receiver tracking
  was corrected. Release qualification still requires the final source and
  archive, full test results, and independent Ubuntu builds.
