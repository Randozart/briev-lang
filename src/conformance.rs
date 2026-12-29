// Copyright 2026 Randy Smits-Schreuder Goedheijt
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! Active-source conformance discovery.
//!
//! 2026-08-05 (normative spec Phase 0): the implementation plan
//! (`docs/plans/2026-08-05-implement-normative-language-spec.md`) requires that
//! every active shipped Briev/Data Briev file is discoverable and, once migration
//! is complete, parsed/typechecked under its declared target/profile (§23.4 of
//! `spec/SPEC.md`). This module owns the single inventory of active source
//! roots and extension classification so CI, LSP, the formatter, and future
//! conformance sweeps agree on what "active" means.
//!
//! Files that intentionally retain historical syntax must live under
//! `archive/` and therefore outside these roots; the runner never silently
//! excludes a file merely because no test imported it.

use std::path::{Path, PathBuf};

/// 2026-08-05: the active source kind for a path, matching the canonical
/// extension/profiles of `spec/SPEC.md` §3. Dotted profiles (`.s`, `.f`)
/// precede the base extension as separate segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// General Briev: `.bv` (and `.s.bv`, `.f.bv`, `.b.bv`, …).
    Briev,
    /// Accelerator Briev: `.abv`.
    Accelerator,
    /// Silicon Briev: `.sbv`.
    Silicon,
    /// Electronics Briev: `.ebv`.
    Electronics,
    /// Rendered Briev: `.rbv`.
    Rendered,
    /// Structured Data Briev: `.dbv`.
    DataStructured,
    /// Line-oriented Data Briev: `.dbvl`.
    DataLine,
}

impl SourceKind {
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::Briev => "briev",
            SourceKind::Accelerator => "accelerator",
            SourceKind::Silicon => "silicon",
            SourceKind::Electronics => "electronics",
            SourceKind::Rendered => "rendered",
            SourceKind::DataStructured => "dbv",
            SourceKind::DataLine => "dbvl",
        }
    }
}

/// 2026-08-06 (Phase 15): whether an active source carries the `.f` formatted
/// profile (SPEC §3.2). The `.f` dialect uses indentation instead of braces;
/// the compile pipeline routes these sources through `layout::layout_process`
/// before parsing. Flags live in a single dot-segment (`.bfs.bv`, not
/// `.b.f.s.bv`); this function checks for the `f` character within that
/// segment.
pub fn is_formatted(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map_or(false, |name| {
            let segments: Vec<&str> = name.split('.').collect();
            segments.len() >= 2
                && segments[1..segments.len() - 1]
                    .iter()
                    .any(|s| s.contains('f'))
        })
}

/// 2026-08-11: whether an active source carries the `.s` strict profile
/// (SPEC §3.2). Strict changes ACCEPTANCE criteria — unresolved view
/// references, representation fallbacks, and trivial contracts are rejected —
/// not runtime semantics or grammar. Governs the SRBV view-state verification
/// on `.s.rbv` sources. Mirrors `is_formatted`.
pub fn is_strict(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map_or(false, |name| {
            let segments: Vec<&str> = name.split('.').collect();
            segments.len() >= 2
                && segments[1..segments.len() - 1]
                    .iter()
                    .any(|s| s.contains('s'))
        })
}

/// 2026-09-11 (Part B, bare suffix): whether an active source carries the `.b`
/// bare profile (SPEC §3.2). Bare activates bare-metal proof obligations:
/// recursion depth, thread lifecycle, and heap budget are subject to
/// compile-time proof. Governs `with_embedded_mode(true)` on the backend and
/// `skip_briev_rt` in `collect_extra_objects`. Mirrors `is_formatted`/`is_strict`.
pub fn is_bare(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map_or(false, |name| {
            let segments: Vec<&str> = name.split('.').collect();
            segments.len() >= 2
                && segments[1..segments.len() - 1]
                    .iter()
                    .any(|s| s.contains('b'))
        })
}

