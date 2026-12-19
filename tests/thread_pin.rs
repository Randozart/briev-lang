//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// 2026-11-16 (per-worker arena plan, Stage 2a): explicit worker threads.
//
// Proves the threaded lane end to end:
//   1. `on thread <N>` emits one reactor tick per worker plus the pointer table
//      the runtime pool indexes.
//   2. main starts the pool ONCE before the loop and balances the two barriers
//      around its own tick.
//   3. The linked program produces the same output as an unpinned build — the
//      pin changes where nodes fire, never what the program computes.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// 2026-12-14: a parked worker can outlive a successful print. Keep a
/// deadline until the harness itself bounds each linked subprocess.
fn run_pinned(binary: &Path) -> Output {
    let run = Command::new("timeout")
        .args(["-k", "2", "15"])
        .arg(binary)
        .output()
        .expect("start pinned program with timeout");
    assert_ne!(
        run.status.code(),
        Some(124),
        "{} did not terminate in 15s; check worker shutdown. stdout: {} stderr: {}",
        binary.display(),
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr),
    );
    run
}

/// Build the fixture to LLVM IR and return the module text.
fn emit_ir(name: &str, out_dir: &Path) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = root.join("tests/fixtures").join(name);
    let _ = std::fs::remove_dir_all(out_dir);
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        output.status.success(),
        "build failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stem = name.trim_end_matches(".bv");
    let ll = out_dir.join(format!("{stem}.ll"));
    std::fs::read_to_string(&ll).expect("read emitted .ll")
}

/// The body of one emitted function, up to the next `define`/`declare`.
fn function_body<'a>(ll: &'a str, header: &str) -> &'a str {
    let start = ll
        .find(header)
        .unwrap_or_else(|| panic!("function not found: {header}"));
    let rest = &ll[start..];
    let end = rest.find("\ndefine ").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn pinned_program_emits_per_worker_ticks() {
    let out = common::scratch_root("thread_pin").join("thread_pin_ir");
    let ll = emit_ir("thread_pin_smoke.bv", &out);

    // One tick per worker; worker 0 keeps the canonical name.
    assert!(
        ll.contains("define void @reactor_tick(ptr noalias nocapture %state)"),
        "worker 0's tick must keep the canonical @reactor_tick name"
    );
    assert!(
        ll.contains("define void @reactor_tick_w1(ptr noalias nocapture %state)"),
        "worker 1 must get its own tick function"
    );
    assert!(
        !ll.contains("@reactor_tick_w2"),
        "only the pinned workers exist (2 workers, indices 0 and 1)"
    );

    // The pool table: one entry per worker, entry 0 null because main runs it.
    assert!(
        ll.contains(
            "@__briev_worker_fns = internal constant [2 x ptr] [ptr null, ptr @reactor_tick_w1]"
        ),
        "the worker table must map index 1 to @reactor_tick_w1"
    );

    // Node placement: each tick contains only its own node's body.
    let tick0 = function_body(&ll, "define void @reactor_tick(");
    let tick1 = function_body(&ll, "define void @reactor_tick_w1(");
    assert!(
        tick0.contains("bump_a") || tick0.contains("counter_a"),
        "worker 0's tick should carry bump_a's state access"
    );
    assert!(
        !tick1.contains("counter_a"),
        "worker 1's tick must not touch worker 0's state: {tick1}"
    );
}

#[test]
fn threaded_main_starts_once_and_balances_the_barriers() {
    let out = common::scratch_root("thread_pin").join("thread_pin_main");
    let ll = emit_ir("thread_pin_smoke.bv", &out);
    let main = function_body(&ll, "define i32 @main(");

    // Started exactly once, before the loop, with the declared worker count.
    assert_eq!(
        main.matches("call i64 @briev_workers_start").count(),
        1,
        "the pool must be started once, not per tick"
    );
    assert!(
        main.contains("@__briev_worker_fns"),
        "main must hand the worker table to the pool"
    );
    // Per tick: release → own tick → wait.
    let release = main
        .find("call void @briev_workers_release()")
        .expect("release");
    let tick = main.find("call void @reactor_tick(ptr").expect("tick");
    let wait = main.find("call void @briev_workers_wait()").expect("wait");
    assert!(
        release < tick && tick < wait,
        "each tick must be bracketed: release, tick, wait"
    );
    // And joined at the end.
    assert!(
        main.contains("call void @briev_workers_stop()"),
        "main must stop and join the pool at .end"
    );

    // The pool ABI is declared, so the module links against the runtime.
    for symbol in [
        "declare i64 @briev_workers_start(i64, ptr, ptr)",
        "declare void @briev_workers_release()",
        "declare void @briev_workers_wait()",
        "declare void @briev_workers_stop()",
    ] {
        assert!(ll.contains(symbol), "missing pool declaration: {symbol}");
    }
}

