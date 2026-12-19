// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! W3′ — the escape hatch must not contradict a derived fact.
//!
//! Plan: `.opencode/plans/2026-12-10-w3-escape-hatch-veto.md`.
//!
//! The ownership scheduler derives which allocations escape. `Free#` is the
//! disclosed escape from that scheduler, and where it contradicts the
//! derivation the program has a use-after-free (keyword-taxonomy.md §5: the
//! error arm). These tests drive the real `brievc` binary end to end so the
//! diagnostic text, the exit status and the emission are all asserted.
//!
//! History: the rule found 11 sites in `lib/std` that all had the shape
//! `let owned = (buf as Data) as String; Free#(buf); term owned;` — building a
//! String and freeing the header they were about to return. They were latent
//! only because `emit_free` elides arena/alloca allocations, so the free was a
//! no-op; under a Malloc strategy the same source is a use-after-free.

use std::path::PathBuf;
use std::process::{Command, Output};

/// Write a program to a per-test temp file and return its path.
fn write_tmp(tag: &str, src: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("escape_free_{}_{}.bv", tag, std::process::id()));
    std::fs::write(&p, src).expect("write temp .bv");
    p
}

/// Run `brievc build <program>` and capture everything.
fn build(tag: &str, src: &str) -> (Output, PathBuf) {
    let path = write_tmp(tag, src);
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", &path.to_string_lossy()])
        .output()
        .expect("spawn brievc");
    (out, path)
}

/// Both streams, for diagnostics assertions.
fn combined(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Invariant 1: freeing an allocation that escapes by being RETURNED is a
/// compile error naming the value and the proof.
#[test]
fn free_of_returned_local_is_an_error() {
    let (out, path) = build(
        "returned",
        r#"
defn adopt() [true][term::Length >= 0] -> String {
    let buf: Int = Alloc#(16) as Int;
    Store#(buf, 7, 8);
    let owned: String = (buf as Data) as String;
    Free#(buf as Ptr<Bit<8>>);
    term owned;
}
node main [beginprogram][true] {
    Print#(adopt());
    endprogram 0;
}
"#,
    );
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        !out.status.success(),
        "a free of a returned allocation must not compile, got success:\n{text}"
    );
    assert!(
        text.contains("use-after-free"),
        "the diagnostic must name the defect class:\n{text}"
    );
    assert!(
        text.contains("`buf`") && text.contains("is returned to the caller"),
        "the diagnostic must name the value AND the proof (invariant 4):\n{text}"
    );
    assert!(
        text.contains("remove the `Free#`"),
        "the diagnostic must give the fix:\n{text}"
    );
}

/// Invariant 2: the same for escape by a STATE write, with its own reason
/// string — proof that the rule consumes distinct facts, not one heuristic.
#[test]
fn free_of_state_stored_local_is_an_error() {
    let (out, path) = build(
        "statewrite",
        r#"
let slot: Int = 0;
node main [beginprogram][true] {
    let buf: Int = Alloc#(16) as Int;
    Store#(buf, 7, 8);
    slot = buf;
    Free#(buf as Ptr<Bit<8>>);
    Print#(1);
    endprogram 0;
}
"#,
    );
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        !out.status.success(),
        "a free of a state-stored allocation must not compile:\n{text}"
    );
    assert!(
        text.contains("is stored into program state"),
        "the state-write escape must report its own reason:\n{text}"
    );
}

/// Invariant 3: no over-reach. Freeing a NON-escaping allocation still
/// compiles, still frees, and the program still runs.
#[test]
fn free_of_non_escaping_local_is_accepted() {
    let (out, path) = build(
        "nonescape",
        r#"
node main [beginprogram][true] {
    let buf: Int = Alloc#(16) as Int;
    Store#(buf, 7, 8);
    Print#(Load#(buf, 8));
    Free#(buf as Ptr<Bit<8>>);
    endprogram 0;
}
"#,
    );
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success(),
        "freeing a non-escaping allocation is legal and must compile:\n{text}"
    );
    assert!(
        !text.contains("use-after-free"),
        "no diagnostic may fire on the canonical pattern:\n{text}"
    );
}