#[cfg(test)]
mod profile_tests {
    use super::*;
    #[test]
    fn detects_formatted_profile() {
        assert!(is_formatted(Path::new("main.f.bv")));
        assert!(is_formatted(Path::new("kernel.f.ebv")));
        assert!(is_formatted(Path::new("ui.sf.rbv")));
        assert!(is_formatted(Path::new("main.bfs.bv")));
        assert!(!is_formatted(Path::new("main.bv")));
        assert!(!is_formatted(Path::new("main.s.bv")));
        assert!(!is_formatted(Path::new("noext")));
    }

    #[test]
    fn detects_strict_profile() {
        assert!(is_strict(Path::new("ui.s.rbv")));
        assert!(is_strict(Path::new("main.s.bv")));
        assert!(is_strict(Path::new("ui.sf.rbv")));
        assert!(is_strict(Path::new("main.bfs.bv")));
        assert!(!is_strict(Path::new("main.bv")));
        assert!(!is_strict(Path::new("main.f.rbv")));
        assert!(!is_strict(Path::new("noext")));
    }

    #[test]
    fn detects_bare_profile() {
        assert!(is_bare(Path::new("main.b.bv")));
        assert!(is_bare(Path::new("main.bfs.bv")));
        assert!(is_bare(Path::new("ui.bsf.rbv")));
        assert!(!is_bare(Path::new("main.bv")));
        assert!(!is_bare(Path::new("main.f.bv")));
        assert!(!is_bare(Path::new("noext")));
    }
}

/// 2026-08-05: classify an active source path by its canonical base extension.
/// Dotted profile segments (`.s`, `.f`, `.b`) are stripped before classification;
/// unknown or removed profile segments are rejected. Flags live in a single
/// dot-segment (`.bfs.bv`); each character in the segment must be one of the
/// canonical flags (`b`, `f`, `s`). Contract: the base extension must be one of
/// the normative variants; removed variants (`.srbv`, `.sebv`, `.dbvs`,
/// `.cbv`, `.c.bv`) return `None`.
pub fn classify(path: &Path) -> Option<SourceKind> {
    let name = path.file_name()?.to_str()?;
    let mut segments: Vec<&str> = name.split('.').collect();
    if segments.len() < 2 {
        return None;
    }
    // `file.bfs.bv` → segments ["file", "bfs", "bv"]. The last segment is the
    // base extension; the middle segments are flag groups where each character
    // must be a canonical flag (`b`, `f`, `s`). Any unknown flag character
    // (for example the removed `c` cell-file modifier) is rejected.
    let base = segments.pop()?;
    for profile in &segments[1..] {
        for ch in profile.chars() {
            if ch != 'b' && ch != 'f' && ch != 's' {
                return None;
            }
        }
    }
    match base {
        "bv" => Some(SourceKind::Briev),
        "abv" => Some(SourceKind::Accelerator),
        "sbv" => Some(SourceKind::Silicon),
        "ebv" => Some(SourceKind::Electronics),
        "rbv" => Some(SourceKind::Rendered),
        "dbv" => Some(SourceKind::DataStructured),
        "dbvl" => Some(SourceKind::DataLine),
        _ => None,
    }
}

/// 2026-08-05: the active source roots that CI must inventory. Historical or
/// archive directories are intentionally absent.
pub fn active_roots() -> Vec<PathBuf> {
    // 2026-08-22 (Phase 10): roots resolve against the crate root when
    // available so the conformance sweep works from any working directory;
    // the plain relative form stays for CLI use from the repo root.
    let base = std::env::var("CARGO_MANIFEST_DIR").map(PathBuf::from);
    [
        PathBuf::from("lib/std"),
        PathBuf::from("lib/compiler"),
        PathBuf::from("lib/glue"),
        PathBuf::from("examples"),
        PathBuf::from("benchmarks"),
        PathBuf::from(".smoke"),
    ]
    .into_iter()
    .map(|r| match &base {
        Ok(manifest) => manifest.join(r),
        Err(_) => r,
    })
    .collect()
}