#[test]
fn phased_workers_consume_guards_sampled_before_release() {
    let out = common::scratch_root("thread_pin").join("ordered");
    let ll = emit_ir("thread_pin_phases.bv", &out);
    let main = function_body(&ll, "define i32 @main(");
    let sample = main
        .find("call void @__briev_sample_worker_guards(")
        .unwrap();
    let release = main.find("call void @briev_workers_release()").unwrap();
    let wait = main.find("call void @briev_workers_wait()").unwrap();
    assert!(sample < release && release < wait);
    let sampler = function_body(&ll, "define internal void @__briev_sample_worker_guards(");
    assert_eq!(sampler.matches("call i8 @pre_").count(), 5);
    for (tick, node) in [
        ("reactor_tick", "start"),
        ("reactor_tick_w1", "finish"),
        ("reactor_tick_w2", "repeat"),
    ] {
        let body = function_body(&ll, &format!("define void @{tick}("));
        assert!(body.contains("load i1, ptr getelementptr"));
        assert!(body.contains(&format!("call void @txn_{node}(")));
        assert!(!body.contains("@pre_"));
        let txn = function_body(&ll, &format!("define void @txn_{node}("));
        assert!(!txn.contains("@llvm.assume"));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let binary = out.join("thread_pin_phases");
    let linked = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--out"])
        .arg(&out)
        .arg(root.join("tests/fixtures/thread_pin_phases.bv"))
        .output()
        .unwrap();
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    for (rounds, expected) in [("1", "3"), ("257", "771")] {
        let run = Command::new("timeout")
            .args(["-k", "2", "15"])
            .env("BRIEV_PHASE_ROUNDS", rounds)
            .arg(&binary)
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), expected);
    }
}

#[test]
fn workers_publish_each_epoch_only_after_both_results_arrive() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/thread_pin_epoch_handoff.bv");
    let output = tempfile::tempdir().unwrap();
    for mode in ["0", "1"] {
        let out = output.path().join(mode);
        let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HIR_EMIT", mode)
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            built.status.success(),
            "{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = run_pinned(&out.join("thread_pin_epoch_handoff"));
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"42\n84\n126\n168\n");
    }
}

#[test]
fn phased_workers_can_publish_through_native_pointer_atomics() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("atomic-workers.bv");
    let store_source = r#"
let phase: Int = 0;
let payload: Int = 0;
let ready: Int = 0;
let received: Int = 0;

async on thread 0 node producer [phase == 0][phase == 1] {
    AtomicStore#(&payload, 42, relaxed);
    AtomicStore#(&ready, 1, release);
    phase = 1;
    term;
}

async on thread 1 node consumer [phase == 1][phase == 2] {
    when AtomicLoad#(&ready, acquire) == 1 {
        received = AtomicLoad#(&payload, relaxed);
        phase = 2;
    };
    term;
}

async on thread 0 node finish [phase == 2][true] {
    Print#(received);
    endprogram 0;
}
"#;
    let exchange_source = store_source.replace(
        "AtomicStore#(&ready, 1, release);",
        "let previous = AtomicXchg#(&ready, 1, release);\n    when previous != 0 { endprogram 9; };",
    );
    for (program, opcode) in [
        (store_source, "store atomic"),
        (exchange_source.as_str(), "atomicrmw xchg"),
    ] {
        std::fs::write(&source, program).unwrap();
        for mode in ["0", "1"] {
            qualify_atomic_publication(dir.path(), &source, mode, opcode);
        }
    }
}

fn qualify_atomic_publication(dir: &Path, source: &Path, mode: &str, opcode: &str) {
    let out = dir.join(mode);
    let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(source)
        .arg("--out")
        .arg(&out)
        .env("BRIEV_HIR_EMIT", mode)
        .output()
        .unwrap();
    assert!(built.status.success(), "HIR={mode}: {built:?}");
    let ir = std::fs::read_to_string(out.join("atomic-workers.ll")).unwrap();
    assert!(ir.lines().any(|line| {
        line.contains(opcode)
            && line
                .split_whitespace()
                .any(|word| word.trim_end_matches(',') == "release")
    }));
    assert!(
        ir.lines()
            .any(|line| line.contains("load atomic") && line.contains(" acquire,"))
    );
    let run = run_pinned(&out.join("atomic-workers"));
    assert!(run.status.success(), "HIR={mode}: {run:?}");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "42");
}

