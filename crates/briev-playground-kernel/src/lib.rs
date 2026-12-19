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
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Browser-oriented, no-OS execution kernel for the Learn Briev playground.
//!
//! 2026-12-19 (#289 Slice 1): this crate compiles the compiler's existing
//! lexer, layout, parser, typechecker and reference interpreter to
//! `wasm32-unknown-unknown`. The WASM module has zero host imports; source
//! reaches it only as bytes and output/diagnostics return as JSON over linear
//! memory. Native builds provide the same `run` API for tests.
//!
//! Supported milestone-1 subset: pure one-shot scripts, `print!`/`println!`,
//! `defn`, callable `txn`, and top-level script statements. Imports, stdlib,
//! foreign bindings, stage/user macros, raw-memory intrinsics and reactive /
//! DOM declaration forms are refused before execution. Host intrinsics remain
//! representable so the deny-all capability seam rejects them explicitly.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

use briev_compiler::ast::{Expr, Statement, TopLevel};
use briev_compiler::host::{DenyAllHost, HostCapabilities, OutputSink};
use briev_compiler::interpreter::{ExecutionLimits, Interpreter, install_execution_limits};
use briev_compiler::macros::eval::Sandbox;
use briev_compiler::plugin::PluginManager;
use briev_compiler::plugin::print_plugin::PrintPlugin;
use briev_compiler::plugin::script_plugin::ScriptPlugin;
use briev_compiler::type_universe::TypeUniverse;
use serde::{Deserialize, Serialize};

/// Wire/API protocol version. Bump on incompatible request/result changes.
pub const PROTOCOL_VERSION: u32 = 1;

pub const MAX_FUEL_STEPS: u64 = 200_000;
pub const MAX_CALL_DEPTH: u32 = 1_000;
pub const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
pub const MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_MACRO_STEPS: u64 = 200_000;
pub const MAX_WALL_TIME_MS: u64 = 2_000;

/// Requested source dialect. The format is explicit, never inferred from
/// punctuation (mirroring `brievc`'s extension routing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceFormat {
    #[serde(rename = "bv")]
    Bv,
    #[serde(rename = "f.bv")]
    FBv,
}

/// Per-run bounds. The host configures the authoritative wall-clock timer and
/// WASM memory maximum; the kernel validates these values against the approved
/// ceilings and enforces fuel/depth/output/input/macro deterministically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunLimits {
    pub fuel_steps: u64,
    pub max_call_depth: u32,
    pub max_macro_steps: u64,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub max_memory_bytes: usize,
    pub wall_time_ms: u64,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            fuel_steps: MAX_FUEL_STEPS,
            max_call_depth: MAX_CALL_DEPTH,
            max_macro_steps: MAX_MACRO_STEPS,
            max_input_bytes: MAX_INPUT_BYTES,
            max_output_bytes: MAX_OUTPUT_BYTES,
            max_memory_bytes: MAX_MEMORY_BYTES,
            wall_time_ms: MAX_WALL_TIME_MS,
        }
    }
}

/// In-memory request used by native callers and the WASM bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Source bytes; must be valid UTF-8.
    pub source: Vec<u8>,
    pub format: SourceFormat,
    pub limits: RunLimits,
}

/// Severity for a user-facing diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

/// One bounded diagnostic. Line and column are 1-based when the shared
/// frontend supplied a source location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

impl Diagnostic {
    fn error(message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Error,
            message: message.into(),
            line: None,
            column: None,
        }
    }

    fn warning(message: impl Into<String>) -> Self {
        Self {
            severity: DiagnosticSeverity::Warning,
            message: message.into(),
            line: None,
            column: None,
        }
    }

    fn with_location_from_message(message: String) -> Self {
        let (line, column) = extract_location(&message);
        Self {
            severity: DiagnosticSeverity::Error,
            message,
            line,
            column,
        }
    }
}

