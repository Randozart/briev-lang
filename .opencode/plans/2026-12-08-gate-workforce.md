# Gate Workforce: Promotion Loop, Struct-Let Bug, Nightly Campaign, Cross-Lane Output (2026-12-08)

Companion to `2026-12-08-stress-v2-and-counsel.md`. This plan takes the
detection machinery we just built (bv_stress v2, Counsel graduation, G1/G3)
and makes it a **workforce**: a bug the gate finds blocks the commit, gets
fixed, and becomes a permanent fixture.

## Current state (baseline)

| Item | State |
|---|---|
| bv_stress v2 | Landed (`6fd58fb5c`): 4 shapes, 4 oracles, mutation, minimiser, floors, controls. Per-commit ~2 min. |
| Counsel | Landed: census floor (proven ≥ 2), blocking CI, 4 locally-proven + 1 SMT contract. |
| G1/G3 | Landed: golden floor (147 pinned, ≥ 130), per-commit corpus sweep. |
| G2 (cross-lane output parity) | Deferred: `cross_target_ir.sh` validates IR only; no runtime output comparison. |
| Promotion loop | **Broken**: `save_finding` writes a file + index, but the test passes. 14 findings in `tests/bv_stress_findings.txt` are a dead letter box. |
| Struct-let node-body bug | Open (`BUGS.md`): 8 of the 14 findings are this segfault. |
| Semantic divergences | 6 of the 14 findings are real miscompiles (rc 146/184/50/86/64/124) — the differential caught them, but they're untriaged. |

## What the findings file actually contains

```
finding-42-2   rc=139  struct-let node-body segfault
finding-42-3   rc=139  struct-let node-body segfault (enum shape)
finding-42-5   rc=64   semantic divergence (int-arith)
finding-42-6   rc=139  struct-let node-body segfault
finding-42-8   rc=124  semantic divergence (int-arith)
finding-42-10  rc=139  struct-let node-body segfault
finding-42-12  rc=146  semantic divergence (int-arith)
finding-42-13  rc=184  semantic divergence (list-accum)
finding-42-14  rc=139  struct-let node-body segfault
finding-42-16  rc=50   semantic divergence (list-accum)
finding-42-17  rc=86   semantic divergence (list-accum)
finding-42-18  rc=139  struct-let node-body segfault
finding-42-19  rc=139  struct-let node-body segfault
finding-42-22  rc=139  struct-let node-body segfault
```

8 × struct-let segfault (the known open bug), 6 × genuine semantic divergences
(real miscompiles the differential caught but nobody triaged).

## Workstream 1: Close the promotion loop (highest ROI)

### Problem

`save_finding` persists a minimal repro and appends an index line, then the
test passes. The gate finds bugs but doesn't block on them. This is the BUGS
#2 principle violated: a gate that passes while a known bug exists is worse
than no gate.

### Design

1. **`save_finding` returns a `Finding` struct** (seed, idx, path, note) instead of
   writing silently.
2. **`record_exit_mismatch` collects findings** into `Gate.findings: Vec<Finding>`.
3. **The test asserts `findings.is_empty()`** — any finding fails the commit with
   a clear message pointing at the minimal repro and the fixture that needs
   to be created.
4. **A `BRIEV_STRESS_ALLOW_FINDINGS=1` env var** lets a developer acknowledge
   findings (e.g. after triaging them into fixtures) without failing the gate.
   This is the escape hatch: the gate blocks by default, but a developer can
   acknowledge a finding after fixing it.

### Why this matters

Right now, a bug that the gate finds can ship green. The next time someone
runs the gate, they see 14 findings in the manifest and have to triage them
by hand. If the gate blocks on findings, the bug can't ship — it must be
fixed or acknowledged before the commit lands. This turns the detector into
a **blocker**, which is the whole point of having a gate.

### Files

- `tests/bv_stress.rs`: `save_finding` → returns `Finding`; `record_exit_mismatch`
  collects; test asserts `findings.is_empty()` (or `BRIEV_STRESS_ALLOW_FINDINGS=1`).