/// Invariant 7 (the staged-flip evidence): the detector is connected to the
/// compiled program, not only to `memcheck`. A program that replicates the
/// stdlib shape is rejected — so the gate cannot pass by inspecting nothing.
#[test]
fn escape_free_report_finds_the_known_site() {
    let src = r#"
defn adopt(p: Int) [p > 0][term::Length >= 0] -> String {
    let buf: Int = Alloc#(9) as Int;
    Store#(buf, 0, 8);
    Store#(buf + 8, 0, 1);
    let owned: String = (buf as Data) as String;
    Free#(buf as Ptr<Bit<8>>);
    term owned;
}
node main [beginprogram][true] {
    Print#(adopt(1));
    endprogram 0;
}
"#;
    let (out, path) = build("knownsite", src);
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        !out.status.success() && text.contains("use-after-free"),
        "the shape the stdlib used to contain must be rejected:\n{text}"
    );
    assert!(
        text.contains("adopt"),
        "the diagnostic must name the function:\n{text}"
    );
}

/// Build a program into a fresh directory and RUN it, returning stdout.
fn build_and_run(tag: &str, src: &str) -> String {
    let path = write_tmp(tag, src);
    let stem = path.file_stem().unwrap().to_string_lossy().to_string();
    let mut out_dir = std::env::temp_dir();
    out_dir.push(format!("escape_free_out_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).expect("out dir");
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &path.to_string_lossy(),
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc");
    assert!(build.status.success(), "build failed: {}", combined(&build));
    let binary = out_dir.join(&stem);
    let run = Command::new(&binary).output().expect("run program");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir_all(&out_dir);
    format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    )
}

/// Invariant 6: a String produced by the ADOPTION path and one produced by the
/// compiler's own construction path are interchangeable — same `Length`, same
/// bytes, and the adopted handle carries the compiler's `[len][bytes][NUL]`
/// layout (first data byte at handle + 8).
///
/// This is the gate that lets the adoption recipe live in one place in stdlib:
/// if codegen's layout and the stdlib's `Store#`/`Copy#` writes ever disagree,
/// one of these numbers moves.
#[test]
fn adopted_and_constructed_strings_are_interchangeable() {
    let stdout = build_and_run(
        "interchange",
        r#"
node main [beginprogram][true] {
    let src: String = "hello";
    let raw: Int = Alloc#(6) as Int;
    Copy#(raw, ((src as Data) as Int) + 8, 5);
    Store#(raw + 5, 0, 1);
    let adopted: String = cstr_to_string(raw);
    // 1. the adopted Length equals the constructed one
    Print#(adopted::Length);
    Print#(src::Length);
    // 2. the bytes are the same
    Print#(adopted);
    // 3. the handle has the compiler's layout: data starts at handle + 8
    Print#(Load#((adopted as Data as Int) + 8, 1));
    Free#(raw as Ptr<Bit<8>>);
    endprogram 0;
}
"#,
    );
    assert_eq!(
        stdout, "55hello104",
        "adopted and constructed Strings must be interchangeable (Length, bytes, \
         handle+8 layout); got {stdout:?}"
    );
}

/// Invariant 5: the "[len][bytes][NUL]" adoption recipe is a CENSUS that may
/// only shrink. The recipe is duplicated by design in mirror lanes
/// (`cast_lanes.bv` / `cast_portable.bv`) and by unrelated callers
/// (`os/dir.bv` resizes, `fs.bv` grows), so this does not demand one copy —
/// it demands that the number of copies never grows unnoticed.
///
/// 2026-12-10: 17 sites when the census was written. The AI lane's copy was
/// consolidated into `cast_lanes.bv`'s `cstr_to_string` in the same change, so
/// that particular duplicate is gone; the rest are per-lane mirrors.
#[test]
fn adoption_recipe_census_ratchet() {
    const CEILING: usize = 17;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut count = 0usize;
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    collect_bv(&root.join("lib"), &mut files);
    for file in &files {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for line in text.lines() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if line.contains("Alloc#(8 +") {
                count += 1;
            }
        }
    }
    assert!(
        count <= CEILING,
        "the [len][bytes][NUL] adoption recipe went UP: {count} > {CEILING}.\
         A new copy is a new place for the layout to drift from codegen — \
         reuse the canonical primitive (`cast_lanes.bv::cstr_to_string` / \
         `glue/c/types.bv::cstr_to_briev`) instead of writing the recipe again."
    );
    assert!(
        count > 0,
        "census is inspecting nothing — the scan found no .bv files under lib/"
    );
}

/// Every `.bv` under a directory (sorted, so the census is deterministic).
fn collect_bv(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_bv(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("bv") {
            out.push(path);
        }
    }
    out.sort();
}