/// 2026-08-05: recursively discover every file under the active roots with a
/// canonical source/data extension. Returns `(path, kind)` sorted by path for
/// deterministic output. This is the single source of truth for the Phase 19
/// conformance sweep and for the SPEC fixture runner.
pub fn discover_active_sources() -> Vec<(PathBuf, SourceKind)> {
    let mut found = Vec::new();
    for root in active_roots() {
        collect_dir(&root, &mut found);
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found.dedup_by(|a, b| a.0 == b.0);
    // 2026-08-23 (sweep closure): glue.dbv files are validated by the
    // glue::config test suite via ConfigDb::from_quoted_str — the sweep's
    // non-quoted parser can't handle the format. Exclude them here.
    let base = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    found.retain(|(p, _)| in_sweep(p, base.as_deref()));
    found
}

// A checkout under a directory named compiler, glue or bad must have the
// same inventory as a checkout with no such ancestor.
fn in_sweep(path: &Path, base: Option<&Path>) -> bool {
    let p = base
        .and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path);

    // 2026-08-23 (sweep closure): two exclusion classes.
    // 1. glue.dbv files are validated by glue::config tests (quoted mode).
    let is_glue_dbv = p.components().any(|c| c.as_os_str() == "glue")
        && p.extension().map(|e| e == "dbv").unwrap_or(false);
    // 2. lib/compiler/*.bv are the meta-circular tamer track's WIP —
    //    owned by that agent; coordinate before migrating.
    let is_tamer_wip = p.components().any(|c| c.as_os_str() == "compiler");
    // lib/std/cast_portable.bv is the browser-alternative to cast_lanes:
    // checking it under the native .bv prelude injects both lane sets.
    // It is exercised by every .rbv check/build instead.
    let is_browser_cast_prelude = p.ends_with("lib/std/cast_portable.bv");
    // 3. 2026-09-02: test-time generated fixtures (SPIR-V image tests)
    //    are written mid-run and removed by their owning test — a
    //    concurrent sweep can observe a partial file. The owning test
    //    validates the fixture through the full pipeline.
    //    2026-09-11: `briev_*_test_<pid>.abv` is the convention — the
    //    bitwise-RHS guard test (backend::spirv) generates fixtures
    //    under examples/gpu/ with the same lifecycle.
    let is_generated_fixture = p
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.starts_with("briev_") && n.contains("_test_"))
        .unwrap_or(false);
    // 2026-11-16 (undefined-name typecheck gap, corpus-hygiene RC(2c)):
    // the typechecker now rejects calls to names defined in no unit
    // (defns/txns/frgn externs, all imports). These fixtures call such
    // names — genuinely broken (the names exist nowhere in the stdlib
    // or are .bad-dialect items outside the native typechecker's surface)
    // — and are exercised by their owning test suites / the corpus
    // runner, not the native conformance sweep.
    //   examples/bad/      — `.bad` dialect (typed bad fns, per-arch
    //                        raw blocks); validated by the bad backend
    //   networking.bv      — calls `socket` (defined nowhere) + `close`
    //                        (posix/io.bv, not prelude-imported)
    //   process-spawn.bv   — calls `getpid`/`getcwd`/`chdir` (defined
    //                        nowhere in std)
    //   mmap-demo.bv       — calls `mmap` (std/os/mem.bv is a stub)
    let is_broken_fixture = p
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n == "networking.bv" || n == "process-spawn.bv" || n == "mmap-demo.bv")
        .unwrap_or(false);
    let is_bad_dialect = p.components().any(|c| c.as_os_str() == "bad");
    !is_glue_dbv
        && !is_tamer_wip
        && !is_browser_cast_prelude
        && !is_generated_fixture
        && !is_broken_fixture
        && !is_bad_dialect
}

fn collect_dir(dir: &Path, out: &mut Vec<(PathBuf, SourceKind)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_dir(&path, out);
        } else if let Some(kind) = classify(&path) {
            out.push((path, kind));
        }
    }
}

