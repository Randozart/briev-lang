# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""The required quick/verifier test selections, independent of the Rust runner."""

import os
from dataclasses import dataclass


# Cargo's flag is --profile; nextest reserves --profile for nextest profiles and
# accepts --cargo-profile for Cargo build profiles on both list and run.
CHECKED_PROFILE = "checked"
CHECKED_PROFILE_ENV = "BRIEV_CHECKED_PROFILE"


@dataclass(frozen=True)
class Suite:
    package: str
    kind: str
    name: str
    skip: tuple = ()
    only: tuple = ()

    @property
    def identity(self):
        return f"{self.package}/{self.kind}/{self.name}"

    @property
    def wire_name(self):
        return f"{self.package}::{self.name}"

    def target_args(self):
        return ["--lib"] if self.kind == "lib" else ["--test", self.name]

    def filters(self):
        if self.only:
            return ["--include-ignored", "--exact", *self.only]
        return [arg for name in self.skip for arg in ["--skip", name]]


# 2026-11-15: one list fixes the five-suite cargo fallback coverage loss.
# Extend this list for both runners; retire only if Cargo gains a shared suite manifest.
QUICK_INTEGRATIONS = (
    "diagnostics",
    "hir_snapshots",
    "hold_law",
    # #290: electronics bodyless proof contracts, BOM/connectivity parity,
    # and missing-component-definition refusal.
    "electronics_contracts",
    "publish_reclamation",
    "deterministic_transitions",
    "unit_test_blocks",
    "interpreter_corpus_parity",
    "hir_reclamation_parity",
    "reduction_scripts",
    "verify_report",
    "integer_wrapping",
    "cli_args_test",
    "comptime_build_inputs",
    "gate_runner",
    # 2026-12-08 (G1/G3): per-commit stdout-differential and memory-safety
    # floors. tier1_corpus_compiles_links_and_runs pins 147 .golden sidecars
    # (floor >= 130); per_commit_memory_safety_gate runs 8/8 families under
    # ASan. Both are fast enough for the quick gate.
    "daily_use_smoke",
    "memory_campaign",
    # 2026-12-08 (Stage 2): IR skeleton pins (floor >= 15).
    "ir_skeleton",
    # 2026-12-09: the process-exit path, built and RUN. `endprogram` goes
    # through the stdlib's `SysCall#("Exit", ...)`; when a quoted op name
    # stopped resolving, every `endprogram` segfaulted and nothing in the
    # quick gate noticed — this suite existed and was never selected. Seven
    # real programs build+run in ~11s.
    # 2026-12-09: body-terminator symmetry (SPEC §5.3). `}` and `};` must
    # parse to the same program after every body; the formatter round-trip is
    # the oracle. Pure parser, no build — runs in milliseconds.
    "body_terminator_symmetry",
    "endprogram_status",
    # 2026-12-08 (Stage 3): random program generation (50 programs, floor >= 50).
    "bv_stress",
    # 2026-12-10 (W3'): the escape-hatch veto. `Free#` of a value the ownership
    # analysis proved escapes is a use-after-free (it found 11 such sites in
    # lib/std, all `Free#` of the String header they were about to return).
    # Compiled-here-and-run, ~7s.
    "escape_free_ownership",
    # 2026-12-11: projection intrinsics (StringData#): execution equality against
    # the header arithmetic it replaces.
    "projections",
    "proof_census",
    # 2026-12-24 (PE-2): linked-assembly + interpreter parity for the
    # effect-summary consumers (read-only attr and state-load reuse).
    "pe2_effect_consumer",
    # 2026-12-11: layout-arithmetic ratchet (ceiling + stale-record + exemption audit).
    "layout_arithmetic_census",
    # 2026-12-12: the run register's writer and its markdown contract.
    "run_record",
    # 2026-12-12: every harness-listed benchmark must compile (~5 min, no timing).
    "benchmark_compile",
    # 2026-12-10 (type-facts plan S2): `::StorageClass` — compile-time constant,
    # NotMaterialized is a real answer, and a declared coll may report it.
    "storage_class_reflection",
    # 2026-12-13: the `approx` numeric licence reaches CPU codegen (SPEC §2.4).
    # Three arms in ~5s: `approx` emits `reassoc contract`, the precise default
    # and `exact` emit nothing, both with positive floors.
    "float_licence",
    # 2026-12-13: float division is IEEE (no zero-check), integer still raises;
    # interpreter + emitter arms of the SPEC 2.4 numeric-domain split.
    "float_division_ieee",
    # 2026-12-13: ratchet on fixed test scratch paths under target/ (a constant
    # path is shared by every concurrent gate run).
    "scratch_path_isolation",
    # 2026-12-13: the census itself, so an unrun suite cannot go unnoticed — a
    # census that nothing runs is the thing it exists to prevent.
    "gate_census",
    # 2026-12-17: browser-heap regression for conditional String ownership.
    "rbv_owned_storage_wasm",
    # 2026-12-18 (#268): declared static publication, link validation, and
    # stale-output replacement for `brievc web`.
    "web_publish",
)
SOLVER_TESTS = (
    "solver_status_is_not_taken_from_model_or_error_text",
    "a_sat_model_named_unsat_cannot_prove_a_false_body_contract",
    "wrapping_addition_cannot_prove_unbounded_monotonicity",
)
# 2026-11-15: upstream's typed boundary adds an ignored real-Z3 regression.
# Require all six exact cases; retire this list for a shared per-test gate tag.
TYPED_BOUNDARY_TESTS = (
    "floating_increment_is_not_proven_by_integer_bitvectors",
    "a_float_local_cannot_acquire_integer_cancellation_guarantees",
    "a_floating_helper_cannot_launder_a_word_summary",
    "exceptional_division_is_not_certified_by_total_smt_arithmetic",
    "resolved_models_accept_only_the_supported_word_width",
    "a_global_float_cannot_be_treated_as_a_free_word",
)


