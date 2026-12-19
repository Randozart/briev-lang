// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! stdlib platform-constant conformance (2026-11-19, plan F4).
//!
//! The #144 post-mortem found `IPPROTO_TCP = 0` living in `lib/std/net/socket.bv`
//! since the file was created — 0 is `IPPROTO_IP`, and the kernel's tolerance
//! for `AF_INET + SOCK_STREAM + protocol 0` masked it so every socket test
//! kept passing. The follow-up audit then caught `SYS_SETRLIMIT = 98`, which
//! is `__NR_getrusage` on x86_64 — a transcription error with no caller yet.
//! The lesson: a stdlib constant that claims to mirror a platform constant
//! can drift forever because nothing compares it to the platform. This test
//! IS that comparison.
//!
//! ORACLE. A tiny C probe is compiled against the machine's own headers and
//! prints `NAME=value` for every constant under audit; syscall numbers come
//! from the installed `unistd_64.h`. This survives header-layout drift
//! between distros (this host itself has no multiarch dirs). Without a C
//! compiler or the headers the test skips rather than guesses.
//!
//! SCOPE. Constants whose stdlib name mirrors a header macro 1:1 (`SYS_read`
//! → `__NR_read`, `IPPROTO_TCP` → `IPPROTO_TCP`, ...). Briev-local
//! conventions (`MODE_0644` is octal, `LOOPBACK` is a packed host-order
//! address, `SOCKADDR_IN_LEN` is `sizeof(sockaddr_in)`) are pinned via
//! `Truth::Fixed` with the POSIX fact that proves them.
//!
//! Linux-only: the x86_64 syscall table is the deployment target for the
//! stdlib's raw-syscall layer (SPEC §19.5).
#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

/// One stdlib constant under audit: (file, name, how to derive truth).
struct Audit {
    file: &'static str,
    name: &'static str,
    kind: Truth,
}