/// Execution outcome. Only `Completed` and `OutputTruncated` represent a
/// successfully evaluated program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Completed,
    CompileError,
    Denied,
    FuelExhausted,
    CallDepthExhausted,
    MacroBudgetExhausted,
    OutputTruncated,
    InputTooLarge,
    InvalidInput,
    RuntimeError,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Completed => "completed",
            RunStatus::CompileError => "compile_error",
            RunStatus::Denied => "denied",
            RunStatus::FuelExhausted => "fuel_exhausted",
            RunStatus::CallDepthExhausted => "call_depth_exhausted",
            RunStatus::MacroBudgetExhausted => "macro_budget_exhausted",
            RunStatus::OutputTruncated => "output_truncated",
            RunStatus::InputTooLarge => "input_too_large",
            RunStatus::InvalidInput => "invalid_input",
            RunStatus::RuntimeError => "runtime_error",
        }
    }
}

/// Result delivered to the worker bridge. `stdout` is always valid UTF-8.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunResult {
    pub protocol: u32,
    pub status: RunStatus,
    pub stdout: String,
    pub diagnostics: Vec<Diagnostic>,
}

impl RunResult {
    fn new(status: RunStatus, diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            status,
            stdout: String::new(),
            diagnostics,
        }
    }
}

/// JSON request accepted by the WASM bridge. `source` is a JSON string (hence
/// UTF-8); the Rust API also accepts raw bytes and performs the same strict
/// UTF-8 validation.
#[derive(Debug, Deserialize)]
struct WireRequest {
    #[serde(default = "protocol_version")]
    protocol: u32,
    source: String,
    format: SourceFormat,
    #[serde(default)]
    limits: RunLimits,
}

fn protocol_version() -> u32 {
    PROTOCOL_VERSION
}

struct BoundedOutput {
    limit: usize,
    bytes: RefCell<Vec<u8>>,
    truncated: Cell<bool>,
}

impl BoundedOutput {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            bytes: RefCell::new(Vec::new()),
            truncated: Cell::new(false),
        }
    }

    fn append_text(&self, text: &str) {
        if self.truncated.get() {
            return;
        }
        let mut bytes = self.bytes.borrow_mut();
        let remaining = self.limit.saturating_sub(bytes.len());
        if text.len() <= remaining {
            bytes.extend_from_slice(text.as_bytes());
            return;
        }
        let mut cut = remaining;
        while cut > 0 && !text.is_char_boundary(cut) {
            cut -= 1;
        }
        bytes.extend_from_slice(&text.as_bytes()[..cut]);
        self.truncated.set(true);
    }

    fn snapshot(&self) -> String {
        // Every append accepts only valid UTF-8 and cuts on a char boundary.
        String::from_utf8(self.bytes.borrow().clone()).unwrap_or_default()
    }
}

impl OutputSink for BoundedOutput {
    fn write_text(&self, text: &str) -> Result<(), String> {
        self.append_text(text);
        Ok(())
    }

    fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        let text = std::str::from_utf8(bytes)
            .map_err(|error| format!("Print# output is not valid UTF-8: {error}"))?;
        self.append_text(text);
        Ok(())
    }

    fn truncated(&self) -> bool {
        self.truncated.get()
    }
}

struct RunGuards {
    previous_limits: Option<ExecutionLimits>,
    previous_output: Option<Rc<dyn OutputSink>>,
    previous_host: Option<Rc<dyn HostCapabilities>>,
}

impl RunGuards {
    fn install(output: Rc<BoundedOutput>, limits: ExecutionLimits) -> Self {
        // Always install an explicit deny-all host. Native tests and the wasm
        // artifact therefore exercise the same policy seam.
        let previous_host = briev_compiler::host::install_host(Some(Rc::new(DenyAllHost)));
        let previous_output =
            briev_compiler::host::install_output_sink(Some(output as Rc<dyn OutputSink>));
        let previous_limits = install_execution_limits(Some(limits));
        Self {
            previous_limits,
            previous_output,
            previous_host,
        }
    }
}