def phases(mode):
    verifier = [
        [
            Suite("briev-verify", "lib", "briev_verify"),
            Suite("briev-verify", "test", "arithmetic_boundary"),
            Suite("briev-verify", "test", "call_fact_scope"),
        ],
        [Suite("briev-verify", "test", "solver_boundary", only=SOLVER_TESTS)],
        [Suite("briev-verify", "test", "typed_boundary", only=TYPED_BOUNDARY_TESTS)],
    ]
    if mode == "verifier":
        return verifier
    return [
        [Suite("briev-compiler", "lib", "briev_compiler", skip=("conformance_sweep",))],
        [Suite("briev-compiler", "test", name) for name in QUICK_INTEGRATIONS],
        *verifier,
    ]


def execution_batches(suites, runner, records):
    # TEMP: 2026-11-15: nextest 0.9.151's JSON reporter double-counts ignored
    # cases, whether enabled or skipped. Keep discovery on nextest and execute
    # affected binaries with Cargo; retire after both ignored-suite probes pass
    # on the pinned reporter. Unaffected binaries retain batched nextest runs.
    if runner != "nextest":
        return [("cargo", [suite]) for suite in suites]
    regular = [s for s in suites if not s.only and not records[s.identity]["ignored"]]
    batches = [(runner, regular)] if regular else []
    return batches + [("cargo", [suite]) for suite in suites if suite not in regular]


def cargo_command(suite, operation):
    command = ["cargo", "test"]
    # Cargo's own build-profile selector is --profile.
    if os.environ.get(CHECKED_PROFILE_ENV) == "1":
        command += ["--profile", CHECKED_PROFILE]
    command += [
        "--color",
        "never",
        "-p",
        suite.package,
        *suite.target_args(),
        "--",
    ]
    if operation == "run":
        return command + [
            "--format",
            "pretty",
            "--color",
            "never",
            "--test-threads=4",
            *suite.filters(),
        ]
    command += ["--list", "--format", "terse"]
    return command + (["--ignored"] if operation == "ignored" else [])


def nextest_command(suites, operation):
    first = suites[0]
    if operation == "list":
        assert all(s.package == first.package for s in suites), "a nextest list must have one package"
    else:
        assert all(
            (s.package, s.skip, s.only) == (first.package, first.skip, first.only)
            for s in suites
        ), "a nextest phase must have one package/filter policy"
    targets = [arg for suite in suites for arg in suite.target_args()]
    command = ["cargo", "nextest", operation]
    # Nextest reserves --profile for its own profiles; its Cargo build profile
    # selector is --cargo-profile on both list and run.
    if os.environ.get(CHECKED_PROFILE_ENV) == "1":
        command += ["--cargo-profile", CHECKED_PROFILE]
    command += [
        "--color",
        "never",
        "-p",
        first.package,
        *targets,
        "--ignore-default-filter",
    ]
    if operation == "list":
        return command + ["--message-format", "json"]
    return command + [
        "-j",
        "8",
        "--retries",
        "0",
        "--no-fail-fast",
        "--no-tests",
        "fail",
        "--message-format",
        "libtest-json-plus",
        "--message-format-version",
        "0.1",
        "--",
        *first.filters(),
    ]