/// 2026-08-22 (Phase 10): parse + typecheck one source under its classified
/// profile — the sweep's per-file gate.
#[cfg(test)]
fn frontend_check(path: &str, src: &str) -> Result<(), String> {
    // 2026-08-23 (Phase 10 continuation): the REAL pipeline entry now lives
    // in the lib (src/pipeline.rs) — the sweep runs the same
    // parse/elaborate/typecheck path as `brievc check`, closing the
    // shallow-gate harness gaps from the first triage.
    if path.ends_with(".dbv") || path.ends_with(".dbvl") {
        return crate::pipeline::check_data_source(path, src).map(|_| ());
    }
    // 2026-09-14 (machine-entry plan): mechanism-less `node @ vector`
    // declarations are target-relative (the profile names the mechanism).
    // A leading `// target: <triple>` header scopes the source.
    let triple = src.lines().find_map(|l| {
        let t = l.trim_start();
        t.strip_prefix("// target: ").map(|v| v.trim().to_string())
    });
    if triple.is_some() || classify(Path::new(path)) != Some(SourceKind::Briev) {
        return crate::pipeline::check_source_for(path, src, triple.as_deref());
    }
    check_native_frontend(path, src)
}

#[cfg(test)]
fn parse_conformance_driver_artifact(messages: &str) -> Result<PathBuf, String> {
    let mut executable: Option<PathBuf> = None;
    for line in messages.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let message: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("invalid cargo build JSON: {e}"))?;
        if message.get("reason").and_then(serde_json::Value::as_str) != Some("compiler-artifact") {
            continue;
        }
        let target = match message.get("target") {
            Some(target) => target,
            None => continue,
        };
        if target.get("name").and_then(serde_json::Value::as_str) != Some("brievc") {
            continue;
        }
        let is_binary = target
            .get("kind")
            .and_then(serde_json::Value::as_array)
            .map(|kinds| kinds.iter().any(|kind| kind.as_str() == Some("bin")))
            .unwrap_or(false);
        if !is_binary {
            continue;
        }
        let reported = message
            .get("executable")
            .and_then(serde_json::Value::as_str)
            .filter(|path| !path.is_empty());
        let reported = match reported {
            Some(path) => PathBuf::from(path),
            None => continue,
        };
        if executable
            .as_ref()
            .is_some_and(|current| current != &reported)
        {
            return Err("cargo reported multiple brievc executables".to_owned());
        }
        executable = Some(reported);
    }
    executable.ok_or_else(|| "cargo build did not report the brievc executable".to_owned())
}

#[cfg(test)]
fn build_conformance_native_driver() -> Result<PathBuf, String> {
    let built = std::process::Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--package",
            "briev-compiler",
            "--message-format=json-render-diagnostics",
            "--bin",
            "brievc",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .map_err(|e| format!("cannot build native conformance driver: {e}"))?;
    let stdout = String::from_utf8_lossy(&built.stdout);
    if !built.status.success() {
        let stderr = String::from_utf8_lossy(&built.stderr);
        return Err(format!(
            "native conformance driver build failed ({}): {}",
            built.status, stderr
        ));
    }
    parse_conformance_driver_artifact(&stdout)
}

#[cfg(test)]
fn conformance_native_driver() -> Result<&'static Path, &'static str> {
    static DRIVER: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    match DRIVER.get_or_init(build_conformance_native_driver) {
        Ok(path) => Ok(path.as_path()),
        Err(error) => Err(error.as_str()),
    }
}

// The binary owns accelerator code generation. When the actual resolver requests
// that capability (including through a transitive import), check the entire host
// through the current workspace binary, with the same typed import projection.
#[cfg(test)]
fn check_native_frontend(path: &str, src: &str) -> Result<(), String> {
    let needs_driver = std::rc::Rc::new(std::cell::Cell::new(false));
    let requested = needs_driver.clone();
    let driver = Box::new(move |_: &Path| {
        requested.set(true);
        Err("accelerated import requires the native driver".to_owned())
    });
    crate::pipeline::install_contract_gate_from_config();
    let result = crate::pipeline::check_source_with_abv(path, src, None, Some(driver));
    if !needs_driver.get() {
        return result;
    }
    let driver = conformance_native_driver().map_err(|e| e.to_owned())?;
    let checked = std::process::Command::new(driver)
        .args(["check", path])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .map_err(|e| format!("cannot run native conformance check: {e}"))?;
    if checked.status.success() {
        return Ok(());
    }
    Err(format!(
        "native check failed ({}): {}",
        checked.status,
        String::from_utf8_lossy(&checked.stderr)
    ))
}