impl Drop for RunGuards {
    fn drop(&mut self) {
        let _ = install_execution_limits(self.previous_limits);
        let _ = briev_compiler::host::install_output_sink(self.previous_output.take());
        let _ = briev_compiler::host::install_host(self.previous_host.take());
    }
}

/// Validate and execute one bounded playground run.
pub fn run(request: &RunRequest) -> RunResult {
    if let Err(diagnostic) = validate_limits(&request.limits) {
        return RunResult::new(RunStatus::InvalidInput, vec![diagnostic]);
    }
    if request.source.len() > request.limits.max_input_bytes {
        return RunResult::new(
            RunStatus::InputTooLarge,
            vec![Diagnostic::error(format!(
                "source is {} bytes; the input limit is {} bytes",
                request.source.len(),
                request.limits.max_input_bytes
            ))],
        );
    }
    let output = Rc::new(BoundedOutput::new(request.limits.max_output_bytes));
    let guards = RunGuards::install(
        Rc::clone(&output),
        ExecutionLimits {
            fuel_steps: request.limits.fuel_steps,
            max_call_depth: request.limits.max_call_depth,
        },
    );
    let mut result = run_inner(request, &output);
    drop(guards);
    result.stdout = output.snapshot();
    if output.truncated.get() {
        result.diagnostics.push(Diagnostic::warning(format!(
            "output truncated at {} bytes",
            request.limits.max_output_bytes
        )));
        if result.status == RunStatus::Completed {
            result.status = RunStatus::OutputTruncated;
        }
    }
    result
}

/// Decode a JSON request from linear-memory bytes and return JSON result bytes.
/// This is the only entry used by the WASM bridge.
pub fn run_json_request(request: &[u8]) -> Vec<u8> {
    let result = match serde_json::from_slice::<WireRequest>(request) {
        Ok(wire) => {
            if wire.protocol != PROTOCOL_VERSION {
                RunResult::new(
                    RunStatus::InvalidInput,
                    vec![Diagnostic::error(format!(
                        "unsupported kernel protocol {} (expected {})",
                        wire.protocol, PROTOCOL_VERSION
                    ))],
                )
            } else {
                run(&RunRequest {
                    source: wire.source.into_bytes(),
                    format: wire.format,
                    limits: wire.limits,
                })
            }
        }
        Err(error) => RunResult::new(
            RunStatus::InvalidInput,
            vec![Diagnostic::error(format!(
                "invalid kernel request: {error}"
            ))],
        ),
    };
    serde_json::to_vec(&result).unwrap_or_else(|error| {
        format!(
            "{{\"protocol\":{},\"status\":\"runtime_error\",\"stdout\":\"\",\"diagnostics\":[{{\"severity\":\"error\",\"message\":\"result serialization failed: {}\"}}]}}",
            PROTOCOL_VERSION,
            error.to_string().replace('"', "'")
        )
        .into_bytes()
    })
}

fn validate_limits(limits: &RunLimits) -> Result<(), Diagnostic> {
    let check = |name: &str, value: u64, ceiling: u64| -> Result<(), Diagnostic> {
        if value == 0 || value > ceiling {
            return Err(Diagnostic::error(format!(
                "limit '{name}' must be between 1 and {ceiling}, got {value}"
            )));
        }
        Ok(())
    };
    check("fuel_steps", limits.fuel_steps, MAX_FUEL_STEPS)?;
    check(
        "max_call_depth",
        u64::from(limits.max_call_depth),
        u64::from(MAX_CALL_DEPTH),
    )?;
    check("max_macro_steps", limits.max_macro_steps, MAX_MACRO_STEPS)?;
    check(
        "max_input_bytes",
        limits.max_input_bytes as u64,
        MAX_INPUT_BYTES as u64,
    )?;
    check(
        "max_output_bytes",
        limits.max_output_bytes as u64,
        MAX_OUTPUT_BYTES as u64,
    )?;
    check(
        "max_memory_bytes",
        limits.max_memory_bytes as u64,
        MAX_MEMORY_BYTES as u64,
    )?;
    check("wall_time_ms", limits.wall_time_ms, MAX_WALL_TIME_MS)?;
    Ok(())
}

