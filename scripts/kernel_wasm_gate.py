#!/usr/bin/env python3
"""Gate the browser kernel WASM artifact and its dependency closure.

2026-12-19 (#289 Slice 1): asserts the artifact has zero WASM host imports,
exports the documented bridge, and comes from a dependency closure without
host OS/process/network crates. The forced dummy-import and empty-module
disproofs make the gate fail for the right reason instead of passing on an
uninspected input. Run from the repository root.
"""
from __future__ import annotations

import argparse
import pathlib
import re
import struct
import subprocess
import sys
import tempfile

# 64 KiB WASM pages: 32 MiB is 512 pages.
MAX_MEMORY_PAGES = 32 * 1024 * 1024 // (64 * 1024)

REQUIRED_EXPORTS = {
    "briev_kernel_protocol_version",
    "briev_kernel_alloc",
    "briev_kernel_dealloc",
    "briev_kernel_run",
}
BANNED_CRATES = {
    "ureq", "rustls", "ring", "tokio", "mio", "socket2", "notify",
    "libloading", "zip", "uuid", "open", "dirs", "lsp-server", "lsp-types",
    "tracing", "tracing-subscriber", "tracing-appender", "reqwest", "hyper",
}
REQUIRED_CRATES = {"briev-compiler", "briev-verify", "logos", "serde_json", "counsel"}

SECTION_NAMES = {
    0: "custom", 1: "type", 2: "import", 3: "function", 4: "table",
    5: "memory", 6: "global", 7: "export", 8: "start", 9: "element",
    10: "code", 11: "data", 12: "data_count",
}


class WasmError(Exception):
    pass


def read_u32(data: bytes, pos: int) -> tuple[int, int]:
    result = 0
    shift = 0
    while True:
        if pos >= len(data):
            raise WasmError("truncated u32 LEB128")
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if byte & 0x80 == 0:
            return result, pos
        shift += 7
        if shift > 35:
            raise WasmError("oversized u32 LEB128")


def read_name(data: bytes) -> tuple[str, bytes]:
    length, pos = read_u32(data, 0)
    end = pos + length
    if end > len(data):
        raise WasmError("truncated UTF-8 name")
    try:
        return data[pos:end].decode("utf-8"), data[end:]
    except UnicodeDecodeError as error:
        raise WasmError(f"invalid UTF-8 name: {error}") from error


def inspect_module(path: pathlib.Path) -> dict:
    data = path.read_bytes()
    if len(data) < 8 or data[:4] != b"\x00asm":
        raise WasmError("not a WASM binary (missing magic)")
    version = struct.unpack_from("<I", data, 4)[0]
    if version != 1:
        raise WasmError(f"unsupported WASM version {version}")
    pos = 8
    imports: list[tuple[str, str, str]] = []
    exports: list[tuple[str, int]] = []
    memories: list[tuple[int, int | None]] = []
    defined_functions = 0
    sections: list[str] = []
    while pos < len(data):
        section_id = data[pos]
        pos += 1
        size, pos = read_u32(data, pos)
        end = pos + size
        if end > len(data):
            raise WasmError(f"truncated section {section_id}")
        body = data[pos:end]
        sections.append(SECTION_NAMES.get(section_id, f"section_{section_id}"))
        if section_id == 2:
            count, ipos = read_u32(body, 0)
            for _ in range(count):
                module, body = read_name(body[ipos:])
                field, body = read_name(body)
                if not body:
                    raise WasmError("truncated import descriptor")
                kind = body[0]
                ipos = 1
                kind_name = {0: "func", 1: "table", 2: "memory", 3: "global"}.get(kind, "unknown")
                imports.append((module, field, kind_name))
                if kind == 0:
                    _, ipos = read_u32(body, 1)
                elif kind == 1:
                    if len(body) < 2:
                        raise WasmError("truncated table import")
                    ipos = 2
                    _, ipos = read_u32(body, ipos)  # limits flags
                    _, ipos = read_u32(body, ipos)  # minimum
                    # maximum optional handled below by flags bit 0
                    # Re-read flags cleanly:
                    flags, _ = read_u32(body, 2)
                    if flags & 1:
                        _, ipos = read_u32(body, ipos)
                elif kind == 2:
                    flags, ipos = read_u32(body, 1)
                    _, ipos = read_u32(body, ipos)
                    if flags & 1:
                        _, ipos = read_u32(body, ipos)
                elif kind == 3:
                    if len(body) < 3:
                        raise WasmError("truncated global import")
                    ipos = 2
                body = body[ipos:]
        elif section_id == 3:
            defined_functions, _ = read_u32(body, 0)
        elif section_id == 5:
            count, ipos = read_u32(body, 0)
            for _ in range(count):
                flags, ipos = read_u32(body, ipos)
                minimum, ipos = read_u32(body, ipos)
                maximum = None
                if flags & 1:
                    maximum, ipos = read_u32(body, ipos)
                memories.append((minimum, maximum))
        elif section_id == 7:
            count, ipos = read_u32(body, 0)
            for _ in range(count):
                name, body = read_name(body[ipos:])
                if not body:
                    raise WasmError("truncated export descriptor")
                kind = body[0]
                index, ipos = read_u32(body, 1)
                exports.append((name, kind))
        pos = end
    return {
        "path": str(path),
        "bytes": len(data),
        "sections": len(sections),
        "section_names": sections,
        "imports": imports,
        "export_names": [name for name, _ in exports],
        "export_count": len(exports),
        "defined_functions": defined_functions,
        "memories": memories,
    }


