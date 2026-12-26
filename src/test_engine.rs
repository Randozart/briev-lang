// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-11-10 (SPEC §8.11): reference-interpreter engine for `test` blocks.
//!
//! `test domain { expect …; };` declarations are typechecked but never
//! lowered or emitted. `brievc test` compiles the file to typed AST, strips
//! the test blocks for program setup, and executes each body in a FRESH
//! interpreter (fresh `init` seeding; program globals/imports shared
//! read-only). The interpreter is the reference engine (Rule 5).

use crate::ast::top::TestBlock;
use crate::ast::{Statement, TopLevel};
use crate::errors::RuntimeError;
use crate::interpreter::{Interpreter, TapeDraw, TapeDrawKind, VirtualHeap};
use crate::pipeline::{BuildOptions, compile_to_typed_checked};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 2026-12-26 (blood-adoption P4): replay-token prefix. A token is
/// `b1v_` + lowercase hex of a JSON record; `brievc test --replay TOKEN`
/// re-runs the exact seeded block against the recorded draw values.
pub const TOKEN_PREFIX: &str = "b1v_";

/// 2026-12-26 (blood-adoption P4): total re-run budget for shrinking one
/// failing seeded block (each step = one fresh interpreter). A shrinker
/// that can run forever is a hang classifier; the cap keeps it bounded.
const SHRINK_STEP_BUDGET: usize = 256;

/// Result of compiling a file for tests: `None` means the file declares no
/// test blocks; `Some` may have an empty report list when `--domain` matched
/// nothing.
#[derive(Debug, Clone)]
pub struct TestRun {
    pub reports: Vec<TestReport>,
    pub domains: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TestReport {
    /// `domain#n` (n is 1-based within the domain, in source order).
    pub label: String,
    pub passed: bool,
    /// Failure text (empty on pass).
    pub detail: String,
    /// 2026-12-26 (blood-adoption P4): the replay token for a failed SEEDED
    /// block (after shrinking). `None` for unseeded blocks and for passes.
    pub replay_token: Option<String>,
}

/// 2026-12-26 (blood-adoption P4): options for a test run (`brievc test`
/// `--seed N` / `--replay TOKEN`). Default = seed 0, no replay.
#[derive(Debug, Clone, Default)]
pub struct TestOptions {
    pub seed: u64,
    pub replay: Option<String>,
}

/// 2026-12-26 (blood-adoption P4): the JSON carried in a `b1v_…` token.
/// `msg` is the `expect` expression that failed; a replay must reproduce
/// the SAME expectation failure, not just any failure.
#[derive(Debug, Serialize, Deserialize)]
struct TokenRecord {
    v: u32,
    label: String,
    seed: u64,
    msg: String,
    draws: Vec<TokenDraw>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "m")]
enum TokenDraw {
    #[serde(rename = "pick")]
    Pick { n: i64, v: i64 },
    #[serde(rename = "span")]
    Span { lo: i64, hi: i64, v: i64 },
}

/// How a block's tape is set up (2026-12-26, blood-adoption P4).
enum TapeSetup {
    /// Unseeded block — no tape binding, the §8.11 reference semantics.
    None,
    /// Seeded block, live SplitMix64 tape.
    Live(u64),
    /// Replay: serve these recorded draw values in order.
    Recorded(Vec<i64>),
}

/// Does the source lex to a `test` keyword? Cheap pre-check before paying for
/// a typed compile in the runner.
pub fn source_has_tests(source: &str) -> bool {
    crate::lexer::tokenize(source)
        .map(|tokens| {
            tokens
                .iter()
                .any(|(t, _)| matches!(t, crate::lexer::Token::Test))
        })
        .unwrap_or(false)
}

/// Compile and run every test block in `source`. `domain` filters by exact
/// domain label. `Ok(None)` = no test blocks; `Ok(Some(empty))` = blocks exist
/// but none match the filter. Default options (seed 0, no replay).
pub fn run_tests(
    file_path: &str,
    source: &str,
    domain: Option<&str>,
) -> Result<Option<TestRun>, String> {
    run_tests_with(file_path, source, domain, &TestOptions::default())
}