/// Pick the one entry callable for a one-shot script:
/// 1. the ScriptPlugin-synthesized `script_main` node, else
/// 2. a single explicit transaction whose precondition contains `beginprogram`.
///
/// The second form supports the approved entry/callable-txn construct without
/// running a reactor: the node is called once and must stop through
/// `endprogram`/`term` (the typechecker owns the one-entry conflict check).
fn entry_function(items: &[TopLevel]) -> Option<String> {
    if items
        .iter()
        .any(|item| matches!(item, TopLevel::Transaction(t) if t.name == "script_main"))
    {
        return Some("script_main".to_string());
    }
    let mut entries: Vec<String> = Vec::new();
    for item in items {
        if let TopLevel::Transaction(txn) = item {
            let mut found = false;
            briev_compiler::ast::visit::walk_expr(&txn.contract.pre_condition, &mut |expr| {
                found |= matches!(expr, Expr::BeginProgram)
            });
            if found {
                entries.push(txn.name.clone());
            }
        }
    }
    (entries.len() == 1).then(|| entries.remove(0))
}

fn compile_failure(diagnostic: Diagnostic) -> RunResult {
    RunResult::new(RunStatus::CompileError, vec![diagnostic])
}

fn denied_failure(diagnostic: Diagnostic) -> RunResult {
    RunResult::new(RunStatus::Denied, vec![diagnostic])
}

fn parse_source(source: &str, format: SourceFormat) -> Result<Vec<TopLevel>, RunResult> {
    let tokens = match format {
        SourceFormat::Bv => {
            briev_compiler::lexer::tokenize(source).map_err(|error| error.to_string())
        }
        SourceFormat::FBv => {
            briev_compiler::layout::layout_process(source).map_err(|error| error.to_string())
        }
    }
    .map_err(|message| compile_failure(Diagnostic::with_location_from_message(message)))?;
    let mut parser = briev_compiler::parser::Parser::new(tokens, source);
    parser
        .parse_program()
        .map_err(|error| compile_failure(Diagnostic::with_location_from_message(error.to_string())))
}

fn build_plugins(max_macro_steps: u64) -> PluginManager {
    let mut plugins = PluginManager::new()
        .with_sandbox(Sandbox::deny_all_with_budget(max_macro_steps))
        .with_enabled_only(vec!["print".to_string(), "script".to_string()]);
    plugins.register(Box::new(PrintPlugin));
    plugins.register(Box::new(ScriptPlugin));
    plugins
}

fn typecheck(items: &mut [TopLevel], universe: &TypeUniverse) -> Result<(), RunResult> {
    briev_compiler::typechecker::check_program_with_target(items, universe, None, false).map_err(
        |errors| {
            RunResult::new(
                RunStatus::CompileError,
                errors
                    .iter()
                    .map(|error| Diagnostic::error(error.to_string()))
                    .collect(),
            )
        },
    )
}

fn compile_script(items: &mut Vec<TopLevel>, limits: &RunLimits) -> Result<(), RunResult> {
    validate_subset(items, false).map_err(denied_failure)?;
    let mut plugins = build_plugins(limits.max_macro_steps);
    let mut universe = TypeUniverse::new();
    plugins
        .run_ast(briev_compiler::ast::StageKind::Parsed, items, &mut universe)
        .map_err(|error| plugin_failure(&error))?;
    validate_subset(items, true).map_err(denied_failure)?;
    briev_compiler::backend::register_types::register_typedefs(items, &mut universe, 64)
        .map_err(|error| compile_failure(Diagnostic::error(error)))?;
    typecheck(items, &universe)?;
    let edited = plugins
        .run_ast_with_edits(briev_compiler::ast::StageKind::Typed, items, &mut universe)
        .map_err(|error| plugin_failure(&error))?;
    if edited {
        typecheck(items, &universe)?;
    }
    validate_subset(items, true).map_err(denied_failure)
}