def gate_artifact(report: dict) -> list[str]:
    errors: list[str] = []
    imports = report["imports"]
    if imports:
        details = ", ".join(f"{m}.{f} ({k})" for m, f, k in imports[:8])
        errors.append(f"expected zero WASM imports, found {len(imports)}: {details}")
    missing = sorted(REQUIRED_EXPORTS - set(report["export_names"]))
    if missing:
        errors.append(f"missing required bridge exports: {missing}")
    if report["defined_functions"] < 1:
        errors.append("positive-floor failure: zero defined functions inspected")
    if report["sections"] < 5:
        errors.append(f"positive-floor failure: only {report['sections']} sections inspected")
    if report["bytes"] < 1024:
        errors.append(f"positive-floor failure: artifact is only {report['bytes']} bytes")
    memories = report["memories"]
    if not memories:
        errors.append("expected a module-owned linear memory")
    for index, (minimum, maximum) in enumerate(memories):
        if maximum is None:
            errors.append(f"memory {index} has no maximum; browser ceiling is not baked in")
        elif maximum != MAX_MEMORY_PAGES:
            errors.append(
                f"memory {index} maximum {maximum} pages exceeds or misses the approved "
                f"32 MiB ceiling ({MAX_MEMORY_PAGES} pages)"
            )
        elif minimum > maximum:
            errors.append(f"memory {index} initial {minimum} exceeds maximum {maximum}")
    return errors


def cargo_tree_errors() -> tuple[list[str], int, list[str]]:
    proc = subprocess.run(
        ["cargo", "tree", "--offline", "--locked", "--target", "wasm32-unknown-unknown",
         "-p", "briev-playground-kernel"],
        capture_output=True, text=True, check=False,
    )
    if proc.returncode != 0:
        return [f"cargo tree failed: {proc.stderr.strip()}"], 0, []
    packages: set[str] = set()
    for line in proc.stdout.splitlines():
        match = re.match(r"^[│ ]*(?:├──|└──) ([A-Za-z0-9_.-]+)", line)
        if match:
            packages.add(match.group(1))
    banned = sorted(BANNED_CRATES & packages)
    missing = sorted(REQUIRED_CRATES - packages)
    errors = []
    if banned:
        errors.append(f"banned host crates in wasm dependency closure: {banned}")
    if missing:
        errors.append(f"positive-floor failure: expected core crates missing: {missing}")
    if len(packages) < 15:
        errors.append(f"positive-floor failure: only {len(packages)} packages inspected")
    return errors, len(packages), sorted(packages)