enum Truth {
    /// `__NR_<lowercase name>` from the installed unistd_64.h.
    Syscall,
    /// `NAME` read from the compiled C probe (socket/fcntl/signal headers).
    Probe,
    /// A fixed expected value; the note names the POSIX fact that proves it.
    Fixed(i64, &'static str),
}

/// Constants the C probe reports: (file, stdlib name, header spelling).
/// Most mirror 1:1; pollfd masks differ (`POLL_IN` probes as `POLLIN`).
const PROBED: &[(&str, &str, &str)] = &[
    ("lib/std/net/socket.bv", "AF_INET", "AF_INET"),
    ("lib/std/net/socket.bv", "AF_UNIX", "AF_UNIX"),
    ("lib/std/net/socket.bv", "SOCK_STREAM", "SOCK_STREAM"),
    ("lib/std/net/socket.bv", "IPPROTO_TCP", "IPPROTO_TCP"),
    ("lib/std/net/socket.bv", "SHUT_RD", "SHUT_RD"),
    ("lib/std/net/socket.bv", "SHUT_WR", "SHUT_WR"),
    ("lib/std/net/socket.bv", "SHUT_RDWR", "SHUT_RDWR"),
    ("lib/std/net/socket.bv", "MSG_NOSIGNAL", "MSG_NOSIGNAL"),
    ("lib/std/net/socket.bv", "F_GETFL", "F_GETFL"),
    ("lib/std/net/socket.bv", "F_SETFL", "F_SETFL"),
    ("lib/std/net/socket.bv", "O_NONBLOCK", "O_NONBLOCK"),
    ("lib/std/net/socket.bv", "SOL_SOCKET", "SOL_SOCKET"),
    ("lib/std/net/socket.bv", "SO_REUSEADDR", "SO_REUSEADDR"),
    ("lib/std/net/socket.bv", "SO_RCVTIMEO", "SO_RCVTIMEO"),
    ("lib/std/os/dir.bv", "O_RDONLY", "O_RDONLY"),
    ("lib/std/os/dir.bv", "O_DIRECTORY", "O_DIRECTORY"),
    ("lib/std/os/fs.bv", "O_RDONLY", "O_RDONLY"),
    ("lib/std/os/fs.bv", "O_WRONLY", "O_WRONLY"),
    ("lib/std/os/fs.bv", "O_CREAT", "O_CREAT"),
    ("lib/std/os/fs.bv", "O_TRUNC", "O_TRUNC"),
    ("lib/std/os/temp.bv", "O_WRONLY", "O_WRONLY"),
    ("lib/std/os/temp.bv", "O_CREAT", "O_CREAT"),
    ("lib/std/os/poll.bv", "POLL_IN", "POLLIN"),
    ("lib/std/os/poll.bv", "POLL_OUT", "POLLOUT"),
    // tty (Linux x86_64 termios/ioctl)
    ("lib/std/os/tty.bv", "TCGETS", "TCGETS"),
    ("lib/std/os/tty.bv", "TCSETS", "TCSETS"),
    ("lib/std/os/tty.bv", "TCSETSW", "TCSETSW"),
    ("lib/std/os/tty.bv", "TCSETSF", "TCSETSF"),
    ("lib/std/os/tty.bv", "TIOCGWINSZ", "TIOCGWINSZ"),
    ("lib/std/os/tty.bv", "IGNBRK", "IGNBRK"),
    ("lib/std/os/tty.bv", "BRKINT", "BRKINT"),
    ("lib/std/os/tty.bv", "PARMRK", "PARMRK"),
    ("lib/std/os/tty.bv", "ISTRIP", "ISTRIP"),
    ("lib/std/os/tty.bv", "INLCR", "INLCR"),
    ("lib/std/os/tty.bv", "IGNCR", "IGNCR"),
    ("lib/std/os/tty.bv", "ICRNL", "ICRNL"),
    ("lib/std/os/tty.bv", "IXON", "IXON"),
    ("lib/std/os/tty.bv", "OPOST", "OPOST"),
    ("lib/std/os/tty.bv", "CSIZE", "CSIZE"),
    ("lib/std/os/tty.bv", "CS8", "CS8"),
    ("lib/std/os/tty.bv", "PARENB", "PARENB"),
    ("lib/std/os/tty.bv", "ISIG", "ISIG"),
    ("lib/std/os/tty.bv", "ICANON", "ICANON"),
    ("lib/std/os/tty.bv", "ECHO", "ECHO"),
    ("lib/std/os/tty.bv", "ECHONL", "ECHONL"),
    ("lib/std/os/tty.bv", "IEXTEN", "IEXTEN"),
    ("lib/std/os/tty.bv", "VMIN", "VMIN"),
    ("lib/std/os/tty.bv", "VTIME", "VTIME"),
];

/// Fixed-value audits: header-derivable facts that are not plain macros.
const FIXED: &[Audit] = &[
    Audit {
        file: "lib/std/net/socket.bv",
        name: "SOCKADDR_IN_LEN",
        kind: Truth::Fixed(16, "sizeof(struct sockaddr_in) = 16 on LP64 (netinet/in.h)"),
    },
    Audit {
        file: "lib/std/net/socket.bv",
        name: "INADDR_ANY",
        kind: Truth::Fixed(0, "INADDR_ANY = 0x00000000 (netinet/in.h)"),
    },
    Audit {
        file: "lib/std/os/auxv.bv",
        name: "AUX_PAGE_SIZE",
        kind: Truth::Fixed(6, "AT_PAGESZ = 6 (elf.h)"),
    },
    Audit {
        file: "lib/std/os/auxv.bv",
        name: "AUX_CLOCK_TICKS",
        kind: Truth::Fixed(17, "AT_CLKTCK = 17 (elf.h)"),
    },
    // tty raw-mode "keep" masks: the 32-bit complement of the bits cfmakeraw
    // clears, as a positive literal (so `f & KEEP` cannot go negative).
    Audit {
        file: "lib/std/os/tty.bv",
        name: "IFLAG_KEEP",
        kind: Truth::Fixed(
            4294965780,
            "~(IGNBRK|BRKINT|PARMRK|ISTRIP|INLCR|IGNCR|ICRNL|IXON) in 32 bits = 0xFFFFFA14",
        ),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "OFLAG_KEEP",
        kind: Truth::Fixed(4294967294, "~OPOST in 32 bits = 0xFFFFFFFE"),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "CFLAG_KEEP",
        kind: Truth::Fixed(4294966991, "~(CSIZE|PARENB) in 32 bits = 0xFFFFFECF"),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "LFLAG_KEEP",
        kind: Truth::Fixed(
            4294934452,
            "~(ECHO|ECHONL|ICANON|ISIG|IEXTEN) in 32 bits = 0xFFFF7FB4",
        ),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "TERMIOS_SIZE",
        kind: Truth::Fixed(60, "sizeof(struct termios) = 60 on Linux x86_64 glibc"),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "TERMIOS_CC",
        kind: Truth::Fixed(
            17,
            "offsetof(struct termios, c_cc) = 17 on Linux x86_64 glibc",
        ),
    },
    Audit {
        file: "lib/std/os/tty.bv",
        name: "WINSIZE_SIZE",
        kind: Truth::Fixed(8, "sizeof(struct winsize) = 8"),
    },
];

/// The C probe: includes the platform headers, prints NAME=value lines.
fn const_probe_src() -> String {
    let mut s = String::from(
        "#include <stdio.h>\n#include <sys/socket.h>\n#include <netinet/in.h>\n\
         #include <fcntl.h>\n#include <signal.h>\n#include <poll.h>\n\
         #include <termios.h>\n#include <sys/ioctl.h>\n#include <stddef.h>\nint main(void) {\n",
    );
    for (_, _, header) in PROBED {
        s.push_str(&format!("printf(\"{header}=%d\\n\", (int){header});\n"));
    }
    s.push_str("return 0;\n}\n");
    s
}

/// Run the probe through cc; returns NAME -> value. None when no C compiler.
fn probe_values(dir: &Path) -> Option<BTreeMap<String, i64>> {
    let cc = ["cc", "gcc", "clang"]
        .iter()
        .find(|c| Command::new(c).arg("--version").output().is_ok())?;
    let src = dir.join("constprobe.c");
    let bin = dir.join("constprobe");
    std::fs::write(&src, const_probe_src()).ok()?;
    let ok = Command::new(cc)
        .arg(&src)
        .arg("-o")
        .arg(&bin)
        .output()
        .ok()?;
    if !ok.status.success() {
        eprintln!(
            "probe compile failed: {}",
            String::from_utf8_lossy(&ok.stderr)
        );
        return None;
    }
    let out = Command::new(&bin).output().ok()?;
    let mut map = BTreeMap::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some((name, value)) = line.split_once('=') {
            if let Ok(v) = value.parse::<i64>() {
                map.insert(name.to_string(), v);
            }
        }
    }
    Some(map)
}