fn execute_program(
    items: &[TopLevel],
    limits: &RunLimits,
) -> Result<RunStatus, briev_compiler::errors::RuntimeError> {
    use briev_compiler::errors::RuntimeError;

    let mut interpreter = Interpreter::new();
    interpreter.load_program(items);
    if briev_compiler::interpreter::fuel_remaining() == Some(0) {
        return Err(RuntimeError::FuelExhausted {
            limit: limits.fuel_steps,
        });
    }
    // Initialize module-scope `let` bindings (including the script plugin's
    // `script_done` flag) before invoking the synthesized script node. The
    // reference interpreter's `load_program` seeds constants/inits; top-level
    // mutable storage is normally seeded by the reactor, which this one-shot
    // kernel deliberately does not run.
    for item in items {
        if let TopLevel::Statement(statement) = item {
            if matches!(statement.as_ref(), Statement::Let { .. }) {
                interpreter.exec_stmt(statement)?;
            }
        }
    }
    let Some(entry) = entry_function(items) else {
        return Ok(RunStatus::Completed);
    };
    match interpreter.call_function(&entry, &[]) {
        Ok(_) | Err(RuntimeError::ProgramExit(_)) | Err(RuntimeError::Halt) => {
            Ok(RunStatus::Completed)
        }
        Err(error) => Err(error),
    }
}

fn run_inner(request: &RunRequest, output: &BoundedOutput) -> RunResult {
    let source = match std::str::from_utf8(&request.source) {
        Ok(source) => source,
        Err(error) => {
            return RunResult::new(
                RunStatus::InvalidInput,
                vec![Diagnostic::error(format!(
                    "source is not valid UTF-8 at byte {}",
                    error.valid_up_to()
                ))],
            );
        }
    };
    let mut items = match parse_source(source, request.format) {
        Ok(items) => items,
        Err(result) => return result,
    };
    if let Err(result) = compile_script(&mut items, &request.limits) {
        return result;
    }
    match execute_program(&items, &request.limits) {
        Ok(status) => RunResult::new(status, Vec::new()),
        Err(error) => runtime_failure(error, output),
    }
}

fn plugin_failure(error: &str) -> RunResult {
    if error.contains("instruction budget exceeded") {
        RunResult::new(
            RunStatus::MacroBudgetExhausted,
            vec![Diagnostic::error(error.to_string())],
        )
    } else {
        RunResult::new(
            RunStatus::CompileError,
            vec![Diagnostic::error(error.to_string())],
        )
    }
}

fn runtime_failure(
    error: briev_compiler::errors::RuntimeError,
    output: &BoundedOutput,
) -> RunResult {
    use briev_compiler::errors::RuntimeError;
    let (status, diagnostic) = match &error {
        RuntimeError::Host(host) if host.is_denied() => {
            (RunStatus::Denied, Diagnostic::error(error.to_string()))
        }
        RuntimeError::FuelExhausted { .. } => (
            RunStatus::FuelExhausted,
            Diagnostic::error(error.to_string()),
        ),
        RuntimeError::CallDepthExceeded { .. } => (
            RunStatus::CallDepthExhausted,
            Diagnostic::error(error.to_string()),
        ),
        _ => (
            RunStatus::RuntimeError,
            Diagnostic::error(error.to_string()),
        ),
    };
    let mut result = RunResult::new(status, vec![diagnostic]);
    result.stdout = output.snapshot();
    result
}