- `docs/architecture/compiler-correctness.md`: Stage 3 section updated to
  describe the promotion loop.
- `BUGS.md`: the struct-let entry gets a "gate blocks" note.

## Workstream 2: Fix the struct-let node-body segfault

### Repro

```briev
struct P { x: Int; y: Int; };
node entry [beginprogram][true] {
  let o: P;
  o.x = 5;
  o.y = 6;
  endprogram o.x + o.y;
};
```

`brievc check` says OK, native segfaults (rc 139), interpreter fails.

### Root cause (from BUGS.md)

The node body's local storage goes through the state/arena path. A bare struct
declaration in a node body allocates a `%State` slot but no struct image. The
defn path allocates the struct image, zeroes it, and binds a boxed-word handle
(fix `b8983c200`). The node path doesn't take that route.

### Fix

1. **Route the node's bare struct declaration through the same image-allocation
   helper** the defn path uses. The node body's local storage should allocate
   a struct image (zeroed) and bind a handle, exactly like the defn path.
2. **Add a tier1 fixture** `tests/tier1/struct_bare_let_node.bv` with a `.golden`
   sidecar (stdout: the exit value) so the corpus sweep pins it.
3. **Add the node-body shape to the generator** so the differential gate
   exercises it (the generator currently keeps struct work in a defn to avoid
   the known-crash noise; once fixed, the node-body shape is a valid generated
   variant).
4. **Close the BUGS.md entry** with the fix commit and the fixture name.

### Files