/// Locate `asm/unistd_64.h` for a syscall-table section.
///
/// 2026-12-09 (syscall-table-config): the section names are ABI families, not
/// install paths. The x86_64 header ships with glibc; the cross headers come
/// from the `linux-libc-dev-<arch>-cross` packages. A missing cross header
/// skips that section rather than guessing — the floor below still fails if
/// nothing at all was audited.
fn header_for_section(section: &str) -> Option<&'static str> {
    const CANDIDATES: &[(&str, &[&str])] = &[
        (
            "x86_64",
            &[
                "/usr/include/x86_64-linux-gnu/asm/unistd_64.h",
                "/usr/include/asm/unistd_64.h",
            ],
        ),
        (
            "asm-generic",
            &[
                "/usr/aarch64-linux-gnu/include/asm/unistd_64.h",
                "/usr/aarch64-linux-gnu/include/asm-generic/unistd.h",
                "/usr/riscv64-linux-gnu/include/asm/unistd_64.h",
                "/usr/riscv64-linux-gnu/include/asm-generic/unistd.h",
            ],
        ),
    ];
    CANDIDATES
        .iter()
        .find(|(name, _)| *name == section)
        .and_then(|(_, paths)| paths.iter().find(|p| Path::new(p).exists()).copied())
}

/// Parse `#define __NR_<name> <n>` rows from a unistd header.
fn parse_nr_header(path: &str) -> BTreeMap<String, i64> {
    let Ok(src) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let mut table = BTreeMap::new();
    for line in src.lines() {
        let Some(rest) = line.trim().strip_prefix("#define __NR_") else {
            continue;
        };
        let mut it = rest.split_whitespace();
        if let (Some(name), Some(num)) = (it.next(), it.next()) {
            if let Ok(v) = num.parse::<i64>() {
                table.insert(name.to_string(), v);
            }
        }
    }
    table
}

struct TableAudit {
    audited: usize,
    failures: Vec<String>,
    skipped_sections: Vec<String>,
}