fn parse_u32_prefix(text: &str) -> Option<u32> {
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn parse_line_column(tail: &str) -> (Option<u32>, Option<u32>) {
    let mut parts = tail.split([':', ' ', '\n']);
    let line = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0);
    let column = parts
        .next()
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| *value > 0);
    (line, column)
}

fn extract_location(message: &str) -> (Option<u32>, Option<u32>) {
    let mut line = message.split("line ").nth(1).and_then(parse_u32_prefix);
    let (tail_line, column) = message
        .rsplit_once(" at ")
        .map_or((None, None), |(_, tail)| parse_line_column(tail));
    if tail_line.is_some() {
        line = tail_line;
    }
    (line, column)
}

const RAW_MEMORY_INTRINSICS: &[&str] = &[
    "Load#",
    "Store#",
    "VolatileLoad#",
    "VolatileStore#",
    "Copy#",
    "MemMove#",
    "MemCmp#",
    "Fill#",
    "Malloc#",
    "Alloc#",
    "Free#",
    "Realloc#",
    "Ptr#",
    "AtomicLoad#",
    "AtomicStore#",
    "AtomicCas#",
    "AtomicXchg#",
    "AtomicAdd#",
    "AtomicSub#",
    "AtomicOr#",
    "AtomicAnd#",
    "AtomicXor#",
    "AtomicLoadN#",
    "AtomicStoreN#",
    "AtomicAddAt#",
    "AtomicSubAt#",
    "AtomicXchgAt#",
    "AtomicCasAt#",
    "Fence#",
    "SimdAdd#",
    "SimdSub#",
    "SimdMul#",
    "SimdFma#",
    "ShuffleDown#",
    "ShuffleXor#",
    "SubgroupFAdd#",
    "SubgroupFMax#",
    "SubgroupFMin#",
    "SubgroupBallot#",
    "SubgroupBroadcast#",
    "GetGlobalId#",
    "GetGlobalSize#",
    "GetLocalId#",
];

fn validate_subset(items: &[TopLevel], reject_intercepts: bool) -> Result<(), Diagnostic> {
    for item in items {
        validate_top_level(item, reject_intercepts)?;
    }
    Ok(())
}

fn validate_top_level(item: &TopLevel, reject_intercepts: bool) -> Result<(), Diagnostic> {
    match item {
        TopLevel::Definition(definition) => {
            check_expression_subset(item, reject_intercepts)?;
            check_statement_list_subset(&definition.body, reject_intercepts)
        }
        TopLevel::Transaction(transaction) => {
            check_expression_subset(item, reject_intercepts)?;
            check_statement_list_subset(&transaction.body, reject_intercepts)
        }
        TopLevel::Statement(statement) => {
            check_expression_subset(item, reject_intercepts)?;
            check_statement_subset(statement, reject_intercepts)
        }
        TopLevel::Constant(constant) => check_expr_subset(&constant.expr, reject_intercepts),
        TopLevel::Init(init) => {
            if let Some(value) = &init.value {
                check_expr_subset(value, reject_intercepts)?;
            }
            check_statement_list_subset(&init.body, reject_intercepts)
        }
        TopLevel::Export(export) => validate_top_level(&export.inner, reject_intercepts),
        TopLevel::ModuleMetadata(_) => Ok(()),
        TopLevel::Import(_) => Err(Diagnostic::error(
            "imports are not available in the playground kernel — this milestone has no stdlib or module loading",
        )),
        TopLevel::ForeignBinding(_) => Err(Diagnostic::error(
            "foreign bindings are not available in the playground kernel",
        )),
        TopLevel::StageBlock(_) | TopLevel::CompileTimeDefn(_) | TopLevel::CompileTimeTxn(_) => {
            Err(Diagnostic::error(
                "compile-time stage macros are not available in the playground kernel",
            ))
        }
        TopLevel::AsmFn(_) | TopLevel::BadFn(_) | TopLevel::IsrHandler(_) => {
            Err(Diagnostic::error(
                "assembly, bad-ISA and interrupt-handler declarations are not available in the playground kernel",
            ))
        }
        _ => Err(Diagnostic::error(format!(
            "this top-level declaration is outside the playground kernel's script-only subset: {item:?}"
        ))),
    }
}