/// 2026-12-26 (blood-adoption P4): `run_tests` with seed/replay options.
/// `--replay` bypasses running the blocks and replays one recorded seeded
/// failure instead (see `replay_token`).
pub fn run_tests_with(
    file_path: &str,
    source: &str,
    domain: Option<&str>,
    opts: &TestOptions,
) -> Result<Option<TestRun>, String> {
    if let Some(token) = &opts.replay {
        return replay_run(file_path, source, token).map(Some);
    }
    let (blocks, program) = compile_blocks(file_path, source)?;
    if blocks.is_empty() {
        return Ok(None);
    }
    let domains = block_domains(&blocks);
    let labelled = labelled_blocks(&blocks);
    let tests: Vec<(String, TestBlock)> = labelled
        .into_iter()
        .filter(|(_, t)| domain.map(|want| want == t.domain).unwrap_or(true))
        .collect();
    let reports = tests
        .iter()
        .map(|(label, block)| run_seeded_or_plain(&program, label, block, opts.seed))
        .collect();
    Ok(Some(TestRun { reports, domains }))
}

/// 2026-12-26 (blood-adoption P4): compile and split test blocks off the
/// program (the §8.11 no-emission rule — blocks never reach codegen).
fn compile_blocks(
    file_path: &str,
    source: &str,
) -> Result<(Vec<TestBlock>, Vec<TopLevel>), String> {
    let opts = BuildOptions {
        file_path: file_path.to_string(),
        ..Default::default()
    };
    let (items, _, _) = compile_to_typed_checked(file_path, source, &opts)?.into_parts();
    let blocks: Vec<TestBlock> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::TestBlock(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    let program: Vec<TopLevel> = items
        .into_iter()
        .filter(|item| !matches!(item, TopLevel::TestBlock(_)))
        .collect();
    Ok((blocks, program))
}

/// Every domain label in source order, deduplicated.
fn block_domains(blocks: &[TestBlock]) -> Vec<String> {
    let mut domains: Vec<String> = Vec::new();
    for t in blocks {
        if !domains.contains(&t.domain) {
            domains.push(t.domain.clone());
        }
    }
    domains
}

/// 2026-12-26 (blood-adoption P4): attach each block's `domain#n` label
/// (n is 1-based within its domain, in source order). Shared by the runner
/// and the replay lookup so a token's label resolves to one block.
fn labelled_blocks(blocks: &[TestBlock]) -> Vec<(String, TestBlock)> {
    let mut per_domain: HashMap<String, usize> = HashMap::new();
    blocks
        .iter()
        .map(|t| {
            let n = per_domain.entry(t.domain.clone()).or_insert(0);
            *n += 1;
            (format!("{}#{}", t.domain, n), t.clone())
        })
        .collect()
}

/// 2026-12-26 (blood-adoption P4): one block, seeded or plain. A failing
/// seeded block shrinks (when an `expect` failed) and mints a replay token
/// appended to the detail; a plain block keeps the §8.11 detail verbatim.
fn run_seeded_or_plain(
    program: &[TopLevel],
    label: &str,
    block: &TestBlock,
    base_seed: u64,
) -> TestReport {
    if !block.seeded {
        let detail = match run_one_raw(program, &block.body, TapeSetup::None) {
            Ok(run) => run.outcome.err().unwrap_or_default(),
            Err(err) => err,
        };
        return TestReport {
            label: label.to_string(),
            passed: detail.is_empty(),
            detail,
            replay_token: None,
        };
    }
    let seed = block_seed(base_seed, label);
    let run = match run_one_raw(program, &block.body, TapeSetup::Live(seed)) {
        Ok(run) => run,
        Err(err) => return failed_seeded(label, err, None),
    };
    let Err(err) = run.outcome else {
        return TestReport {
            label: label.to_string(),
            passed: true,
            detail: String::new(),
            replay_token: None,
        };
    };
    let (draws, msg) = match &run.expectation {
        Some(msg) => (
            shrink_draws(program, &block.body, &run.draws, msg),
            msg.clone(),
        ),
        None => (run.draws.clone(), err.clone()),
    };
    let token = build_token(label, seed, &msg, &draws);
    failed_seeded(
        label,
        format!("{err}\n  replay: brievc test --replay {token}"),
        Some(token),
    )
}

/// A failed seeded-block report; `token` is `Some` when a replay token was minted.
fn failed_seeded(label: &str, detail: String, token: Option<String>) -> TestReport {
    TestReport {
        label: label.to_string(),
        passed: false,
        detail,
        replay_token: token,
    }
}

/// 2026-12-26 (blood-adoption P4): the per-block seed — the base seed mixed
/// with the block label so one `--seed N` gives each block its own stream
/// and two blocks never share draws.
fn block_seed(base: u64, label: &str) -> u64 {
    let mut h = base ^ 0x9E37_79B9_7F4A_7C15;
    for b in label.bytes() {
        h = (h ^ b as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h ^= h >> 31;
    }
    h
}

/// One block run's outcome plus the draws the tape made.
struct BlockRun {
    outcome: Result<(), String>,
    /// The failed `expect` expression when the block failed at one.
    expectation: Option<String>,
    draws: Vec<TapeDraw>,
}

/// Run one block body in a fresh interpreter. Outer `Err` = setup failure
/// (seed/init/globals — not a block failure, never shrunk); the block's own
/// failure is `Ok(BlockRun { outcome: Err(..), .. })`.
fn run_one_raw(
    program: &[TopLevel],
    body: &[Statement],
    tape: TapeSetup,
) -> Result<BlockRun, String> {
    let mut interp = Interpreter::new();
    interp.load_program(program);
    interp
        .seed_inits(program)
        .map_err(|e| format!("seed inits: {e:?}"))?;
    for item in program.iter() {
        if let TopLevel::Statement(stmt) = item {
            interp.exec_stmt(stmt).map_err(|e| format!("setup: {e}"))?;
        }
    }
    arm_tape(&mut interp, tape);
    for stmt in body {
        if let Err(err) = interp.exec_stmt(stmt) {
            let (outcome, expectation) = block_failure(err);
            return Ok(BlockRun {
                outcome: Err(outcome),
                expectation,
                draws: interp.heap.tape_draws(),
            });
        }
    }
    Ok(BlockRun {
        outcome: Ok(()),
        expectation: None,
        draws: interp.heap.tape_draws(),
    })
}

/// 2026-12-26 (blood-adoption P4): bind `tape` and start its state on the
/// heap. The receiver is an opaque handle — the draw intrinsics ignore it
/// and read the tape from the heap — so any Int binding is enough.
fn arm_tape(interp: &mut Interpreter, tape: TapeSetup) {
    match tape {
        TapeSetup::None => {}
        TapeSetup::Live(seed) => {
            interp.heap.start_tape(seed);
            interp
                .state
                .insert("tape".to_string(), crate::interpreter::Value::int(0));
        }
        TapeSetup::Recorded(values) => {
            interp.heap.replay_tape(values);
            interp
                .state
                .insert("tape".to_string(), crate::interpreter::Value::int(0));
        }
    }
}

/// 2026-12-26 (blood-adoption P4): classify a block failure. The `expect`
/// expression is kept verbatim so the shrinker and the replay judge compare
/// the SAME expectation, not just "any failure".
fn block_failure(err: RuntimeError) -> (String, Option<String>) {
    let expectation = match &err {
        RuntimeError::ExpectationFailed(expr) => Some(expr.clone()),
        _ => None,
    };
    (format!("{err}"), expectation)
}

/// 2026-12-26 (blood-adoption P4): the lower bound a draw can shrink to.
fn draw_lower_bound(kind: &TapeDrawKind) -> i64 {
    match kind {
        TapeDrawKind::Pick { .. } => 0,
        TapeDrawKind::Span { lo, .. } => *lo,
    }
}

/// 2026-12-26 (blood-adoption P4): re-run the block with draw `index` set to
/// `candidate`; true iff it still fails on the SAME expectation.
fn fails_on(
    program: &[TopLevel],
    body: &[Statement],
    values: &[i64],
    index: usize,
    candidate: i64,
    expectation: &str,
) -> bool {
    let mut trial = values.to_vec();
    trial[index] = candidate;
    match run_one_raw(program, body, TapeSetup::Recorded(trial)) {
        Ok(run) => run.outcome.is_err() && run.expectation.as_deref() == Some(expectation),
        Err(_) => false,
    }
}

/// 2026-12-26 (blood-adoption P4): shrink a failing seeded block's draws.
/// Each draw is walked down (lower extreme first, then binary search) and a
/// smaller value is kept only when the block still fails on the SAME
/// expectation, within `SHRINK_STEP_BUDGET` re-runs. Sizes, not values, are
/// what shrinks — a draw's bound (`n` / `lo..=hi`) is the program's, fixed.
fn shrink_draws(
    program: &[TopLevel],
    body: &[Statement],
    original: &[TapeDraw],
    expectation: &str,
) -> Vec<TapeDraw> {
    let mut best: Vec<TapeDraw> = original.to_vec();
    let mut steps = 0usize;
    for i in 0..best.len() {
        if steps >= SHRINK_STEP_BUDGET {
            break;
        }
        let lower = draw_lower_bound(&best[i].kind);
        if best[i].value <= lower {
            continue;
        }
        let values: Vec<i64> = best.iter().map(|d| d.value).collect();
        steps += 1;
        if fails_on(program, body, &values, i, lower, expectation) {
            best[i].value = lower;
            continue;
        }
        // `lo` passed, `hi` failed — keep the failing half.
        let mut lo = lower;
        let mut hi = best[i].value;
        while hi - lo > 1 && steps < SHRINK_STEP_BUDGET {
            let mid = lo + (hi - lo) / 2;
            steps += 1;
            if fails_on(program, body, &values, i, mid, expectation) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        best[i].value = hi;
    }
    best
}

/// 2026-12-26 (blood-adoption P4): mint the `b1v_…` token for a seeded
/// failure — the label, the block's seed, the exact failed `expect`, and the
/// (shrunk) draw values as hex-encoded JSON (version 1).
fn build_token(label: &str, seed: u64, msg: &str, draws: &[TapeDraw]) -> String {
    let record = TokenRecord {
        v: 1,
        label: label.to_string(),
        seed,
        msg: msg.to_string(),
        draws: draws.iter().map(draw_to_token).collect(),
    };
    let json = serde_json::to_vec(&record).expect("token record serializes");
    format!("{TOKEN_PREFIX}{}", hex_encode(&json))
}

/// Record a draw in token form (its bound and value, so a replay validates
/// the draw against the program's own bound).
fn draw_to_token(draw: &TapeDraw) -> TokenDraw {
    match draw.kind {
        TapeDrawKind::Pick { n } => TokenDraw::Pick { n, v: draw.value },
        TapeDrawKind::Span { lo, hi } => TokenDraw::Span {
            lo,
            hi,
            v: draw.value,
        },
    }
}

/// The recorded value of a token draw.
fn token_value(draw: &TokenDraw) -> i64 {
    match draw {
        TokenDraw::Pick { v, .. } | TokenDraw::Span { v, .. } => *v,
    }
}

/// 2026-12-26 (blood-adoption P4): decode and validate a replay token. Every
/// failure names the fix (copy verbatim, re-record, delete the entry).
fn parse_token(token: &str) -> Result<TokenRecord, String> {
    let Some(body) = token.trim().strip_prefix(TOKEN_PREFIX) else {
        return Err(format!(
            "a replay token starts with `{TOKEN_PREFIX}`; copy it verbatim from the `--replay` hint printed after a seeded test failure"
        ));
    };
    let bytes = hex_decode(body).ok_or_else(|| {
        "the replay token is not valid hex — copy it verbatim from the `--replay` hint; do not edit it".to_string()
    })?;
    let record: TokenRecord = serde_json::from_slice(&bytes).map_err(|e| {
        format!("the replay token does not decode ({e}) — copy it verbatim; do not edit it")
    })?;
    if record.v != 1 {
        return Err(format!(
            "replay token version {} is not supported (this compiler reads version 1) — re-record the token",
            record.v
        ));
    }
    Ok(record)
}

/// 2026-12-26 (blood-adoption P4): replay one recorded seeded failure from
/// its `b1v_…` token. `Ok(())` = the exact expectation failure reproduced;
/// `Err(msg)` = malformed token, a block this file no longer has, or a
/// failure that no longer reproduces (the test changed).
pub fn replay_token(file_path: &str, source: &str, token: &str) -> Result<(), String> {
    let record = parse_token(token)?;
    let (blocks, program) = compile_blocks(file_path, source)?;
    replay_record(&record, &blocks, &program)
}

/// 2026-12-26 (blood-adoption P4): `--replay` as a `TestRun` — a reproduced
/// failure is PASS; a changed or vanished failure is FAIL with the reason.
fn replay_run(file_path: &str, source: &str, token: &str) -> Result<TestRun, String> {
    let record = match parse_token(token) {
        Ok(record) => record,
        Err(err) => {
            return Ok(TestRun {
                reports: vec![failed_seeded("replay", err, None)],
                domains: Vec::new(),
            });
        }
    };
    let (blocks, program) = compile_blocks(file_path, source)?;
    let domains = block_domains(&blocks);
    let label = record.label.clone();
    let report = match replay_record(&record, &blocks, &program) {
        Ok(()) => TestReport {
            label,
            passed: true,
            detail: String::new(),
            replay_token: None,
        },
        Err(detail) => failed_seeded(&label, detail, None),
    };
    Ok(TestRun {
        reports: vec![report],
        domains,
    })
}

/// 2026-12-26 (blood-adoption P4): the replay judge — the block named by the
/// token must still exist, be seeded, draw the recorded values (bounds
/// validated by the tape), and fail on the SAME expectation.
fn replay_record(
    record: &TokenRecord,
    blocks: &[TestBlock],
    program: &[TopLevel],
) -> Result<(), String> {
    let labelled = labelled_blocks(blocks);
    let Some((_, block)) = labelled.into_iter().find(|(l, _)| *l == record.label) else {
        return Err(format!(
            "the replay token names `{}`, which this file no longer declares — delete the regression entry, or restore the block",
            record.label
        ));
    };
    if !block.seeded {
        return Err(format!(
            "the replay token names `{}`, which is no longer a seeded `(seed: Int)` test block — re-record or delete the entry",
            record.label
        ));
    }
    let values: Vec<i64> = record.draws.iter().map(token_value).collect();
    let run = run_one_raw(program, &block.body, TapeSetup::Recorded(values))?;
    let now = match &run.outcome {
        Ok(()) => {
            return Err(format!(
                "the replay token does not reproduce: `{}` now passes. Delete this regression entry — if the pass is wrong, the failure was environment-dependent (find what the test read)",
                record.label
            ));
        }
        Err(err) => run.expectation.clone().unwrap_or_else(|| err.clone()),
    };
    if now == record.msg {
        return Ok(());
    }
    Err(format!(
        "the replay token does not reproduce: `{}` failed differently. Recorded: {}; now: {}. The test changed; re-record the token.",
        record.label, record.msg, now
    ))
}

/// Lowercase hex of `bytes`.
fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Decode lowercase/uppercase hex; `None` on an odd length or non-hex byte.
fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in text.as_bytes().chunks(2) {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out.push(((hi << 4) | lo) as u8);
    }
    Some(out)
}