/// 2026-12-09 (syscall-table-config): prove every `config/syscall-table.toml`
/// row against the target's OWN header.
///
/// This replaces the old `SYS_*` constant sweep: the numbers no longer live in
/// `lib/std/posix/syscall.bv` (they are per-target ABI facts the compiler
/// resolves), so the thing to audit is the table the compiler reads. Each row
/// carries the header macro it mirrors (`hdr`), so the comparison is exact —
/// `n == __NR_<hdr>` — with no name-guessing between PascalCase ops and
/// snake_case macros. Authoring the table this way caught five wrong
/// aarch64 rows and one wrong x86_64 row that the hand-transcribed Rust
/// `match` blocks had carried since 2026-07.
fn audit_syscall_table(table_path: &Path, root: &Path) -> TableAudit {
    let mut audit = TableAudit {
        audited: 0,
        failures: Vec::new(),
        skipped_sections: Vec::new(),
    };
    let Ok(src) = std::fs::read_to_string(table_path) else {
        audit.failures.push(format!(
            "{}: unreadable (the compiler include_str!s this file)",
            table_path.display()
        ));
        return audit;
    };
    let Ok(doc) = src.parse::<toml::Value>() else {
        audit
            .failures
            .push(format!("{}: not valid TOML", table_path.display()));
        return audit;
    };
    for section in ["x86_64", "asm-generic"] {
        let Some(rows) = doc.get(section).and_then(|v| v.as_table()) else {
            audit.failures.push(format!("[{section}] section missing"));
            continue;
        };
        let Some(header_path) = header_for_section(section) else {
            audit.skipped_sections.push(section.to_string());
            continue;
        };
        let header = parse_nr_header(header_path);
        audit_table_section(rows, &header, header_path, &mut audit);
    }
    audit
}

/// Compare one table section against one parsed header. Split out so the
/// per-section walk stays flat (one loop, one match) per AGENTS flat-control
/// rule. `root` is unused here but kept by the caller for path diagnostics.
fn audit_table_section(
    rows: &toml::map::Map<String, toml::Value>,
    header: &BTreeMap<String, i64>,
    header_path: &str,
    audit: &mut TableAudit,
) {
    for (op, row) in rows {
        let n = match row.get("n").and_then(|v| v.as_integer()) {
            Some(n) => n,
            None => {
                audit.failures.push(format!("{op}: row has no integer `n`"));
                continue;
            }
        };
        let Some(macro_name) = row.get("hdr").and_then(|v| v.as_str()) else {
            audit
                .failures
                .push(format!("{op}: row has no `hdr` macro name"));
            continue;
        };
        match header.get(macro_name) {
            Some(expect) if *expect == n => audit.audited += 1,
            Some(expect) => audit.failures.push(format!(
                "{op} = {n} but __NR_{macro_name} = {expect} in {header_path} \
                 (per-target ABI fact disagrees with the target's own header)"
            )),
            None => audit.failures.push(format!(
                "{op}: hdr = \"{macro_name}\" is not in {header_path}"
            )),
        }
    }
}

#[test]
fn syscall_table_matches_installed_headers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let audit = audit_syscall_table(&root.join("config/syscall-table.toml"), root);
    for section in &audit.skipped_sections {
        eprintln!("  skip [{section}]: no cross header installed");
    }
    // Positive floor: the table has ~160 rows; the floor catches a parser that
    // silently matched nothing (the failure mode the SYS_* sweep had when the
    // constants were deleted).
    assert!(
        audit.audited >= 70,
        "syscall-table header oracle collapsed ({} rows audited) — check the \
         cross headers and the table's `hdr` fields",
        audit.audited
    );
    assert!(
        audit.failures.is_empty(),
        "config/syscall-table.toml disagrees with the installed headers:\n  - {}",
        audit.failures.join("\n  - ")
    );
}

/// Parse every `const NAME: Int = <int>;` (optionally `export`) from one file.
fn stdlib_consts(path: &Path) -> BTreeMap<String, i64> {
    let src = std::fs::read_to_string(path).expect("stdlib file readable");
    let mut out = BTreeMap::new();
    for line in src.lines() {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let rest = match line.strip_prefix("const ") {
            Some(rest) => rest,
            None => continue,
        };
        let mut parts = rest.split(':');
        let name = parts.next().unwrap_or("").trim().to_string();
        let value = match parts.next().and_then(|ty| ty.split('=').nth(1)) {
            Some(v) => v.trim().trim_end_matches(';').trim(),
            None => continue,
        };
        if let Ok(v) = value.parse::<i64>() {
            out.insert(name, v);
        }
    }
    out
}

