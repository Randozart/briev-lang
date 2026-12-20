# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

import os
from pathlib import Path
import sys
import tomllib
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from gate_selection import (
    CHECKED_PROFILE,
    CHECKED_PROFILE_ENV,
    Suite,
    cargo_command,
    execution_batches,
    nextest_command,
)


class CheckedProfileCommands(unittest.TestCase):
    def setUp(self):
        self.suite = Suite("briev-compiler", "test", "gate_runner")

    def test_cargo_commands_opt_in_without_changing_selection(self):
        operations = ("list", "ignored", "run")
        with mock.patch.dict(os.environ, {}, clear=True):
            baseline = {op: cargo_command(self.suite, op) for op in operations}
        with mock.patch.dict(os.environ, {CHECKED_PROFILE_ENV: "1"}, clear=True):
            checked = {op: cargo_command(self.suite, op) for op in operations}
        for op in operations:
            command = checked[op]
            self.assertEqual(
                command[:4], ["cargo", "test", "--profile", CHECKED_PROFILE]
            )
            self.assertEqual(command[:2] + command[4:], baseline[op])
            self.assertLess(command.index("--profile"), command.index("--"))
        with mock.patch.dict(os.environ, {CHECKED_PROFILE_ENV: "0"}, clear=True):
            self.assertEqual(cargo_command(self.suite, "run"), baseline["run"])

    def test_nextest_commands_use_cargo_profile_for_list_and_run(self):
        operations = ("list", "run")
        with mock.patch.dict(os.environ, {}, clear=True):
            baseline = {op: nextest_command([self.suite], op) for op in operations}
        with mock.patch.dict(os.environ, {CHECKED_PROFILE_ENV: "1"}, clear=True):
            checked = {op: nextest_command([self.suite], op) for op in operations}
        for op in operations:
            command = checked[op]
            self.assertEqual(
                command[:5],
                ["cargo", "nextest", op, "--cargo-profile", CHECKED_PROFILE],
            )
            self.assertEqual(command[:3] + command[5:], baseline[op])
            self.assertNotIn("--profile", command)
            if "--" in command:
                self.assertLess(command.index("--cargo-profile"), command.index("--"))
        with mock.patch.dict(os.environ, {CHECKED_PROFILE_ENV: "0"}, clear=True):
            self.assertEqual(nextest_command([self.suite], "run"), baseline["run"])

    def test_cargo_fallback_execution_keeps_checked_profile(self):
        regular = Suite("briev-verify", "test", "arithmetic_boundary")
        ignored = Suite("briev-verify", "test", "solver_boundary")
        records = {
            regular.identity: {"ignored": False},
            ignored.identity: {"ignored": True},
        }
        batches = execution_batches([regular, ignored], "nextest", records)
        self.assertEqual(batches, [("nextest", [regular]), ("cargo", [ignored])])
        with mock.patch.dict(os.environ, {CHECKED_PROFILE_ENV: "1"}, clear=True):
            command = cargo_command(batches[1][1][0], "run")
        self.assertEqual(command[:4], ["cargo", "test", "--profile", CHECKED_PROFILE])

    def test_manifest_defines_checked_profile(self):
        manifest = Path(__file__).resolve().parents[2] / "Cargo.toml"
        with manifest.open("rb") as source:
            profile = tomllib.load(source)["profile"]["checked"]
        self.assertEqual(profile.get("inherits"), "test")
        self.assertEqual(profile.get("opt-level"), 1)
        self.assertIs(profile.get("debug-assertions"), True)
        self.assertIs(profile.get("overflow-checks"), True)
        self.assertEqual(profile.get("debug"), 1)