fn check_expression_subset(item: &TopLevel, reject_intercepts: bool) -> Result<(), Diagnostic> {
    let mut failure = None;
    briev_compiler::ast::visit::walk_toplevel(item, &mut |expression| {
        if failure.is_none() {
            if let Err(diagnostic) = check_expr_subset(expression, reject_intercepts) {
                failure = Some(diagnostic);
            }
        }
    });
    failure.map_or(Ok(()), Err)
}

fn check_expr_subset(expression: &Expr, reject_intercepts: bool) -> Result<(), Diagnostic> {
    if reject_intercepts {
        if let Expr::PluginIntercept { name, .. } = expression {
            return Err(Diagnostic::error(format!(
                "macro '{name}!' is not available in the playground kernel"
            )));
        }
    }
    if let Expr::Call(name, _, _) = expression {
        if RAW_MEMORY_INTRINSICS.contains(&name.as_str()) {
            return Err(Diagnostic::error(format!(
                "raw-memory intrinsic '{name}' is not available in the playground kernel"
            )));
        }
    }
    if let Expr::Spawn { .. } = expression {
        return Err(Diagnostic::error(
            "spawn is not available in the playground kernel",
        ));
    }
    if let Expr::Exists(_) = expression {
        return Err(Diagnostic::error(
            "compile-time existence checks are not available in the playground kernel",
        ));
    }
    Ok(())
}

fn check_statement_list_subset(
    statements: &[Statement],
    reject_intercepts: bool,
) -> Result<(), Diagnostic> {
    for statement in statements {
        check_statement_subset(statement, reject_intercepts)?;
    }
    Ok(())
}

fn check_statement_subset(
    statement: &Statement,
    reject_intercepts: bool,
) -> Result<(), Diagnostic> {
    let mut failure = None;
    briev_compiler::ast::visit::walk_stmts(std::slice::from_ref(statement), &mut |expression| {
        if failure.is_none() {
            if let Err(diagnostic) = check_expr_subset(expression, reject_intercepts) {
                failure = Some(diagnostic);
            }
        }
    });
    if let Some(diagnostic) = failure {
        return Err(diagnostic);
    }
    match statement {
        Statement::InlineAsm { .. } => Err(Diagnostic::error(
            "inline assembly is not available in the playground kernel",
        )),
        Statement::SyncBlock(_) | Statement::Mutex(_) => Err(Diagnostic::error(
            "synchronized/mutex blocks are not available in the playground kernel",
        )),
        Statement::Wait(_) | Statement::Yield => Err(Diagnostic::error(
            "reactive scheduling statements are not available in the playground kernel",
        )),
        Statement::MetadataAssignment(_, _) => Err(Diagnostic::error(
            "metadata assignments are outside the playground kernel subset",
        )),
        Statement::TrgBinding { .. } | Statement::Open(_, _) => Err(Diagnostic::error(
            "hardware/reactor binding statements are outside the playground kernel subset",
        )),
        Statement::InlineDefn(_) => Err(Diagnostic::error(
            "compile-time definitions inside bodies are not available in the playground kernel",
        )),
        Statement::Guarded(_, body) | Statement::Block(body) | Statement::Defer(body) => {
            check_statement_list_subset(body, reject_intercepts)
        }
        Statement::Foreach { body, .. } => check_statement_list_subset(body, reject_intercepts),
        Statement::Match { arms, .. } => {
            for arm in arms {
                check_statement_list_subset(&arm.body, reject_intercepts)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

impl fmt::Display for RunStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_bridge;

#[cfg(test)]
mod tests;