/// 2026-12-09 (syscall-table-config): find every surviving `SYS_*` constant in
/// `lib/std/` — the negative check for the op-name migration. After the
/// migration the numbers live in `config/syscall-table.toml`, so a surviving
/// constant is a regression to the x86_64-only spelling.
/// Every `.bv` file under `root`, recursively. The first version of the scan
/// used `read_dir` on `lib/std` alone — one non-recursive level — so it never
/// opened `lib/std/posix/syscall.bv`, `lib/std/net/*.bv`, `lib/std/os/*.bv`, and
/// reported "no SYS_* constants survive" while 68 of them did. A scan that
/// reports success by inspecting nothing is the failure mode this gate exists
/// to prevent, so the walk is explicit and the caller asserts a floor.
///
/// Recursion rather than an explicit worklist: the nesting is then structural
/// (one directory per call), not two loops, and each level keeps its own vec.
fn collect_bv_files(root: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        match path.is_dir() {
            true => out.extend(collect_bv_files(&path)),
            false if path.extension().map(|e| e == "bv").unwrap_or(false) => out.push(path),
            false => {}
        }
    }
    out.sort();
    out
}

fn scan_sys_consts(root: &Path) -> Vec<String> {
    collect_bv_files(&root.join("lib/std"))
        .into_iter()
        .filter_map(|path| {
            let src = std::fs::read_to_string(&path).ok()?;
            let hits = src
                .lines()
                .map(str::trim)
                .filter(|t| t.starts_with("export const SYS_") || t.starts_with("const SYS_"))
                .map(|t| format!("{}:{}", path.display(), t))
                .collect::<Vec<_>>();
            Some(hits)
        })
        .flatten()
        .collect()
}

/// `SysCall#(44, ...)` — a raw numeric syscall number at a call site. It is
/// invisible to a `SYS_*` scan because no constant is involved, yet it is the
/// same bug: the literal is correct only on the ABI it was written for. Three
/// files still carried one after the constant sweep (`nonblocking.bv` 41/44/45/55,
/// `evented.bv` 44/45, `poll.bv` 7), and the aarch64 parity gate found them by
/// comparing output, not by reading code. The portable spelling is the op name.
fn scan_numeric_syscall_args(root: &Path) -> Vec<String> {
    collect_bv_files(&root.join("lib/std"))
        .into_iter()
        .filter_map(|path| {
            let src = std::fs::read_to_string(&path).ok()?;
            let hits = src
                .lines()
                .filter(|line| numeric_syscall_offence(line))
                .map(|line| format!("{}:{}", path.display(), line.trim()))
                .collect::<Vec<_>>();
            Some(hits)
        })
        .flatten()
        .collect()
}

/// Whether one source line calls `SysCall#` with a raw numeric first argument.
///
/// 2026-12-10: the scan is line-based and used to ignore comments, so the
/// provenance note how the migration gets documented — `// this used
/// SysCall#(7, ...)` — counted as a violation and the gate rejected its own
/// documentation (`lib/std/os/poll.bv:40`). The rule is about call sites; a
/// comment cannot call anything. The predicate is separate so the ambiguous
/// inputs have a test (`numeric_syscall_classifier_ignores_comments`).
fn numeric_syscall_offence(line: &str) -> bool {
    let Some(found) = line.find("SysCall#(") else {
        return false;
    };
    // A `//` before the call means the whole call is inside a comment.
    if line[..found].contains("//") {
        return false;
    }
    let rest = line[found + "SysCall#(".len()..].trim_start();
    rest.starts_with(|c: char| c.is_ascii_digit() || c == '-')
}

#[test]
fn numeric_syscall_classifier_ignores_comments() {
    // Real call sites with a number are the defect the ratchet exists for.
    assert!(numeric_syscall_offence("let a = SysCall#(45, p, n);"));
    assert!(numeric_syscall_offence("SysCall#(-1)"));
    // Op names are the portable spelling.
    assert!(!numeric_syscall_offence(
        "let a = SysCall#(\"Recv\", p, n);"
    ));
    // Comments are documentation, never call sites — including the migration
    // provenance note that made this gate fail on its own history.
    assert!(!numeric_syscall_offence(
        "// 2026-12-09: this used `SysCall#(7, ...)` — the x86_64 number"
    ));
    assert!(!numeric_syscall_offence("    // SysCall#(7, ...)"));
    // An unrelated line is not an offence.
    assert!(!numeric_syscall_offence("let x = 1;"));
}