#[test]
fn standard_atomic_bitwise_operations_return_the_previous_value() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("atomic-stdlib.bv");
    std::fs::write(
        &source,
        r#"
import { atomic_fetch_and, atomic_fetch_or, atomic_fetch_xor } from "std/atomic.bv";

let cell: Int = 0;
async node start [beginprogram][true] {
    AtomicStore#(&cell, 12);
    let p = &cell;
    when p as Int >= 0 {
        when atomic_fetch_and(p, 10) != 12 || AtomicLoad#(p) != 8 { endprogram 1; };
        when atomic_fetch_or(p, 3) != 8 || AtomicLoad#(p) != 11 { endprogram 2; };
        when atomic_fetch_xor(p, 6) != 11 || AtomicLoad#(p) != 13 { endprogram 3; };
        when AtomicCas#(p, 1, 21) != 13 || AtomicLoad#(p) != 13 { endprogram 4; };
        when AtomicCas#(p, 13, 21) != 13 || AtomicLoad#(p) != 21 { endprogram 5; };
        endprogram 0;
    };
    endprogram 6;
}
"#,
    )
    .unwrap();
    for mode in ["0", "1"] {
        let out = dir.path().join(mode);
        let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("build")
            .arg(&source)
            .arg("--out")
            .arg(&out)
            .env("BRIEV_HIR_EMIT", mode)
            .output()
            .unwrap();
        assert!(built.status.success(), "HIR={mode}: {built:?}");
        let run = run_pinned(&out.join("atomic-stdlib"));
        assert!(run.status.success(), "HIR={mode}: {run:?}");
    }
}

#[test]
fn pinned_program_runs_the_secondary_worker_to_completion() {
    let out = common::scratch_root("thread_pin").join("thread_pin_run");
    let ll = emit_ir("thread_pin_smoke.bv", &out);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let runtime = root.join("lib/runtime/briev_rt.c");
    let binary = out.join("thread_pin_smoke");

    // The harness link line, verbatim — the threaded lane must link with it.
    let link = Command::new("clang")
        .args([
            "-O2",
            "-march=native",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            &out.join("thread_pin_smoke.ll").to_string_lossy(),
            &runtime.to_string_lossy(),
            "-o",
            &binary.to_string_lossy(),
        ])
        .output()
        .expect("spawn clang");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    assert!(!ll.is_empty());

    let run = run_pinned(&binary);
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "pinned program failed: stdout={stdout} stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "3",
        "worker 1 must run until its counter reaches 3"
    );
}

// ── 2026-11-16 (thread-lane E1): the threaded arm must beat the async phase ──

/// `emit_main` used to prefer the async-phase arm, which runs `@async_body_*`
/// on the main thread and never touches the worker barriers. A pinned program
/// taking that arm left every worker parked on `release` while its nodes
/// silently never fired.
///
/// This fixture is deliberately NOT "lightweight" async
/// (`src/backend/llvm/strategy.rs` grants that only to pure bodies with a
/// non-constant `bounded_pre`), so before the fix it took the async-phase arm.
#[test]
fn pinned_non_lightweight_async_uses_the_threaded_arm() {
    let out = common::scratch_root("thread_pin").join("thread_pin_async");
    let ll = emit_ir("thread_pin_async_guard.bv", &out);
    let main = function_body(&ll, "define i32 @main(");

    assert!(
        main.contains("call void @briev_workers_release()")
            && main.contains("call void @briev_workers_wait()"),
        "main must bracket the tick with the worker barriers"
    );
    assert!(
        !main.contains("call void @async_body_"),
        "a pinned program must not take the async-phase arm — its bodies would \
         run on the main thread while every worker waits at the barrier"
    );

    // And the pool really runs: worker 1's node prints and ends the program.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let binary = out.join("thread_pin_async_guard");
    let link = Command::new("clang")
        .args([
            "-O2",
            "-march=native",
            &out.join("thread_pin_async_guard.ll").to_string_lossy(),
            &root.join("lib/runtime/briev_rt.c").to_string_lossy(),
            "-o",
            &binary.to_string_lossy(),
        ])
        .output()
        .expect("spawn clang");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = run_pinned(&binary);
    assert!(
        run.status.success(),
        "pinned async program failed: stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "42",
        "worker 1's node must actually fire (a parked worker would print nothing)"
    );
}

// ── 2026-11-16 (thread-lane E3): the both-allocate refusal is retired ────────