/// Invariant 2 (the arm deferred until the summaries were split): passing an
/// allocation to a callee that PROVABLY retains it (writes it into program
/// state) and then freeing it is an error, with its own reason string.
#[test]
fn free_of_local_passed_to_retaining_param_is_an_error() {
    let (out, path) = build(
        "retained",
        r#"
let slot: Int = 0;
defn keep_it(p: Int) [p > 0][term >= 0] -> Int {
    slot = p;
    term 0;
}
node main [beginprogram][true] {
    let buf: Int = Alloc#(16) as Int;
    when buf > 0 {
        keep_it(buf);
        Free#(buf as Ptr<Bit<8>>);
    };
    endprogram 0;
}
"#,
    );
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        !out.status.success(),
        "freeing a value a callee retains must not compile:\n{text}"
    );
    assert!(
        text.contains("is passed to `keep_it`, which retains it"),
        "the retain arm must name the callee and the proof:\n{text}"
    );
}

/// The counter-case that made the first version of this rule wrong: a callee
/// that RETURNS its argument is not retaining it, so freeing after the call is
/// legal. `summarize_escapes` cannot tell the two apart; `summarize_retains`
/// can, because it only marks a parameter that provably reaches program state.
#[test]
fn returning_callee_is_not_retention() {
    let (out, path) = build(
        "returnsarg",
        r#"
defn pass_through(p: Int) [p > 0][term >= 0] -> Int {
    Store#(p, 7, 8);
    term p;
}
node main [beginprogram][true] {
    let buf: Int = Alloc#(16) as Int;
    when buf > 0 {
        let same: Int = pass_through(buf);
        Free#(buf as Ptr<Bit<8>>);
        Print#(same);
    };
    endprogram 0;
}
"#,
    );
    let text = combined(&out);
    let _ = std::fs::remove_file(&path);
    assert!(
        out.status.success(),
        "a callee that returns its argument does not retain it, so this is legal:\n{text}"
    );
    assert!(
        !text.contains("use-after-free"),
        "returning an argument must not be reported as retention:\n{text}"
    );
}

/// 2026-12-11 (invariant 5): the ownership derivation must never leave the pass
/// with an owned value it cannot name a releaser for.
///
/// A gap is not a conservative drop. The pass inserts no release for it — the
/// wrong releaser corrupts the heap while a skipped release only leaks — but it
/// records `GapNoKind` so the census can prove zero instead of the gap hiding
/// among the intentional leaks. The sweep covers the pinned fixtures plus the
/// user-declared colls, whose ownership was only just derived, with a floor on
/// the number of programs inspected: a sweep that checks nothing must fail.
#[test]
fn no_ownership_gap_on_the_pinned_fixtures() {
    let tier1 = std::path::Path::new("tests/tier1");
    let load = std::path::Path::new("tests/fixtures/load");
    let mut swept = 0usize;
    let mut gaps = Vec::new();
    for dir in [tier1, load] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("bv") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            // The pinned set plus the two user-declared colls. Everything else is
            // covered by the full gate; keeping the per-commit sweep narrow keeps
            // it honest about being a subset.
            let pinned = matches!(
                name.as_str(),
                "match_arm_binding_leak.bv"
                    | "string_concat_probe.bv"
                    | "unused_result_free.bv"
                    | "nested_local_dominance.bv"
                    | "enum_local_return.bv"
                    | "enum_state_lifetime.bv"
                    | "defer_tail_call.bv"
                    | "arena_smoke.bv"
                    | "arena_free_cast.bv"
                    | "collection_index_store_gate.bv"
                    | "fixed_collection_elements_gate.bv"
            ) || name.contains("owned");
            if !pinned {
                continue;
            }
            let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
                .args([
                    "memcheck",
                    &path.to_string_lossy(),
                    "--stdlib-path",
                    "lib/std",
                ])
                .output()
                .expect("spawn brievc memcheck");
            let text = combined(&out);
            assert!(out.status.success(), "memcheck failed for {name}: {text}");
            swept += 1;
            // The section is printed for every program; a program that emits no
            // line at all would silently pass, so require the marker.
            let marker = text
                .lines()
                .find(|l| l.contains("ownership gaps (owned but no named releaser)"))
                .unwrap_or_else(|| panic!("{name}: the gap census did not run:\n{text}"));
            let count: usize = marker
                .rsplit(':')
                .next()
                .and_then(|n| n.trim().parse().ok())
                .unwrap_or_else(|| panic!("{name}: unparsable gap count: {marker}"));
            if count > 0 {
                gaps.push(format!("{name}: {count}"));
            }
        }
    }
    assert!(
        swept >= 10,
        "the sweep must inspect a meaningful subset, inspected {swept}"
    );
    assert!(
        gaps.is_empty(),
        "owned values with no named releaser (a derivation bug, not a leak by design): {gaps:?}"
    );
}