#[test]
fn stdlib_platform_constants_match_installed_headers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let probe_dir = std::env::temp_dir().join("briev-constprobe");
    std::fs::create_dir_all(&probe_dir).expect("probe dir writable");
    let probed = probe_values(&probe_dir);

    if probed.is_none() {
        eprintln!("SKIP: no C compiler — nothing to compare");
        return;
    }

    let mut failures = Vec::new();
    let mut audited = 0usize;

    // Probed constants: header value vs stdlib declaration, per file.
    if let Some(values) = &probed {
        for (file, name, header) in PROBED {
            let consts = stdlib_consts(&root.join(file));
            let expect = match values.get(*header) {
                Some(v) => *v,
                None => {
                    eprintln!("  skip {name}: not in probe output");
                    continue;
                }
            };
            match consts.get(*name) {
                Some(v) if *v == expect => audited += 1,
                Some(v) => failures.push(format!(
                    "{file}:{name} = {v} but the platform headers say {expect} \
                     (the #144 class: a stdlib constant that mirrors a platform \
                     constant must equal it)"
                )),
                None => failures.push(format!("{file}:{name} missing (PROBED table stale)")),
            }
        }
    } else {
        eprintln!("  skip probed constants: no C compiler");
    }

    // Fixed facts.
    for audit in FIXED {
        let Truth::Fixed(expect, _) = audit.kind else {
            unreachable!("FIXED only holds Truth::Fixed");
        };
        let consts = stdlib_consts(&root.join(audit.file));
        match consts.get(audit.name) {
            Some(v) if *v == expect => audited += 1,
            Some(v) => failures.push(format!(
                "{}:{} = {v} but POSIX says {expect}",
                audit.file, audit.name
            )),
            None => failures.push(format!(
                "{}:{} missing (FIXED table stale)",
                audit.file, audit.name
            )),
        }
    }

    // 2026-12-09 (syscall-table-config): after the op-name migration, NO
    // `SYS_*` constant may survive in `lib/std/`. The syscall numbers moved to
    // `config/syscall-table.toml` (resolved per target by the compiler), so a
    // surviving constant is a regression to the x86_64-only spelling. This is
    // the negative check: the set of `SYS_*` declarations must be empty.
    let sys_consts = scan_sys_consts(root);

    assert!(
        sys_consts.is_empty(),
        "SYS_* constants must not survive the op-name migration — syscall \
         numbers live in config/syscall-table.toml (resolved per target):\n  - {}",
        sys_consts.join("\n  - ")
    );

    // The companion ratchet: a call site can name a number with no constant at
    // all (`SysCall#(45, ...)`), which the SYS_* scan cannot see. Both are the
    // same defect and only the op name is portable.
    let numeric_calls = scan_numeric_syscall_args(root);
    assert!(
        numeric_calls.is_empty(),
        "SysCall# must take an op name, not a raw syscall number — the number is \
         per-target and lives in config/syscall-table.toml. Write \
         SysCall#(\"Recv\", ...), not SysCall#(45, ...):\n  - {}",
        numeric_calls.join("\n  - ")
    );

    // Positive floor: the walk must actually open stdlib files, or an empty
    // result proves nothing. lib/std has >100 .bv files as of 2026-12-09.
    let scanned = collect_bv_files(&root.join("lib/std")).len();
    assert!(
        scanned >= 80,
        "only {scanned} stdlib files were scanned; the walk is not reaching the \
         stdlib tree, so the SYS_*/numeric sweeps above prove nothing"
    );

    // Positive floor: ~59 probed/fixed constants are audited here on a host
    // with headers + cc. The syscall numbers moved to the table, which the
    // separate `syscall_table_matches_installed_headers` gate audits (>=70
    // rows); this floor guards the remaining platform constants against a
    // probe that silently matched nothing.
    assert!(
        audited >= 50,
        "header oracle collapsed ({audited} audited) — the test must not \
         silently audit nothing; check cc and the installed headers"
    );
    assert!(
        failures.is_empty(),
        "stdlib constants disagree with the installed platform headers:\n  - {}",
        failures.join("\n  - ")
    );
}