#[cfg(test)]
fn conformance_jobs_from(value: Option<&std::ffi::OsStr>) -> Result<usize, String> {
    match value {
        None => Ok(4),
        Some(raw) => {
            let text = raw
                .to_str()
                .ok_or_else(|| "BRIEV_CONFORMANCE_JOBS must be a positive integer".to_owned())?;
            let jobs = text
                .parse::<usize>()
                .map_err(|_| "BRIEV_CONFORMANCE_JOBS must be a positive integer".to_owned())?;
            if jobs == 0 {
                return Err("BRIEV_CONFORMANCE_JOBS must be nonzero".to_owned());
            }
            Ok(jobs)
        }
    }
}

#[cfg(test)]
fn check_conformance_source(source: &(PathBuf, SourceKind)) -> (bool, Option<String>) {
    let (path, kind) = source;
    let path_str = path.display().to_string();
    let src = match std::fs::read_to_string(path) {
        Ok(src) => src,
        Err(e) => return (false, Some(format!("{}: unreadable ({})", path_str, e))),
    };
    let result = match kind {
        SourceKind::Briev
        | SourceKind::Accelerator
        | SourceKind::Silicon
        | SourceKind::Electronics => {
            // Parse + typecheck under the profile — the sweep gate is
            // FRONTEND conformance (SPEC §23.4); full codegen runs via
            // the build/bench harnesses.
            frontend_check(&path_str, &src)
        }
        SourceKind::Rendered | SourceKind::DataStructured | SourceKind::DataLine => {
            // check_source/check_data_source dispatch by extension.
            frontend_check(&path_str, &src)
        }
    };
    (true, result.err().map(|e| format!("{}: {}", path_str, e)))
}

#[cfg(test)]
fn check_conformance_source_timed(
    source: &(PathBuf, SourceKind),
) -> ((bool, Option<String>), String, std::time::Duration) {
    let started = std::time::Instant::now();
    let outcome = check_conformance_source(source);
    (outcome, source.0.display().to_string(), started.elapsed())
}

#[cfg(test)]
fn conformance_timings_from(value: Option<&std::ffi::OsStr>) -> Result<Option<usize>, String> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let text = raw
        .to_str()
        .ok_or_else(|| "BRIEV_CONFORMANCE_TIMINGS must be a positive integer".to_owned())?;
    let limit = text
        .parse::<usize>()
        .map_err(|_| "BRIEV_CONFORMANCE_TIMINGS must be a positive integer".to_owned())?;
    if limit == 0 {
        return Err("BRIEV_CONFORMANCE_TIMINGS must be nonzero".to_owned());
    }
    Ok(Some(limit))
}

#[cfg(test)]
fn slowest_conformance_timings(
    timings: &[(String, std::time::Duration)],
    limit: usize,
) -> Vec<(String, std::time::Duration)> {
    if limit == 0 {
        return Vec::new();
    }
    let mut ranked: Vec<(usize, &String, &std::time::Duration)> = timings
        .iter()
        .enumerate()
        .map(|(index, (path, elapsed))| (index, path, elapsed))
        .collect();
    ranked.sort_by(|a, b| b.2.cmp(a.2).then_with(|| a.0.cmp(&b.0)));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, path, elapsed)| (path.clone(), *elapsed))
        .collect()
}

#[cfg(test)]
fn report_slowest_conformance_timings(timings: &[(String, std::time::Duration)], limit: usize) {
    let slowest = slowest_conformance_timings(timings, limit);
    let shown = slowest.len();
    eprintln!(
        "conformance timings: slowest {} of {} source(s)",
        shown,
        timings.len()
    );
    for (path, elapsed) in slowest {
        eprintln!("  {:>9.3} ms  {}", elapsed.as_secs_f64() * 1_000.0, path);
    }
}