def synthetic_module(
    with_import: bool,
    with_exports: bool,
    memory_max: int | None = None,
    pad: bool = False,
) -> bytes:
    """Build a valid tiny WASM module for gate self-disproofs."""
    def section(section_id: int, payload: bytes) -> bytes:
        def leb(value: int) -> bytes:
            out = bytearray()
            while True:
                byte = value & 0x7F
                value >>= 7
                if value:
                    out.append(byte | 0x80)
                else:
                    out.append(byte)
                    return bytes(out)
        return bytes([section_id]) + leb(len(payload)) + payload

    def name(text: str) -> bytes:
        data = text.encode("utf-8")
        return bytes([len(data)]) + data

    out = b"\x00asm\x01\x00\x00\x00"
    out += section(1, b"\x01\x60\x00\x00")
    if with_import:
        out += section(2, b"\x01" + name("env") + name("dummy") + b"\x00\x00")
    if memory_max is not None:
        def leb(value: int) -> bytes:
            encoded = bytearray()
            while True:
                byte = value & 0x7F
                value >>= 7
                if value:
                    encoded.append(byte | 0x80)
                else:
                    encoded.append(byte)
                    return bytes(encoded)

        # One bounded memory: flags=1, minimum=1 page, maximum=memory_max.
        out += section(5, b"\x01\x01\x01" + leb(memory_max))
    if with_exports:
        out += section(3, b"\x04\x00\x00\x00\x00")
        export_names = [
            "briev_kernel_protocol_version",
            "briev_kernel_alloc",
            "briev_kernel_dealloc",
            "briev_kernel_run",
        ]
        payload = b"\x04"
        base = 1 if with_import else 0
        for index, export_name in enumerate(export_names):
            payload += name(export_name) + b"\x00" + bytes([base + index])
        out += section(7, payload)
        out += section(10, b"\x04\x02\x00\x0b\x02\x00\x0b\x02\x00\x0b\x02\x00\x0b")
    if pad:
        # Empty custom section name plus padding, so positive floor checks pass.
        out += section(0, b"\x00" + b"x" * 1200)
    return out


def run_disproof() -> None:
    with tempfile.TemporaryDirectory(prefix="briev-kernel-gate-") as tmp:
        dummy = pathlib.Path(tmp) / "dummy_import.wasm"
        dummy.write_bytes(synthetic_module(with_import=True, with_exports=True))
        report = inspect_module(dummy)
        errors = gate_artifact(report)
        if not any("zero WASM imports" in error and "env.dummy" in error for error in errors):
            raise SystemExit(f"disproof failed: dummy import was not rejected: {errors}")
        print(f"disproof dummy-import: rejected {len(report['imports'])} import(s): {errors[0]}")

        empty = pathlib.Path(tmp) / "empty_exports.wasm"
        empty.write_bytes(synthetic_module(with_import=False, with_exports=False))
        report = inspect_module(empty)
        errors = gate_artifact(report)
        if not any("missing required bridge exports" in error for error in errors):
            raise SystemExit(f"disproof failed: empty export set was not rejected: {errors}")
        print(f"disproof empty-exports: rejected: {errors[0]}")

        oversized = pathlib.Path(tmp) / "oversized_memory.wasm"
        oversized.write_bytes(
            synthetic_module(
                with_import=False,
                with_exports=True,
                memory_max=MAX_MEMORY_PAGES * 2,
                pad=True,
            )
        )
        report = inspect_module(oversized)
        errors = gate_artifact(report)
        if len(errors) != 1 or "exceeds or misses the approved 32 MiB ceiling" not in errors[0]:
            raise SystemExit(
                f"disproof failed: oversized memory was not isolated and rejected: {errors}"
            )
        print(f"disproof oversized-memory: rejected: {errors[0]}")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--wasm", type=pathlib.Path)
    parser.add_argument("--skip-tree", action="store_true")
    parser.add_argument("--disproof", action="store_true")
    args = parser.parse_args()
    if args.disproof:
        run_disproof()
        if not args.wasm:
            return 0
    if not args.wasm:
        parser.error("--wasm is required unless only --disproof is requested")
    report = inspect_module(args.wasm)
    errors = gate_artifact(report)
    tree_errors: list[str] = []
    package_count = 0
    packages: list[str] = []
    if not args.skip_tree:
        tree_errors, package_count, packages = cargo_tree_errors()
    errors.extend(tree_errors)
    print(
        f"kernel-wasm: bytes={report['bytes']} sections={report['sections']} "
        f"defined_functions={report['defined_functions']} imports={len(report['imports'])} "
        f"exports={report['export_count']} memories={report['memories']} "
        f"cargo_packages={package_count}"
    )
    print("kernel-wasm exports:", ", ".join(sorted(report["export_names"])))
    if not args.skip_tree:
        print("kernel-wasm cargo closure:", ", ".join(packages))
    if errors:
        for error in errors:
            print(f"FAIL: {error}", file=sys.stderr)
        return 1
    print("PASS: zero WASM imports, bridge exports present, dependency closure clean")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
