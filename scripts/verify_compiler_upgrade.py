#!/usr/bin/env python3
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Verify a candidate Briev compiler against an unchanged AssemBLOCK export.

This is a release/upgrade gate, not a compiler feature: it exports the pinned
AssemBLOCK commit into a temporary directory, runs the candidate compiler's
`check` and browser `build`, then runs AssemBLOCK's full Chromium smoke with the
candidate compiler. Missing host prerequisites are reported as `unavailable`,
never as success.
"""

from __future__ import annotations

import argparse
import dataclasses
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path
from typing import Any, Mapping, Sequence

DEFAULT_ASSEMBLOCK_REF = "75fcd13208d83b306ee6d83f2954423bf092cb2b"
SMOKE_COMPLETION = "Passed portrait editor and shipment.bad on AArch64 and RV64"

REQUIRED_TOOLS = (
    "git",
    "node",
    "llc",
    "wasm-ld",
    "aarch64-linux-gnu-as",
    "aarch64-linux-gnu-ld",
    "riscv64-linux-gnu-as",
    "riscv64-linux-gnu-ld",
    "qemu-aarch64",
    "qemu-riscv64",
)

NODE_PLAYWRIGHT_PROBE = (
    "const { chromium } = require('playwright');"
    "const fs = require('fs');"
    "const executable = chromium.executablePath();"
    "if (!fs.existsSync(executable)) {"
    "  console.error('Chromium executable missing: ' + executable);"
    "  process.exit(3);"
    "}"
    "console.log(executable);"
)

EXIT_CODES = {"passed": 0, "failed": 1, "unavailable": 2}


@dataclasses.dataclass
class StepResult:
    name: str
    status: str
    exit_code: int | None = None
    seconds: float = 0.0
    log: str | None = None

    def as_dict(self) -> dict[str, Any]:
        return dataclasses.asdict(self)


@dataclasses.dataclass
class GateResult:
    status: str
    phase: str
    message: str
    candidate: str
    assemblock_repo: str
    assemblock_ref: str
    assemblock_commit: str | None = None
    briev_home: str | None = None
    evidence_dir: str | None = None
    steps: list[StepResult] = dataclasses.field(default_factory=list)
    diagnostic: str | None = None

    def as_dict(self) -> dict[str, Any]:
        payload = dataclasses.asdict(self)
        payload["steps"] = [step.as_dict() for step in self.steps]
        return payload


class GateStop(Exception):
    """Stop the gate at a deterministic status/phase with a user-facing reason."""

    def __init__(self, status: str, phase: str, message: str, diagnostic: str | None = None):
        super().__init__(message)
        self.status = status
        self.phase = phase
        self.message = message
        self.diagnostic = diagnostic


def find_executable(name: str, env: Mapping[str, str]) -> str | None:
    return shutil.which(name, path=env.get("PATH", os.defpath))


def resolve_briev_home(candidate: Path, explicit: str | None, env: Mapping[str, str]) -> Path:
    if explicit:
        home = Path(explicit).expanduser().resolve()
        if (home / "lib" / "std").is_dir():
            return home
        raise GateStop("unavailable", "prerequisites", f"--briev-home does not contain lib/std: {home}")
    configured = env.get("BRIEV_HOME")
    if configured:
        home = Path(configured).expanduser().resolve()
        if (home / "lib" / "std").is_dir():
            return home
        raise GateStop("unavailable", "prerequisites", f"BRIEV_HOME does not contain lib/std: {home}")
    for ancestor in candidate.parents:
        if (ancestor / "lib" / "std").is_dir():
            return ancestor.resolve()
    raise GateStop(
        "unavailable",
        "prerequisites",
        "cannot locate the Briev standard library; pass --briev-home or set BRIEV_HOME",
    )


def resolve_node_path(candidate: Path, explicit: str | None, env: Mapping[str, str]) -> str:
    if explicit:
        return explicit
    configured = env.get("NODE_PATH", "").strip()
    if configured:
        return configured
    for ancestor in candidate.parents:
        modules = ancestor / "node_modules"
        if (modules / "playwright").is_dir():
            return str(modules)
    return ""


def tail_text(path: Path, limit: int = 6000) -> str:
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""
    return text[-limit:].strip()


def run_logged(
    name: str,
    command: Sequence[str],
    cwd: Path,
    env: Mapping[str, str],
    log_path: Path,
) -> StepResult:
    log_path.parent.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()
    with log_path.open("w", encoding="utf-8") as log:
        log.write("$ " + " ".join(command) + "\n")
        log.flush()
        try:
            completed = subprocess.run(
                list(command),
                cwd=cwd,
                env=dict(env),
                stdout=log,
                stderr=subprocess.STDOUT,
                check=False,
            )
            exit_code = completed.returncode
        except FileNotFoundError as error:
            log.write(f"\ncommand unavailable: {error}\n")
            raise GateStop("unavailable", name, f"{command[0]} is unavailable: {error}") from error
    return StepResult(name=name, status="passed" if exit_code == 0 else "failed",
                      exit_code=exit_code, seconds=time.monotonic() - started, log=str(log_path))


def prereq_failure(message: str) -> GateStop:
    return GateStop("unavailable", "prerequisites", message)


def check_prerequisites(
    candidate: Path,
    assemblock_repo: Path,
    briev_home: Path,
    node_path: str,
    env: Mapping[str, str],
) -> tuple[dict[str, str], Path]:
    if not candidate.is_file():
        raise prereq_failure(f"candidate compiler not found: {candidate}")
    if not os.access(candidate, os.X_OK):
        raise prereq_failure(f"candidate compiler is not executable: {candidate}")
    if not assemblock_repo.is_dir():
        raise prereq_failure(f"AssemBLOCK repository not found: {assemblock_repo}")

    missing = [tool for tool in REQUIRED_TOOLS if find_executable(tool, env) is None]
    if missing:
        raise prereq_failure("missing prerequisite executable(s): " + ", ".join(missing))

    node = find_executable("node", env)
    assert node is not None
    probe_env = dict(env)
    if node_path:
        probe_env["NODE_PATH"] = node_path
    probe = subprocess.run(
        [node, "-e", NODE_PLAYWRIGHT_PROBE],
        env=probe_env,
        capture_output=True,
        text=True,
        check=False,
    )
    if probe.returncode != 0:
        detail = (probe.stderr or probe.stdout).strip()
        raise prereq_failure(
            "Playwright module or Chromium executable is unavailable"
            + (f": {detail}" if detail else " (pass --node-path or set NODE_PATH)")
        )

    git = find_executable("git", env)
    assert git is not None
    return {"git": git, "node": node}, Path(probe.stdout.strip().splitlines()[-1])


def resolve_commit(git: str, repo: Path, ref: str, env: Mapping[str, str]) -> str:
    probe = subprocess.run(
        [git, "-C", str(repo), "rev-parse", "--verify", f"{ref}^{{commit}}"],
        env=dict(env),
        capture_output=True,
        text=True,
        check=False,
    )
    if probe.returncode != 0:
        raise prereq_failure(f"AssemBLOCK commit not found in {repo}: {ref}")
    commit = probe.stdout.strip()
    if not commit:
        raise prereq_failure(f"AssemBLOCK commit resolved empty in {repo}: {ref}")
    return commit


def export_commit(git: str, repo: Path, commit: str, destination: Path, tar_path: Path,
                  env: Mapping[str, str]) -> None:
    archive = subprocess.run(
        [git, "-C", str(repo), "archive", "--format=tar", "--output", str(tar_path), commit],
        env=dict(env),
        capture_output=True,
        text=True,
        check=False,
    )
    if archive.returncode != 0:
        detail = (archive.stderr or archive.stdout).strip()
        raise GateStop("failed", "export", f"git archive failed for {commit}", detail)
    destination.mkdir(parents=True, exist_ok=True)
    try:
        with tarfile.open(tar_path, "r:*") as archive_file:
            try:
                archive_file.extractall(destination, filter="data")
            except TypeError:  # Python without PEP 706 filter support.
                archive_file.extractall(destination)
    except (OSError, tarfile.TarError) as error:
        raise GateStop("failed", "export", f"could not extract AssemBLOCK export: {error}") from error


def require_artifacts(source: Path) -> None:
    # The default build is a self-contained HTML bundle: brievc removes the
    # redundant intermediate wasm/LLVM files after embedding them. Smoke then
    # executes the bundle, which is the browser artifact this gate protects.
    artifact = source / "build" / "index.html"
    if not artifact.is_file() or artifact.stat().st_size == 0:
        raise GateStop("failed", "build", "candidate build did not produce nonempty build/index.html")


def run_gate(args: argparse.Namespace, environ: Mapping[str, str] | None = None) -> GateResult:
    env = os.environ if environ is None else environ
    candidate = Path(args.brievc).expanduser().resolve()
    assemblock_repo = Path(args.assemblock_repo).expanduser().resolve()
    result = GateResult(
        status="failed",
        phase="prerequisites",
        message="gate did not finish",
        candidate=str(candidate),
        assemblock_repo=str(assemblock_repo),
        assemblock_ref=args.assemblock_ref,
    )
    export_dir: Path | None = None
    tar_path: Path | None = None
    try:
        if not candidate.is_file():
            raise prereq_failure(f"candidate compiler not found: {candidate}")
        if not os.access(candidate, os.X_OK):
            raise prereq_failure(f"candidate compiler is not executable: {candidate}")
        if not assemblock_repo.is_dir():
            raise prereq_failure(f"AssemBLOCK repository not found: {assemblock_repo}")
        briev_home = resolve_briev_home(candidate, args.briev_home, env)
        result.briev_home = str(briev_home)
        node_path = resolve_node_path(candidate, args.node_path, env)
        tools, chromium_path = check_prerequisites(candidate, assemblock_repo, briev_home, node_path, env)
        result.diagnostic = f"Chromium: {chromium_path}"
        commit = resolve_commit(tools["git"], assemblock_repo, args.assemblock_ref, env)
        result.assemblock_commit = commit

        if args.evidence_dir:
            evidence_dir = Path(args.evidence_dir).expanduser().resolve()
            evidence_dir.mkdir(parents=True, exist_ok=True)
        else:
            evidence_dir = Path(tempfile.mkdtemp(prefix="briev-compiler-upgrade-gate-"))
        result.evidence_dir = str(evidence_dir)
        logs = evidence_dir / "logs"
        logs.mkdir(parents=True, exist_ok=True)
        export_dir = evidence_dir / "assemblock"
        tar_path = evidence_dir / "assemblock.tar"

        export_commit(tools["git"], assemblock_repo, commit, export_dir, tar_path, env)
        (export_dir / "build").mkdir(parents=True, exist_ok=True)

        child_env = dict(env)
        child_env["BRIEV_HOME"] = str(briev_home)
        child_env["BRIEVC"] = str(candidate)
        if node_path:
            child_env["NODE_PATH"] = node_path
        else:
            child_env.pop("NODE_PATH", None)

        steps: list[StepResult] = []
        result.steps = steps
        for name, command in (
            ("check", [str(candidate), "check", "index.rbv"]),
            ("build", [str(candidate), "build", "index.rbv", "--out", str(export_dir / "build")]),
        ):
            step = run_logged(name, command, export_dir, child_env, logs / f"{name}.log")
            steps.append(step)
            if step.status != "passed":
                raise GateStop("failed", name, f"candidate {name} failed with exit code {step.exit_code}",
                               tail_text(Path(step.log or "")))
        require_artifacts(export_dir)

        smoke_log = logs / "smoke.log"
        step = run_logged("smoke", [tools["node"], "smoke.cjs"], export_dir, child_env, smoke_log)
        steps.append(step)
        if step.status != "passed":
            raise GateStop("failed", "smoke", f"Chromium smoke failed with exit code {step.exit_code}",
                           tail_text(smoke_log))
        smoke_text = smoke_log.read_text(encoding="utf-8", errors="replace")
        if SMOKE_COMPLETION not in smoke_text:
            raise GateStop("failed", "smoke", "Chromium smoke exited 0 without its completion marker",
                           tail_text(smoke_log))

        result.status = "passed"
        result.phase = "smoke"
        result.message = "candidate compiler checked, built and smoke-tested unchanged AssemBLOCK"
        return result
    except GateStop as stop:
        result.status = stop.status
        result.phase = stop.phase
        result.message = stop.message
        if stop.diagnostic:
            result.diagnostic = stop.diagnostic
        return result
    except KeyboardInterrupt:
        raise
    finally:
        if export_dir is not None:
            shutil.rmtree(export_dir, ignore_errors=True)
        if tar_path is not None:
            try:
                tar_path.unlink()
            except FileNotFoundError:
                pass


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        description="Verify a candidate Briev compiler against unchanged AssemBLOCK."
    )
    result.add_argument("--brievc", required=True, help="candidate brievc executable")
    result.add_argument("--assemblock-repo", required=True, help="path to the AssemBLOCK git repository")
    result.add_argument("--assemblock-ref", default=DEFAULT_ASSEMBLOCK_REF,
                        help="AssemBLOCK commit/ref to export (default: pinned baseline)")
    result.add_argument("--briev-home", help="Briev repository containing lib/std")
    result.add_argument("--node-path", help="NODE_PATH containing Playwright")
    result.add_argument("--evidence-dir", help="directory for logs (default: temporary directory)")
    result.add_argument("--json", action="store_true", help="emit a machine-readable result")
    return result


def print_human(result: GateResult) -> None:
    for step in result.steps:
        outcome = step.status.upper()
        print(f"  {step.name}: {outcome} ({step.seconds:.1f}s, exit {step.exit_code}) -> {step.log}")
    if result.diagnostic:
        print("  diagnostic: " + result.diagnostic.replace("\n", "\n    "))
    print(f"upgrade gate: {result.status} [{result.phase}] {result.message}")
    if result.evidence_dir:
        print(f"  evidence: {result.evidence_dir}")


def main(argv: Sequence[str] | None = None) -> int:
    args = parser().parse_args(argv)
    result = run_gate(args)
    if args.json:
        print(json.dumps(result.as_dict(), indent=2, sort_keys=True))
    else:
        print_human(result)
    return EXIT_CODES[result.status]


if __name__ == "__main__":
    raise SystemExit(main())