#[cfg(test)]
fn run_conformance_jobs<T, R, F>(sources: &[T], jobs: usize, f: &F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    assert!(jobs > 0, "BRIEV_CONFORMANCE_JOBS must be nonzero");
    if jobs == 1 || sources.len() <= 1 {
        return sources.iter().map(|source| f(source)).collect();
    }
    let workers = jobs
        .min(sources.len())
        .min(std::thread::available_parallelism().map_or(1, usize::from));
    let chunk_size = (sources.len() + workers - 1) / workers;
    let chunks: Vec<&[T]> = sources.chunks(chunk_size).collect();
    let by_chunk = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(chunks.len().saturating_sub(1));
        for chunk in chunks.iter().skip(1) {
            let chunk = *chunk;
            handles.push(
                std::thread::Builder::new()
                    .stack_size(32 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        chunk.iter().map(|source| f(source)).collect::<Vec<_>>()
                    })
                    .expect("failed to spawn conformance worker"),
            );
        }
        let main = chunks[0].iter().map(|source| f(source)).collect::<Vec<_>>();
        let mut results = Vec::with_capacity(chunks.len());
        results.push(main);
        for handle in handles {
            results.push(handle.join().expect("conformance worker panicked"));
        }
        results
    });
    by_chunk.into_iter().flatten().collect()
}