/// Two pinned workers that both allocate from the bump arena. This pair was
/// refused while the arena cursor was a single shared slot; with one triple per
/// worker it is accepted, and the partition is what the IR must show.
///
/// `%State` is an LLVM type, so the injected slot *names* never appear in emitted
/// IR — the assertion is on indices: the six arena slots occupy the tail of
/// `%State`, worker 0's tick touches exactly the first three and worker 1's
/// exactly the last three, and main initialises all six once (the reservation).
#[test]
fn two_pinned_workers_may_both_allocate() {
    let out = common::scratch_root("thread_pin").join("thread_pin_alloc");
    let ll = emit_ir("thread_pin_alloc.bv", &out);

    assert!(
        ll.contains("define void @reactor_tick(ptr noalias nocapture %state)"),
        "worker 0's tick must exist"
    );
    assert!(
        ll.contains("define void @reactor_tick_w1(ptr noalias nocapture %state)"),
        "worker 1's tick must exist"
    );

    // The arena is used: the two runtime-sized allocations are not folded away.
    let state_line = ll
        .lines()
        .find(|l| l.starts_with("%State = type {"))
        .expect("%State type");
    let fields = state_line.matches(',').count() + 1;
    assert!(
        fields >= 9,
        "4 user fields + 6 per-worker arena slots expected, got: {state_line}"
    );

    let arena_indices = |body: &str| -> Vec<usize> {
        let mut idx: Vec<usize> = body
            .match_indices("getelementptr inbounds %State, ptr %state, i32 0, i32 ")
            .filter_map(|(pos, pat)| {
                body[pos + pat.len()..]
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .and_then(|n| n.parse().ok())
            })
            .collect();
        idx.sort_unstable();
        idx.dedup();
        idx
    };
    // The arena slots are the last six fields; the user fields are the rest.
    let arena_lo = fields - 6;
    let tick0 = function_body(&ll, "define void @reactor_tick(");
    let tick1 = function_body(&ll, "define void @reactor_tick_w1(");
    let own0: Vec<usize> = arena_indices(tick0)
        .into_iter()
        .filter(|i| *i >= arena_lo)
        .collect();
    let own1: Vec<usize> = arena_indices(tick1)
        .into_iter()
        .filter(|i| *i >= arena_lo)
        .collect();
    assert_eq!(
        own0.len(),
        3,
        "worker 0 must touch exactly its own ptr/end/base, got {own0:?} in:\n{tick0}"
    );
    assert_eq!(
        own1.len(),
        3,
        "worker 1 must touch exactly its own ptr/end/base, got {own1:?} in:\n{tick1}"
    );
    assert!(
        own0.iter().all(|i| *i < arena_lo + 3) && own1.iter().all(|i| *i >= arena_lo + 3),
        "workers must not share an arena cursor: w0={own0:?} w1={own1:?}"
    );

    // And it runs: worker 1's own allocation round-trips through Store#/Load#.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let binary = out.join("thread_pin_alloc");
    let link = Command::new("clang")
        .args([
            "-O2",
            "-march=native",
            &out.join("thread_pin_alloc.ll").to_string_lossy(),
            &root.join("lib/runtime/briev_rt.c").to_string_lossy(),
            "-o",
            &binary.to_string_lossy(),
        ])
        .output()
        .expect("spawn clang");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = run_pinned(&binary);
    assert!(
        run.status.success(),
        "allocating pinned program failed: stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "9",
        "worker 1's own allocation round-trips (Store# 9 → Load# 9)"
    );
}

#[test]
fn pinned_workers_write_disjoint_regions_of_one_shared_array() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("region_thread_probe.bv");
    std::fs::write(
        &source,
        r#"
let epoch: Int = 0;
let done0: Int = -1;
let done1: Int = -1;
let done2: Int = -1;
let done3: Int = -1;
let acc: Int[8];

defn fill_region(p: Ptr<Int>, value: Int) {
    foreach r in 0..2 { p[r] = value + r; };
}

async on thread 0 node work0 [epoch < 1 && done0 < epoch][done0 == epoch] {
    fill_region(&acc[0], 10);
    done0 = epoch;
    term;
}
async on thread 1 node work1 [epoch < 1 && done1 < epoch][done1 == epoch] {
    fill_region(&acc[2], 20);
    done1 = epoch;
    term;
}
async on thread 2 node work2 [epoch < 1 && done2 < epoch][done2 == epoch] {
    fill_region(&acc[4], 30);
    done2 = epoch;
    term;
}
async on thread 3 node work3 [epoch < 1 && done3 < epoch][done3 == epoch] {
    fill_region(&acc[6], 40);
    done3 = epoch;
    term;
}
async on thread 0 node advance [epoch < 1 && done0 == epoch && done1 == epoch && done2 == epoch && done3 == epoch][true] {
    epoch = epoch + 1;
    term;
}
async on thread 0 node finish [epoch == 1][true] {
    foreach i in 0..8 { Print#(acc[i]); Print#(" "); };
    endprogram;
}
"#,
    )
    .unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&source)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "disjoint region probe failed to build:\n{}\n{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let run = run_pinned(&out.join("region_thread_probe"));
    assert!(
        run.status.success(),
        "disjoint region probe failed at runtime: {:?}\nstderr: {}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "10 11 20 21 30 31 40 41",
        "four workers must fill one shared output array with no gather step"
    );
}