/// 2026-12-11 (plan `2026-12-11-hygiene-alias-and-named-sendto.md`, item A):
/// a refinement of a `coll` cannot be expressed, so the "refinement alias is
/// unowned" gap recorded by the ownership switch is UNREACHABLE rather than
/// debt.
///
/// Probed three ways before this test was written: a refinement whose parent is
/// the stdlib `List`, a refinement whose parent is a `coll` declared in the SAME
/// file, and a value of such a type. All three are rejected — a refinement
/// parent resolves through a table that does not carry colls, and a coll literal
/// has type `List<T>`, never the refinement.
///
/// This test is the PIN, not the proof: the day the language permits coll
/// refinements, it fails and reopens the ownership question with the evidence
/// already in hand. Without it, a future change would silently reintroduce an
/// unowned owner.
#[test]
fn a_coll_refinement_cannot_be_declared() {
    // (1) a coll declared in this file cannot be a refinement parent.
    let (out, _) = build(
        "coll_refinement_parent",
        "coll obj Bag<T> { data: Ptr<T>; };\n\
         type Ints: Bag<Int> { };\n\
         defn take(xs: Ints) -> Int { term 1; };\n",
    );
    assert!(
        !out.status.success(),
        "a coll must not be accepted as a refinement parent: {}",
        combined(&out)
    );
    assert!(
        combined(&out).contains("undefined variable 'Bag'"),
        "the rejection must name the parent, not fail incidentally: {}",
        combined(&out)
    );

    // (0) CONTROL: the same helper reports SUCCESS for a legal coll program, so
    // the two rejections below are the language's verdict and not a broken
    // harness. Without this, `!status.success()` would pass on any error at all.
    let (ok, _) = build(
        "coll_refinement_control",
        "coll obj Bag<T> { data: Ptr<T>; };\n\
         defn take(xs: Bag<Int>) -> Int { term 1; };\n",
    );
    assert!(
        ok.status.success(),
        "the harness must compile a legal coll program: {}",
        combined(&ok)
    );

    // (2) a value cannot have a refined coll type either.
    let (out, _) = build(
        "coll_refinement_value",
        "coll obj Bag<T> { data: Ptr<T>; };\n\
         type Ints: Bag<Int> { };\n\
         defn make() -> Int { let xs: Ints = [1]; term 1; };\n",
    );
    assert!(
        !out.status.success(),
        "a refined coll type must not accept a value: {}",
        combined(&out)
    );
}

/// 2026-12-17: a local initialized to static storage and assigned a fresh
/// String on a guard path may hold either storage at function exit. The
/// ownership pass must not promote the branch-local owner to an unconditional
/// release; doing so calls `free` on a `.rodata` pointer when the guard is
/// false (`WebHeap.free: Invalid allocation pointer` in the browser).
#[test]
fn conditional_string_owner_is_not_freed_unconditionally() {
    let dir = std::env::temp_dir().join(format!("escape_free_conditional_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    let source = dir.join("conditional_owned.bv");
    std::fs::write(
        &source,
        r#"
defn slen(s: String) -> Int { term s::Length; };
defn check(flag: Bool) -> Int {
    let text: String = "";
    when flag { text = (5 + 1) as String; };
    let n: Int = slen(text);
    term n;
};
"#,
    )
    .expect("write fixture");
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--llvm",
            "--keep-all-defns",
            "--out",
        ])
        .arg(&dir)
        .output()
        .expect("spawn brievc");
    assert!(
        out.status.success(),
        "conditional-owner fixture failed to compile:\n{}",
        combined(&out)
    );
    let ir = std::fs::read_to_string(dir.join("conditional_owned.ll")).expect("read LLVM IR");
    let signature = ir.find("@check(").expect("check must be emitted");
    let start = ir[..signature].rfind("define ").expect("define start");
    let end = ir[start..].find("\n}").expect("body close") + start;
    let body = &ir[start..end];
    assert!(
        !body.contains("call void @free"),
        "a conditional String owner must not be freed unconditionally:\n{body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