- `src/backend/llvm/` (or wherever the node body's local storage is emitted):
  route bare struct declarations through the image-allocation helper.
- `tests/tier1/struct_bare_let_node.bv` + `.golden`: new fixture.
- `tests/bv_stress.rs`: add the node-body shape to the generator.
- `BUGS.md`: close the entry.
- `docs/architecture/compiler-correctness.md`: note the fix.

## Workstream 3: Nightly stress campaign

### Design

The per-commit budget is ~2 min (12 generated, 4 O-diff, 2 ASan, 8 mutants).
The env knobs (`BRIEV_SEED`, `BRIEV_STRESS_N`, `_ODIFF`, `_ASAN`, `_MUTFIX`,
`_MUT`) are ready for a deep run. Add a **nightly CI job** that runs the same
test with much larger counts:

```yaml
stress-nightly:
  name: bv_stress nightly campaign
  runs-on: ubuntu-24.04
  timeout-minutes: 120
  steps:
    - uses: actions/checkout@v4
    - uses: ./.github/actions/compiler-tools
      with:
        cache-key: stress-nightly
    - uses: ./.github/actions/use-ci-compiler
      with:
        artifact: ${{ needs.compiler.outputs.artifact }}
    - name: Nightly stress campaign
      env:
        BRIEV_SEED: "7"  # different seed from per-commit (42)
        BRIEV_STRESS_N: "500"
        BRIEV_STRESS_ODIFF: "100"
        BRIEV_STRESS_ASAN: "50"
        BRIEV_STRESS_MUTFIX: "30"
        BRIEV_STRESS_MUT: "3"
        BRIEV_STRESS_ALLOW_FINDINGS: "0"  # block on findings
      run: cargo test --release --test bv_stress
```

### Why nightly, not per-commit

The per-commit gate is sized for ~2 min. A deep run (500 programs, 100 O-diff,
50 ASan, 30 mutants) is ~20–40 min, which is too slow for a per-commit gate but
perfect for a nightly campaign. The nightly job runs on a different seed (7) so
it explores different programs than the per-commit gate (42). Findings from the
nightly job are triaged the next day and promoted to fixtures.

### Files

- `.github/workflows/ci.yml`: add `stress-nightly` job (scheduled, not push-triggered).
- `docs/architecture/compiler-correctness.md`: describe the nightly campaign.

## Workstream 4: Cross-lane output parity (G2)

### Current state

`scripts/cross_target_ir.sh` validates IR validity across triples (wasm32,
aarch64, riscv64) but does **not** capture runtime output. The invariant is
"the emitted IR is valid" — not "the program produces the same output on every
lane."

### Design

Extend `cross_target_ir.sh` (or add a new script) to **run** each program on
every lane and compare stdout:

1. **wasm32**: build with `--triple wasm32-unknown-wasi`, link with
   `wasm32-unknown-wasi-clang`, run with `wasmtime`.
2. **aarch64**: build with `--triple aarch64-unknown-linux-gnu`, link with
   `aarch64-linux-gnu-gcc`, run with `qemu-aarch64`.
3. **riscv64**: build with `--triple riscv64-unknown-none`, link with
   `riscv64-unknown-linux-gnu-gcc`, run with `qemu-riscv64`.

The corpus is the same self-calibrating set as the IR-validity gate: fixtures
that legitimately fail natively drop out. The invariant becomes: "a program
that runs correctly on the host lane must produce the same stdout on every
lane."

### Toolchain

The CI runner needs: `wasmtime`, `aarch64-linux-gnu-gcc`, `riscv64-unknown-
linux-gnu-gcc`, `qemu-aarch64`, `qemu-riscv64`. The `compiler-tools` action
already installs `clang`, `lld`, `llvm`, `build-essential`, `spirv-tools`, and
`z3` — we need to add the cross toolchain and QEMU.

### Why this is the biggest lift

This is the one gate that catches **lane-specific miscompiles** — the exact
class of bug the wasm32 width-channel saga was. The host lane is where most
bugs surface, but a lane-specific defect (e.g. a width conversion that works
on x86_64 but not on wasm32) is invisible to the host-lane gates. Cross-lane
output parity is the only gate that can catch those.

### Files

- `scripts/cross_target_ir.sh` (or `scripts/cross_target_output.sh`): add
  runtime output comparison.
- `.github/actions/compiler-tools/action.yml`: install cross toolchain + QEMU.
- `.github/workflows/ci.yml`: wire the new gate into the `native` job (or a
  separate job).
- `docs/architecture/compiler-correctness.md`: describe G2.

## Execution order

1. **Workstream 1** (promotion loop): small, high ROI. Blocks the commit on
   findings. Do this first so the other workstreams' findings are blocked
   (not just logged).
2. **Workstream 2** (struct-let bug): the one real defect the gate found. Fix
   it, add the fixture, close the BUGS entry.
3. **Workstream 3** (nightly campaign): wire the env knobs into a scheduled CI
   job. Low risk, high coverage.
4. **Workstream 4** (G2): the biggest lift. Cross-lane output parity. Do this
   last — it's the most work but also the biggest coverage win.

## Open questions

1. **Workstream 1**: should the gate block on *all* findings, or only on
   *new* findings (findings not already in the manifest)? A finding that's
   already in the manifest is a known bug — blocking on it again is noise.
   The natural design: block on findings *not already in the manifest*, and
   require the developer to promote each one to a fixture (which removes it
   from the manifest) or acknowledge it with `BRIEV_STRESS_ALLOW_FINDINGS=1`.

2. **Workstream 2**: where exactly is the node body's local storage emitted?
   The fix needs to find the codegen path that allocates `%State` for a node
   body and route bare struct declarations through the image-allocation helper.
   This is the "next probe" noted in BUGS.md.

3. **Workstream 3**: should the nightly job run on every push (like the other
   jobs) or on a schedule (e.g. nightly)? The natural answer: on a schedule
   (GitHub Actions `schedule` trigger), so it doesn't block PRs. But a
   `workflow_dispatch` trigger lets a developer run it on demand.

4. **Workstream 4**: does the CI runner have the cross toolchain + QEMU? If
   not, the `compiler-tools` action needs to install them. This is a
   prerequisite for G2.

## Documentation

- `docs/architecture/compiler-correctness.md`: Stage 3 section updated to
  describe the promotion loop; G2 section updated to describe cross-lane
  output parity.
- `BUGS.md`: struct-let entry closed with the fix commit and fixture name.
- Plan execution record updated for each workstream.