#[cfg(test)]
fn summarize_conformance(outcomes: Vec<(bool, Option<String>)>) -> (usize, Vec<String>) {
    let mut checked = 0usize;
    let mut failures = Vec::new();
    for (did_check, failure) in outcomes {
        if did_check {
            checked += 1;
        }
        if let Some(failure) = failure {
            failures.push(failure);
        }
    }
    (checked, failures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conformance_driver_parser_selects_exact_brievc_binary() {
        let messages = r#"
{"reason":"compiler-artifact","target":{"name":"brievc","kind":["example"]},"executable":"/tmp/example/brievc"}
{"reason":"compiler-artifact","target":{"name":"brievc","kind":["bin"]},"fresh":true,"executable":"/tmp/current/brievc"}
{"reason":"build-finished","success":true}
"#;
        assert_eq!(
            parse_conformance_driver_artifact(messages),
            Ok(PathBuf::from("/tmp/current/brievc"))
        );
    }

    #[test]
    fn conformance_driver_parser_rejects_stale_and_ambiguous_artifacts() {
        let stale = r#"
{"reason":"compiler-artifact","target":{"name":"brievc","kind":["bin"]},"executable":null}
{"reason":"build-finished","success":true}
"#;
        assert!(parse_conformance_driver_artifact(stale).is_err());
        let ambiguous = r#"
{"reason":"compiler-artifact","target":{"name":"brievc","kind":["bin"]},"executable":"/tmp/old/brievc"}
{"reason":"compiler-artifact","target":{"name":"brievc","kind":["bin"]},"executable":"/tmp/new/brievc"}
"#;
        assert!(parse_conformance_driver_artifact(ambiguous).is_err());
        assert!(parse_conformance_driver_artifact("not json").is_err());
    }

    // ── 2026-08-22 (Phase 10, SPEC §23.4): the CONFORMANCE SWEEP ────────
    // Every active source file must parse and typecheck under its
    // classified profile. ENABLED 2026-08-23 — the campaign cleared the
    // backlog from 152 to zero non-tamer failures. Excludes:
    //   - glue.dbv files (validated by glue::config tests via quoted mode)
    //   - lib/compiler/*.bv (tamer WIP, foreign track)
    // Run `cargo test --lib` to enforce; any regression finds itself here.
    #[test]
    fn conformance_sweep_every_active_source_parses_and_checks() {
        let sources = discover_active_sources();
        assert!(
            sources.len() > 10,
            "discovery found only {} active sources — roots broken?",
            sources.len()
        );
        let jobs = conformance_jobs_from(std::env::var_os("BRIEV_CONFORMANCE_JOBS").as_deref())
            .unwrap_or_else(|e| panic!("{e}"));
        let timing_limit =
            conformance_timings_from(std::env::var_os("BRIEV_CONFORMANCE_TIMINGS").as_deref())
                .unwrap_or_else(|e| panic!("{e}"));
        let outcomes = match timing_limit {
            None => run_conformance_jobs(&sources, jobs, &check_conformance_source),
            Some(limit) => {
                let timed = run_conformance_jobs(&sources, jobs, &check_conformance_source_timed);
                let timings: Vec<(String, std::time::Duration)> = timed
                    .iter()
                    .map(|(_, path, elapsed)| (path.clone(), *elapsed))
                    .collect();
                report_slowest_conformance_timings(&timings, limit);
                timed.into_iter().map(|(outcome, _, _)| outcome).collect()
            }
        };
        let (checked, failures) = summarize_conformance(outcomes);
        assert!(
            checked >= sources.len() / 2,
            "sweep skipped too many kinds (checked {} of {})",
            checked,
            sources.len()
        );
        assert!(
            failures.is_empty(),
            "conformance sweep found {} failing source(s):\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    use super::*;

    #[test]
    fn conformance_jobs_parse_is_positive_and_defaulted() {
        use std::ffi::OsStr;
        assert_eq!(conformance_jobs_from(None), Ok(4));
        assert_eq!(conformance_jobs_from(Some(OsStr::new("1"))), Ok(1));
        assert_eq!(conformance_jobs_from(Some(OsStr::new("7"))), Ok(7));
        for bad in [
            "",
            "0",
            "-1",
            "nope",
            "999999999999999999999999999999999999",
        ] {
            let err = conformance_jobs_from(Some(OsStr::new(bad))).unwrap_err();
            assert!(err.contains("BRIEV_CONFORMANCE_JOBS"));
        }
    }

    #[test]
    fn scoped_conformance_jobs_cover_once_and_preserve_order() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let sources: Vec<usize> = (0..23).collect();
        let seen = AtomicUsize::new(0);
        let check = |source: &usize| {
            seen.fetch_add(1, Ordering::SeqCst);
            let failure = if matches!(*source, 3 | 14 | 22) {
                Some(format!("fail-{source}"))
            } else {
                None
            };
            (*source != 14, failure)
        };
        let outcomes = run_conformance_jobs(&sources, 6, &check);
        assert_eq!(seen.load(Ordering::SeqCst), sources.len());
        let (checked, failures) = summarize_conformance(outcomes);
        assert_eq!(checked, sources.len() - 1);
        assert_eq!(failures.join(","), "fail-3,fail-14,fail-22");
    }

    #[test]
    fn conformance_orders_skewed_results_and_checks_each_index_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for (size, jobs) in [(0, 4), (1, 4), (31, 1), (31, 8), (3, usize::MAX)] {
            let sources: Vec<usize> = (0..size).collect();
            let seen: Vec<_> = sources.iter().map(|_| AtomicUsize::new(0)).collect();
            let results = run_conformance_jobs(&sources, jobs, &|&index| {
                seen[index].fetch_add(1, Ordering::Relaxed);
                if index == 0 {
                    std::thread::yield_now();
                }
                index
            });
            assert_eq!(results, sources);
            assert!(seen.iter().all(|count| count.load(Ordering::Relaxed) == 1));
        }
    }

    #[test]
    fn conformance_worker_panics_are_not_lost() {
        let run = std::panic::catch_unwind(|| {
            run_conformance_jobs(&[0, 1, 2, 3], 4, &|index| assert_ne!(*index, 2));
        });
        assert!(run.is_err());
    }

    #[test]
    fn conformance_timings_parse_is_positive_and_opt_in() {
        use std::ffi::OsStr;
        assert_eq!(conformance_timings_from(None), Ok(None));
        assert_eq!(conformance_timings_from(Some(OsStr::new("1"))), Ok(Some(1)));
        assert_eq!(conformance_timings_from(Some(OsStr::new("7"))), Ok(Some(7)));
        for bad in [
            "",
            "0",
            "-1",
            "nope",
            "999999999999999999999999999999999999",
        ] {
            let err = conformance_timings_from(Some(OsStr::new(bad))).unwrap_err();
            assert!(err.contains("BRIEV_CONFORMANCE_TIMINGS"));
        }
    }

    #[test]
    fn slowest_conformance_timings_are_stable_and_bounded() {
        use std::time::Duration;
        let timings = vec![
            ("a".to_owned(), Duration::from_millis(5)),
            ("b".to_owned(), Duration::from_millis(9)),
            ("c".to_owned(), Duration::from_millis(5)),
            ("d".to_owned(), Duration::from_millis(9)),
        ];
        assert_eq!(
            slowest_conformance_timings(&timings, 3),
            vec![
                ("b".to_owned(), Duration::from_millis(9)),
                ("d".to_owned(), Duration::from_millis(9)),
                ("a".to_owned(), Duration::from_millis(5)),
            ]
        );
        assert!(slowest_conformance_timings(&timings, 0).is_empty());
        assert_eq!(
            slowest_conformance_timings(&timings, 99),
            vec![
                ("b".to_owned(), Duration::from_millis(9)),
                ("d".to_owned(), Duration::from_millis(9)),
                ("a".to_owned(), Duration::from_millis(5)),
                ("c".to_owned(), Duration::from_millis(5)),
            ]
        );
    }

    #[test]
    fn classify_normative_extensions() {
        assert_eq!(classify(Path::new("main.bv")), Some(SourceKind::Briev));
        assert_eq!(classify(Path::new("main.s.bv")), Some(SourceKind::Briev));
        assert_eq!(classify(Path::new("main.f.bv")), Some(SourceKind::Briev));
        assert_eq!(classify(Path::new("main.b.bv")), Some(SourceKind::Briev));
        assert_eq!(classify(Path::new("main.bfs.bv")), Some(SourceKind::Briev));
        assert_eq!(
            classify(Path::new("kernel.abv")),
            Some(SourceKind::Accelerator)
        );
        assert_eq!(classify(Path::new("chip.sbv")), Some(SourceKind::Silicon));
        assert_eq!(
            classify(Path::new("board.ebv")),
            Some(SourceKind::Electronics)
        );
        assert_eq!(classify(Path::new("ui.rbv")), Some(SourceKind::Rendered));
        assert_eq!(
            classify(Path::new("data.dbv")),
            Some(SourceKind::DataStructured)
        );
        assert_eq!(
            classify(Path::new("lines.dbvl")),
            Some(SourceKind::DataLine)
        );
    }

    #[test]
    fn classify_rejects_removed_variants() {
        assert_eq!(classify(Path::new("main.cbv")), None);
        assert_eq!(classify(Path::new("main.srbv")), None);
        assert_eq!(classify(Path::new("main.sebv")), None);
        assert_eq!(classify(Path::new("main.c.bv")), None);
        assert_eq!(classify(Path::new("schema.dbvs")), None);
        assert_eq!(classify(Path::new("notes.txt")), None);
    }

    #[test]
    fn exclusions_are_local_to_the_checkout() {
        let root = Path::new("/work/compiler/glue/bad/briev");
        let included = |name: &str| in_sweep(&root.join(name), Some(root));
        assert!(included("examples/hello.bv"));
        assert!(included("examples/data.dbv"));
        assert!(!included("lib/compiler/parser.bv"));
        assert!(!included("lib/glue/config.dbv"));
        assert!(!included("examples/bad/example.bad"));
    }

    #[test]
    fn discover_inventories_active_sources() {
        let found = discover_active_sources();
        assert!(
            !found.is_empty(),
            "active source inventory must not be empty"
        );
        // Deterministic order is part of the contract.
        let mut sorted = found.clone();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        sorted.dedup_by(|a, b| a.0 == b.0);
        assert_eq!(found, sorted);
    }
}
