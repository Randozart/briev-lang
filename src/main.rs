// ── Briev Compiler CLI Entry Point ────────────────────────────────────
// 2026-07-12: Phase 7 — Clean CLI dispatch.
// Flat code: max 2 nesting. No unqualified unwraps.
// 2026-07-14: Add --llvm, --out, --optimize-budget flags to build.

mod compile;
mod deps;
use briev_compiler::test_cache;
mod test_runner;

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};

use briev_compiler::library;
use briev_compiler::target::{BackendKind, TargetConfig, get_extension};
use briev_compiler::vocab;
use compile::BeastFilter;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage(std::io::stderr(), &args[0]);
        return;
    }
    // 2026-11-18 (dogfooding gap G1): `brievc <cmd> --help` used to treat the
    // flag as the input FILE and fail with "cannot read '--help'". A help flag
    // among the subcommand's own arguments prints the usage and exits 0.
    //
    // Only tokens BEFORE a `--` count: everything after it belongs to the
    // compiled program (`brievc run app.bv -- --help` is a request to pass
    // `--help` through, not a request for our usage block). Usage goes to
    // stdout here because an explicit help request is a success; the
    // `args.len() < 2` misuse above keeps writing to stderr.
    if args[2..]
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-h" || a == "--help")
    {
        print_usage(std::io::stdout(), &args[0]);
        return;
    }

    let result = match args[1].as_str() {
        "build" => run_build(&args[2..]),
        "run" => {
            // The GPU build links and runs the generated host runner.
            let mut run_args: Vec<String> = vec!["--run".into()];
            run_args.extend(args[2..].iter().cloned());
            run_build(&run_args)
        }
        "explain" => briev_compiler::graphics::run(&args[2..]),
        "check" => run_check(&args[2..]),
        "mermaid" => run_reactor_view(&args[2..], false),
        "reactor-proof" => run_reactor_view(&args[2..], true),
        "derive" => run_derive(&args[2..]),
        "accept" => run_accept(&args[2..]),
        "library" | "lib" => library::run_library_mode(&args[2..]),
        "export" => run_export(&args[2..]),
        "bindings" => run_bindings(&args[2..]),
        "extension" => run_extension(&args[2..]),
        // 2026-11-16 (S3/G2): render a language adapter's boundary protocols from
        // its descriptor. `--check` refuses a stale file without writing.
        "render" => run_render(&args[2..]),
        "doc" => run_doc(&args[2..]),
        "link" => run_link(&args[2..]),
        "audit" => run_audit_cmd(&args[2..]),
        "memcheck" => run_memcheck_cmd(&args[2..]),
        "ownership" => run_ownership_cmd(&args[2..]),
        "config" => run_config(&args[2..]),
        "targets" => run_targets(),
        "init" => run_init(args.get(2).map(|s| s.as_str())),
        // 2026-10-06 (package/module v0, folio): dependency management.
        "update" => run_update(),
        "add" => run_add(&args[2..]),
        "remove" => run_remove(&args[2..]),
        "bounty" => run_bounty(&args[2..]),
        "bad" => run_bad(&args[2..]),
        "registry" => run_registry(&args[2..]),
        "register" => run_register(&args[2..]),
        // 2026-10-08 (file-based routing, Part 2b): build every page in a
        // folio.toml [web.pages] set + generate the shared nav. Thin
        // orchestration over `run_build` per page — no new codegen.
        "web" => run_web(&args[2..]),
        // 2026-10-08 (stabilise-for-use T3): rebuild the .rbv page set on
        // change (dev loop). Thin orchestration over the per-file build (the
        // Part 1 seam) + the existing watch.rs debouncer — no new codegen.
        "watch" => run_watch(&args[2..]),
        // 2026-10-14 (daily-driver plan Increment 4, docs/plans/
        // 2026-10-12-daily-driver-quick-wins.md): the language server was
        // fully implemented (src/lsp.rs — hover/definition/completion/
        // documentSymbol/workspaceSymbol) but unreachable: the VS Code
        // client launches `<briev> lsp` over stdio and main had no arm.
        // The mode parameter is currently unused by the server loop
        // (run_lsp_server's `_mode`), so the arm takes the default.
        // 2026-10-14 (tier2 phase 3): the Briev-level test runner — each
        // *.bv is a program whose exit code (and optional .golden stdout)
        // is the assertion. See test_runner::run_test_mode.
        "test" => test_runner::run_test_mode(&args[2..]),
        "lsp" => {
            briev_compiler::lsp::run_lsp_server(briev_compiler::errors::ErrorMode::Verbose);
            Ok(())
        }
        "vocab" => run_vocab(&args[2..]),
        "grammar" => run_grammar(&args[2..]),
        "fmt" => run_fmt(&args[2..]),
        "install-deps" => deps::install_all(),
        "install-highlighter" => run_install_highlighter(&args[2..]),
        "freshness" => run_freshness_check(),
        "help" | "--help" | "-h" => {
            print_usage(std::io::stdout(), &args[0]);
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("brievc {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        _ => route_by_extension(&args),
    };

    if let Err(e) = result {
        eprintln!("error: {}", e);
        std::process::exit(1);
    }
}

fn run_targets() -> Result<(), String> {
    let config = TargetConfig::load();
    println!("EXTENSION\tBACKEND\tTRIPLE\tPLUGINS");
    for (ext, entry) in config.extension_entries() {
        let backend = entry.backend.as_deref().unwrap_or("(unset)");
        let triple = entry.target_triple.as_deref().unwrap_or(match backend {
            "llvm" => "x86_64-unknown-linux-gnu",
            "webstack" => "wasm32-unknown-wasi",
            "bad" => "(host)",
            _ => "(profile default)",
        });
        let plugins = entry
            .plugins
            .as_ref()
            .map(|p| p.join(","))
            .unwrap_or_else(|| "(default)".to_string());
        println!("{ext}\t{backend}\t{triple}\t{plugins}");
    }
    Ok(())
}

fn print_bad_usage(mut out: impl std::io::Write, name: &str) {
    let _ = writeln!(
        out,
        "  {} bad <file.bad> [--target <triple>] [--scratch=auto|none|reserved] [--reserve=rN[,rM]]",
        name
    );
    let _ = writeln!(
        out,
        "  {} bad --portability [--target <triple>] [--format markdown|json]",
        name
    );
}

fn print_usage(mut out: impl std::io::Write, program: &str) {
    let name = Path::new(program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("briev-compiler");
    writeln!(out, "Briev Compiler").ok();
    writeln!(out, "Usage:").ok();
    writeln!(
        out,
        "  {name} build <file.abv> --target webgl2 --entry NAME [bindings] [--out DIR]"
    )
    .ok();
    writeln!(out, "  {name} build|check <file.rbv> [--vertex a,b] [--instance c] [--draw d]  Bind imported draws").ok();
    writeln!(out, "  {name} explain graphics <file.abv> --entry NAME [--vertex a,b] [--instance c] [--draw d] [--target logical|webgl2]").ok();
    writeln!(
        out,
        "  {} build <file.bv>                 Compile a Briev source file",
        name
    );
    writeln!(
        out,
        "  {} lsp                             Run the language server (stdio; VS Code extension)",
        name
    );
    writeln!(
        out,
        "  {} test <file|dir>                 Run *.bv tests (exit 0 passes; <name>.golden pins stdout)",
        name
    );
    print_bad_usage(&mut out, name);
    let _ = writeln!(
        out,
        "                                       Print the compiler-backed .bad Portability Ledger"
    );
    writeln!(
        out,
        "  {} build <file.bv> --llvm           Emit LLVM IR only, no binary",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --config-dir <d>  Set config directory",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --out <dir>      Set output directory",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --backend <name> Select backend: llvm, circt, webstack, gpu, spirv, vulkan, ptx",
        name
    );
    writeln!(
        out,
        "  {} build <file.rbv> --split          Emit separate web assets (default: one bundled HTML)",
        name
    );
    writeln!(
        out,
        "  {} web <dir> [--split]               Build [web.pages] (and publish when [web.publish] is set)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --emit-beast [stage]  Emit AST (.beast) / IR (.ir) snapshots",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --emit-hir             Emit canonical HIR at Typed/Provenanced",
        name
    );
    let _ = writeln!(
        out,
        "  {} reactor-proof <file.bv>         Report reactor flow evidence",
        name
    );
    let _ = writeln!(
        out,
        "  {} mermaid <file.bv>               Print a Mermaid reactor graph",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --no-std          Disable prelude (all prelude-family plugins)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --keep-all-defns  Emit every defn (diagnostic: liveness A/B)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --verify-bodies  Prove each txn/defn body satisfies its own [pre][post]",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --stdlib-path <p>   Set stdlib search path",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --disable-plugin <name>  Disable a system plugin by name",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --enable-plugin <name>   Enable only specific plugins",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --macro-budget <n>       Set instruction limit for macros (0 = unlimited)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --allow-read             Allow macros to read files",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --allow-write            Allow macros to write files",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --allow-run              Allow macros to execute shell commands",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --allow-sys-query        Allow macros to query host hardware",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --allow-net              Allow macros network access",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --dump-vfs               Print virtual filesystem contents after build",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --dump-traces            Print macro expansion traces after build",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --diff                   Show macro changes (dry-run, no output)",
        name
    );
    writeln!(
        out,
        "  {} targets                            List extension→target support rows",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --target <name>           Build for a specific target profile from folio.toml",
        name
    );
    let _ = writeln!(
        out,
        "  {} build <file.bv> --explain=reclaim        Report ownership decisions on stderr",
        name
    );
    let _ = writeln!(
        out,
        "  {} build <file.bv> --explain=thread         Report worker placement and guard sampling on stderr",
        name
    );
    let _ = writeln!(
        out,
        "  {} run <file.bv> --trace-reactor             Trace every reactor node per tick on stderr",
        name
    );
    let _ = writeln!(
        out,
        "  {} run <file.bv> --reactor-stall-ms=N        Dump reactor state after N ms without a fire",
        name
    );
    let _ = writeln!(
        out,
        "  {} run <file.bv> --reactor-stall-abort       Exit nonzero after a stall dump (needs --reactor-stall-ms)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --accel-cpu-fallback <n>  Min work items for GPU dispatch; below n runs the CPU loop",
        name
    );
    let _ = writeln!(
        out,
        "  {} build <file.abv> --explain=accel         Report GPU kernel eligibility on stderr",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --sysquery <key=value>    Override a SysQuery$ result (repeatable, highest priority)",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --sysquery-file <path>    Load SysQuery$ overrides from a key=value file",
        name
    );
    writeln!(
        out,
        "  {} build <file.bv> --update-lockfile        Regenerate macro-lock.toml from plugin files",
        name
    );
    writeln!(
        out,
        "  {} audit [file.bv]                Scan for $ intrinsic usage and capability requirements",
        name
    );
    writeln!(
        out,
        "  {} check <file.bv>               Type-check only",
        name
    );
    writeln!(
        out,
        "  {} check --validate <file.bv>    Type-check + validate emitted IR (no link)",
        name
    );
    writeln!(
        out,
        "  {} derive <file.bv>              Synthesize derivation blocks",
        name
    );
    writeln!(
        out,
        "  {} derive --stochastic <file.bv> Synthesize + MCMC superoptimize (writes .opt.bv)",
        name
    );
    writeln!(
        out,
        "  {} accept <file.bv>              Fold synthesized bodies into source",
        name
    );
    writeln!(
        out,
        "  {} library <file.bv>             Compile to .a library",
        name
    );
    writeln!(
        out,
        "  {} export <file.bv> <lang> [--out <dir>]  Generate a GLUE bridge for <lang>",
        name
    );
    writeln!(
        out,
        "  {} doc <file.bv>                  Generate HTML documentation from doc comments",
        name
    );
    writeln!(
        out,
        "  {} link <library.so/a/o>         Analyze a foreign library for frgn declarations",
        name
    );
    let _ = writeln!(
        out,
        "  {} link <program_runner.c>       Build a generated GPU runner executable",
        name
    );
    writeln!(
        out,
        "  {} config list                   List available config profiles",
        name
    );
    writeln!(
        out,
        "  {} config show                   Show active config profile",
        name
    );
    writeln!(
        out,
        "  {} config set <name>             Switch to a config profile",
        name
    );
    writeln!(
        out,
        "  {} config init <name>            Create a new config profile",
        name
    );
    writeln!(
        out,
        "  {} bounty <file.bv>              Package a .bounty for install-time compilation",
        name
    );
    writeln!(
        out,
        "  {} init <name>                   Create a new project",
        name
    );
    writeln!(
        out,
        "  {} install-deps                 Download optional deps (z3, dwarfdump)",
        name
    );
    writeln!(
        out,
        "  {} install-highlighter [--vsix-only]  Build & install the syntax highlighter .vsix for VS Code / VSCodium",
        name
    );
    writeln!(
        out,
        "  {} vocab [path]                 Emit the canonical language vocabulary manifest (default: stdout)",
        name
    );
    writeln!(
        out,
        "  {} grammar <path>               Regenerate the TextMate grammar keyword/type patterns from the vocab",
        name
    );
    writeln!(
        out,
        "  {} fmt <file> [--stdout|--check]  Format a source file canonically (round-trip safe)",
        name
    );
    writeln!(
        out,
        "  {} freshness                     Check the brievc binary is newer than src/ + config/ (stale-binary guard)",
        name
    );
    writeln!(
        out,
        "  {} help                          Show this help",
        name
    );
}

/// 2026-08-05 (Phase 1): emit the canonical language vocabulary manifest for
/// tooling (LSP/highlighter generation, CI parity checks). `brievc vocab`
/// prints TOML to stdout; `brievc vocab <path>` writes the file.
fn run_vocab(args: &[String]) -> Result<(), String> {
    let vocab = vocab::LanguageVocab::canonical();
    let text = vocab::serialize_vocab(&vocab).map_err(|e| e.to_string())?;
    match args.first() {
        Some(path) => {
            std::fs::write(path, text).map_err(|e| format!("failed to write vocab: {}", e))
        }
        None => {
            print!("{}", text);
            Ok(())
        }
    }
}

/// 2026-08-05 (Phase 1): regenerate the TextMate grammar's keyword/type
/// patterns from the canonical vocab so the highlighter cannot drift.
/// `brievc grammar <path-to-briev.tmLanguage.json>`.
fn run_grammar(args: &[String]) -> Result<(), String> {
    let path = args
        .first()
        .ok_or("usage: brievc grammar <path/to/briev.tmLanguage.json>")?;
    vocab::regenerate_highlighter_grammar(std::path::Path::new(path))
}

/// 2026-08-05 (Phase 2): canonical formatting. `brievc fmt <file>` parses,
/// formats with the canonical formatter, and writes the file back.
/// `--stdout` prints instead of writing; `--check` verifies idempotence.
fn run_fmt(args: &[String]) -> Result<(), String> {
    let mut stdout = false;
    let mut check = false;
    let mut file: Option<&str> = None;
    for arg in args {
        match arg.as_str() {
            "--stdout" => stdout = true,
            "--check" => check = true,
            other => file = Some(other),
        }
    }
    let file = file.ok_or("usage: brievc fmt <file.bv> [--stdout|--check]")?;
    let source =
        std::fs::read_to_string(file).map_err(|e| format!("cannot read '{}': {}", file, e))?;
    let tokens =
        briev_compiler::lexer::tokenize(&source).map_err(|e| format!("lex failed: {}", e))?;
    let mut parser = briev_compiler::parser::Parser::new(tokens, &source);
    let items = parser
        .parse_program()
        .map_err(|e| format!("parse failed: {}", e))?;
    let formatted = briev_compiler::formatter::format_program_with_comments(&items, &source)
        .map_err(|e| format!("format failed: {}", e))?;

    if check {
        // Round-trip: reformat the formatted output and require a fixed point.
        let tokens2 = briev_compiler::lexer::tokenize(&formatted)
            .map_err(|e| format!("re-lex failed: {}", e))?;
        let mut parser2 = briev_compiler::parser::Parser::new(tokens2, &formatted);
        let items2 = parser2
            .parse_program()
            .map_err(|e| format!("re-parse of formatted output failed: {}", e))?;
        let reformatted =
            briev_compiler::formatter::format_program_with_comments(&items2, &formatted)
                .map_err(|e| format!("re-format failed: {}", e))?;
        if formatted != reformatted {
            return Err(format!(
                "formatting is not idempotent for '{}'\n--- first pass:\n{}\n--- second pass:\n{}",
                file, formatted, reformatted
            ));
        }
        if formatted != source && formatted != format!("{}\n", source.trim_end()) {
            return Err(format!("'{}' is not canonically formatted", file));
        }
        return Ok(());
    }

    if stdout {
        print!("{}", formatted);
    } else {
        std::fs::write(file, formatted).map_err(|e| format!("cannot write '{}': {}", file, e))?;
    }
    Ok(())
}

fn resolve_build_backend(
    backend_override: Option<&str>,
    file_path: &str,
    config_dir: Option<&str>,
) -> Result<(BackendKind, bool), String> {
    let vulkan_only = backend_override == Some("vulkan");
    if vulkan_only && get_extension(file_path) != ".abv" {
        return Err("--backend vulkan requires an .abv reactor".into());
    }
    // Resolve backend: CLI override or extension lookup
    let backend = match backend_override {
        Some(_) if vulkan_only => BackendKind::Spirv,
        Some(name) => TargetConfig::resolve(name)?,
        None => {
            let ext = get_extension(file_path);
            let config = load_target_config(config_dir);
            match config.lookup(&ext) {
                // 2026-07-31: backend is Option now (target-tuning tables in the
                // same file omit it); extension entries always set it, so a
                // missing backend falls back to the LLVM default.
                Some(entry) => TargetConfig::resolve(entry.backend.as_deref().unwrap_or("llvm"))?,
                None => BackendKind::Llvm,
            }
        }
    };

    Ok((backend, vulkan_only))
}

fn draw_rate(args: &[String], index: usize, rates: &mut Vec<String>) -> Result<bool, String> {
    let flag = &args[index];
    if !matches!(flag.as_str(), "--vertex" | "--instance" | "--draw") {
        return Ok(false);
    }
    let value = args
        .get(index + 1)
        .filter(|v| !v.starts_with('-'))
        .ok_or_else(|| format!("{flag} requires an input list"))?;
    rates.extend([flag.clone(), value.clone()]);
    Ok(true)
}

fn parse_draw_or_input(
    args: &[String],
    index: usize,
    rates: &mut Vec<String>,
    file: &mut Option<String>,
) -> Result<usize, String> {
    if draw_rate(args, index, rates)? {
        return Ok(2);
    }
    let arg = &args[index];
    if arg.starts_with('-') {
        return Err(format!("unknown flag: {arg}"));
    }
    if file.is_some() {
        return Err(format!("unexpected positional argument: '{arg}'"));
    }
    *file = Some(arg.clone());
    Ok(1)
}

/// Parse `build` subcommand arguments into a `BuildOptions`.
///
/// Accepts:
///   <file.bv>               (positional, required)
///   --llvm                  emit IR only, no binary
///   --out <dir>             output directory
///   --optimize-budget <N>   simulation budget (default 256)
///   --backend <name>        select backend (llvm, circt, webstack, gpu)
///   --emit-beast [stage]     emit AST (.beast) and IR (.ir) stage snapshots
///   --emit-hir               emit canonical HIR at Typed and Provenanced
fn parse_build_args(args: &[String]) -> Result<compile::BuildOptions, String> {
    let mut file_path: Option<String> = None;
    let mut emit_ir_only = false;
    let mut config_dir: Option<String> = None;
    let mut out_dir: Option<String> = None;
    let mut optimize_budget = 256u64;
    let mut shared = false;
    let mut library_mode = false;
    let mut keep_all_defns = false;
    let mut emit_beast = Vec::new();
    let mut emit_hir = false;
    let mut backend_override: Option<String> = None;
    let mut no_stdlib = false;
    let mut run_flag = false;
    // 2026-10-06 (web bundling): --split emits separate web assets instead of
    // the default single self-contained HTML bundle.
    let mut split_flag = false;
    let mut draw_rates = vec![];
    let mut stdlib_path: Option<String> = None;
    let mut disable_plugins = Vec::new();
    let mut enable_plugins = Vec::new();
    let mut trg_unresolved_action = compile::TrgUnresolvedAction::Warn;
    let mut explain_causality = false;
    let mut explain_thread = false;
    let mut explain_reclaim = false;
    let mut explain_accel = false;
    let mut allow_read = false;
    let mut allow_write = false;
    let mut allow_run = false;
    let mut allow_sys_query = false;
    let mut allow_net = false;
    let mut macro_budget = 0u64;
    let mut dump_vfs = false;
    let mut update_lockfile = false;
    let mut dump_traces = false;
    let mut diff_mode = false;
    let mut target_name: Option<String> = None;
    let mut all_targets = false;
    let mut sysquery_pairs: Vec<(String, String)> = Vec::new();
    let mut sysquery_files: Vec<String> = Vec::new();
    let mut int_bits = 64u64;
    let mut accel_cpu_fallback: Option<u64> = None;
    let mut deny_accel_cpu_fallback = false;
    let mut verify_ir = true;
    // 2026-11-08 (attr plan): GPU offload policy is a compiler mode.
    let mut accel_mode: Option<briev_compiler::analysis::accel::AccelMode> = None;
    let mut triple_override: Option<String> = None;
    let mut linker_script_override: Option<String> = None;
    let mut raw_bin = false;
    let mut no_link = false;
    let mut verify_bodies = false;
    let mut verify_report: Option<String> = None;
    // 2026-11-15 (issue #9): conservative compile profile (--safe).
    let mut safe_mode = false;
    // 2026-11-18 (W1-B): explicit -march=<cpu> override for the link step.
    let mut march_override: Option<String> = None;
    // #278: compile-time reactor trace/stall instrumentation (native only).
    let mut trace_reactor = false;
    let mut reactor_stall_ms: Option<u64> = None;
    let mut reactor_stall_abort = false;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--llvm" {
            emit_ir_only = true;
            i += 1;
        } else if arg == "--config-dir" {
            let val = args
                .get(i + 1)
                .ok_or("--config-dir requires a directory argument")?;
            config_dir = Some(val.clone());
            i += 2;
        } else if arg == "--shared" {
            shared = true;
            i += 1;
        } else if arg == "--library" {
            library_mode = true;
            i += 1;
        } else if arg == "--keep-all-defns" {
            // 2026-09-13 (defn-liveness emission): diagnostic override.
            keep_all_defns = true;
            i += 1;
        } else if arg == "--verify-bodies" {
            // 2026-11-11 (verify-bodies plan): prove each txn/defn BODY
            // satisfies its own [pre][post] via the symbolic+Z3 prover.
            verify_bodies = true;
            i += 1;
        } else if arg == "--verify-report" {
            // 2026-11-12 (standalone roadmap C1): machine-readable verdicts.
            // Tooling must not parse the human diagnostics, whose wording is
            // not a contract. Asking for a report implies asking for the gate.
            let val = args
                .get(i + 1)
                .ok_or("--verify-report requires a path argument")?;
            verify_report = Some(val.clone());
            verify_bodies = true;
            i += 2;
        } else if arg == "--out" {
            let val = args
                .get(i + 1)
                .ok_or("--out requires a directory argument")?;
            out_dir = Some(val.clone());
            i += 2;
        } else if arg == "--optimize-budget" {
            let val = args
                .get(i + 1)
                .ok_or("--optimize-budget requires a number argument")?;
            optimize_budget = val
                .parse()
                .map_err(|_| format!("invalid --optimize-budget value: '{}'", val))?;
            i += 2;
        } else if arg == "--emit-beast" {
            // --emit-beast [stage][.position] like "parse", "parse.before", "parse.after"
            let next = args.get(i + 1);
            let stage_str = next.filter(|s| !s.starts_with('-')).map(|s| s.as_str());
            let all_stages = vec![
                "parse",
                "resolve",
                "type-check",
                "normalize",
                "verify",
                "alloc",
                "provenance",
                "codegen",
                "optimize",
            ];
            match stage_str {
                Some("all") | None => {
                    for s in all_stages {
                        let filter: BeastFilter = s.parse().map_err(|e: String| e)?;
                        emit_beast.push(filter);
                    }
                }
                Some(s) => {
                    let filter: BeastFilter = s.parse().map_err(|e: String| e)?;
                    emit_beast.push(filter);
                }
            }
            i += if stage_str.is_some() { 2 } else { 1 };
        } else if arg == "--emit-hir" {
            emit_hir = true;
            i += 1;
        } else if arg == "--backend" {
            let name = args.get(i + 1).ok_or(
                "--backend requires a name argument (llvm, circt, webstack, gpu, spirv, vulkan, ptx, vm)",
            )?;
            backend_override = Some(name.clone());
            i += 2;
        } else if arg == "--no-std" {
            no_stdlib = true;
            i += 1;
        } else if arg == "--run" {
            run_flag = true;
            i += 1;
        } else if arg == "--split" {
            split_flag = true;
            i += 1;
        } else if arg == "--stdlib-path" {
            let val = args
                .get(i + 1)
                .ok_or("--stdlib-path requires a path argument")?;
            stdlib_path = Some(val.clone());
            i += 2;
        // 2026-07-25: Target Int protocol width. WASM uses 32 to emit
        // i32 instead of i64, eliminating BigInt overhead in JavaScript.
        } else if arg == "--int-bits" {
            let val = args
                .get(i + 1)
                .ok_or("--int-bits requires a number argument (8, 16, 32, or 64)")?;
            int_bits = val
                .parse()
                .map_err(|_| format!("invalid --int-bits value: '{}'", val))?;
            if int_bits != 8 && int_bits != 16 && int_bits != 32 && int_bits != 64 {
                return Err(format!(
                    "--int-bits must be 8, 16, 32, or 64, got: {}",
                    int_bits
                ));
            }
            i += 2;
        } else if arg == "--accel" || arg.starts_with("--accel=") {
            // Both spellings: `--accel force` and `--accel=force` (SPEC §9.7).
            let (val, consumed) = if let Some(v) = arg.strip_prefix("--accel=") {
                (v.to_string(), 1)
            } else {
                (
                    args.get(i + 1)
                        .ok_or(
                            "--accel requires a mode: keyword-only | try-all | force | try-all-force",
                        )?
                        .clone(),
                    2,
                )
            };
            accel_mode = Some(match val.as_str() {
                "keyword-only" | "try_keyword" => {
                    briev_compiler::analysis::accel::AccelMode::TryKeyword
                }
                "try-all" | "try_all" => briev_compiler::analysis::accel::AccelMode::TryAll,
                "force" => briev_compiler::analysis::accel::AccelMode::Force,
                "try-all-force" | "try_all_force" => {
                    briev_compiler::analysis::accel::AccelMode::TryAllForce
                }
                _ => {
                    return Err(format!(
                        "invalid --accel value: '{}' (keyword-only | try-all | force | try-all-force)",
                        val
                    ));
                }
            });
            i += consumed;
        } else if arg == "--no-verify-ir" {
            verify_ir = false;
            i += 1;
        } else if arg == "--deny-accel-cpu-fallback" {
            deny_accel_cpu_fallback = true;
            i += 1;
        } else if arg == "--accel-cpu-fallback" {
            let val = args.get(i + 1).ok_or(
                "--accel-cpu-fallback requires a number argument (min work items for GPU)",
            )?;
            accel_cpu_fallback = Some(
                val.parse()
                    .map_err(|_| format!("invalid --accel-cpu-fallback value: '{}'", val))?,
            );
            i += 2;
        } else if arg == "--disable-plugin" {
            let name = args
                .get(i + 1)
                .ok_or("--disable-plugin requires a plugin name argument")?;
            disable_plugins.push(name.clone());
            i += 2;
        } else if arg == "--enable-plugin" {
            let name = args
                .get(i + 1)
                .ok_or("--enable-plugin requires a plugin name argument")?;
            enable_plugins.push(name.clone());
            i += 2;
        } else if arg == "--allow-read" {
            allow_read = true;
            i += 1;
        } else if arg == "--allow-write" {
            allow_write = true;
            i += 1;
        } else if arg == "--allow-run" {
            allow_run = true;
            i += 1;
        } else if arg == "--allow-sys-query" {
            allow_sys_query = true;
            i += 1;
        } else if arg == "--allow-net" {
            allow_net = true;
            i += 1;
        } else if arg == "--dump-vfs" {
            dump_vfs = true;
            i += 1;
        } else if arg == "--update-lockfile" {
            update_lockfile = true;
            i += 1;
        } else if arg == "--dump-traces" {
            dump_traces = true;
            i += 1;
        } else if arg == "--diff" {
            diff_mode = true;
            i += 1;
        } else if arg == "--target" {
            let val = args
                .get(i + 1)
                .ok_or("--target requires a target name argument")?;
            target_name = Some(val.clone());
            i += 2;
        } else if arg == "--all-targets" {
            // 2026-09-22 (universal completion): build every target profile
            // in folio.toml in one invocation — the universal bootstrapper
            // produces all binaries from one source.
            all_targets = true;
            i += 1;
        } else if arg == "--triple" {
            let val = args
                .get(i + 1)
                .ok_or("--triple requires a triple argument (e.g., riscv64-unknown-none)")?;
            triple_override = Some(val.clone());
            i += 2;
        } else if arg == "--raw-bin" {
            raw_bin = true;
            i += 1;
        } else if arg == "--no-link" {
            // 2026-09-22 (universal-bootstrapper plan): with --raw-bin,
            // skip the link and objcopy the flat image from the object
            // directly (an MBR-style .code16/.org 510 body cannot link).
            no_link = true;
            i += 1;
        } else if arg == "--safe" {
            // 2026-11-15 (issue #9): conservative compile profile — -O0,
            // no -flto, no -ffast-math, -march=generic. For triaging
            // large-IR instability and reproducing backend bugs without
            // optimizer interference.
            safe_mode = true;
            i += 1;
        } else if arg == "--march" || arg.starts_with("--march=") {
            // 2026-11-18 (W1-B): explicit -march=<cpu> for the link step.
            // Both spellings: `--march native` and `--march=native` (mirrors
            // --accel). Overrides the per-target march in config/targets.dbvl.
            // Available for local development (--march=native) but never the
            // default.
            let (val, consumed) = if let Some(v) = arg.strip_prefix("--march=") {
                (v.to_string(), 1)
            } else {
                (
                    args.get(i + 1)
                        .ok_or("--march requires a CPU name (e.g. --march=native)")?
                        .clone(),
                    2,
                )
            };
            march_override = Some(val);
            i += consumed;
        } else if arg == "--linker-script" {
            let val = args
                .get(i + 1)
                .ok_or("--linker-script requires a path argument")?;
            linker_script_override = Some(val.clone());
            i += 2;
        } else if arg == "--sysquery" {
            let val = args
                .get(i + 1)
                .ok_or("--sysquery requires a key=value argument")?;
            let parts: Vec<&str> = val.splitn(2, '=').collect();
            if parts.len() != 2 {
                return Err(format!("--sysquery: expected key=value, got '{}'", val));
            }
            sysquery_pairs.push((parts[0].to_string(), parts[1].to_string()));
            i += 2;
        } else if arg == "--sysquery-file" {
            let val = args
                .get(i + 1)
                .ok_or("--sysquery-file requires a file path argument")?;
            sysquery_files.push(val.clone());
            i += 2;
        } else if arg == "--macro-budget" {
            let val = args
                .get(i + 1)
                .ok_or("--macro-budget requires a number argument")?;
            macro_budget = val
                .parse()
                .map_err(|_| format!("invalid --macro-budget value: '{}'", val))?;
            i += 2;
        } else if arg == "--warn-unresolved-trg" {
            trg_unresolved_action = compile::TrgUnresolvedAction::Warn;
            i += 1;
        } else if arg == "--error-unresolved-trg" {
            trg_unresolved_action = compile::TrgUnresolvedAction::Error;
            i += 1;
        } else if arg == "--explain-causality" {
            explain_causality = true;
            i += 1;
        } else if arg == "--explain=reclaim" {
            explain_reclaim = true;
            i += 1;
        } else if arg == "--explain=thread" {
            explain_thread = true;
            i += 1;
        } else if arg == "--explain=accel" {
            explain_accel = true;
            i += 1;
        } else if arg == "--trace-reactor" {
            trace_reactor = true;
            i += 1;
        } else if arg == "--reactor-stall-abort" {
            reactor_stall_abort = true;
            i += 1;
        } else if arg == "--reactor-stall-ms" || arg.starts_with("--reactor-stall-ms=") {
            let (raw, consumed) = if let Some(value) = arg.strip_prefix("--reactor-stall-ms=") {
                (value.to_string(), 1)
            } else {
                (
                    args.get(i + 1)
                        .ok_or("--reactor-stall-ms requires a positive millisecond value")?
                        .clone(),
                    2,
                )
            };
            let ms: u64 = raw
                .parse()
                .map_err(|_| format!("invalid --reactor-stall-ms value: '{}'", raw))?;
            if ms == 0 {
                return Err(
                    "--reactor-stall-ms must be a positive whole number of milliseconds".into(),
                );
            }
            reactor_stall_ms = Some(ms);
            i += consumed;
        } else {
            i += parse_draw_or_input(args, i, &mut draw_rates, &mut file_path)?;
        }
    }

    let file_path = file_path.ok_or("missing file argument")?;

    let (backend, vulkan_only) = resolve_build_backend(
        backend_override.as_deref(),
        &file_path,
        config_dir.as_deref(),
    )?;
    if reactor_stall_abort && reactor_stall_ms.is_none() {
        return Err("--reactor-stall-abort requires --reactor-stall-ms=N".into());
    }
    if (trace_reactor || reactor_stall_ms.is_some())
        && !matches!(backend, BackendKind::Llvm | BackendKind::Gpu)
    {
        return Err(
            "--trace-reactor and --reactor-stall-ms require the native LLVM backend".into(),
        );
    }
    if (trace_reactor || reactor_stall_ms.is_some()) && (shared || library_mode) {
        return Err(
            "reactor tracing/stall diagnostics are only supported for executable builds".into(),
        );
    }

    Ok(compile::BuildOptions {
        run: run_flag,
        config_dir,
        file_path,
        emit_ir_only,
        validate_ir: false,
        verify_ir,
        out_dir,
        optimize_budget,
        emit_beast_stages: emit_beast,
        emit_hir,
        backend,
        vulkan_only,
        no_stdlib,
        stdlib_path,
        disable_plugins,
        enable_plugins,
        trg_unresolved_action,
        explain_causality,
        explain_thread,
        explain_reclaim,
        explain_accel,
        extra_objects: vec![],
        shared,
        library_mode,
        keep_all_defns,
        glue_config: None,
        stack_threshold: 4096,
        int_bits,
        allow_read,
        allow_write,
        allow_run,
        allow_sys_query,
        allow_net,
        macro_budget,
        dump_vfs,
        update_lockfile,
        dump_traces,
        diff_mode,
        sysquery_overrides: HashMap::new(),
        target: target_name,
        all_targets,
        sysquery_pairs,
        sysquery_files,
        style_css: None,
        view_html: None,
        view_bindings: vec![],
        ssr: false,
        dev: false,
        split: split_flag,
        draw_rates,
        accel_cpu_fallback,
        accel_mode,
        deny_accel_cpu_fallback,
        isr_mechanism: None,
        triple_override,
        linker_script_override,
        entry_override: None,
        raw_bin,
        no_link,
        web_page_key: None,
        verify_bodies,
        verify_report,
        safe_mode,
        march_override,
        reactor_trace: trace_reactor,
        reactor_stall_ms,
        reactor_stall_abort,
    })
}

/// The subcommand-less route: the file extension picks the dialect
/// pipeline (2026-10-08 — extracted so `main`'s dispatch stays flat).
fn route_by_extension(args: &[String]) -> Result<(), String> {
    let file = &args[1];
    if file.ends_with(".bv") || file.ends_with(".rbv") || file.ends_with(".abv") {
        return run_build(&args[1..]);
    }
    if file.ends_with(".bad") {
        return run_bad(&args[1..]);
    }
    eprintln!("unknown command: {}", args[1]);
    print_usage(std::io::stderr(), &args[0]);
    Ok(())
}

/// `brievc bad <file.bad> [--target <triple>] [--emit-asm]` — compile a
/// .bad (Briev Assembly Dialect) program: lower through the config
/// registries, emit target assembly, assemble to an object, and link a
/// freestanding executable. `--emit-asm` stops at the .s file.
///
/// 2026-09-21 (bad-dialect plan): .bad is a separate dialect — it never
/// enters the .bv pipeline.
/// CLI options for `brievc bad` — parsed once, consumed by the pipeline.
struct BadCli {
    file_path: String,
    triple: String,
    emit_asm: bool,
    with_libc: bool,
    trace: bool,
    run: bool,
    raw: bool,
    raw_bin: bool,
    no_link: bool,
    linker_script: Option<String>,
    warn_unused: bool,
    scratch: Option<String>,
    reserve: Option<String>,
}

fn parse_bad_cli(args: &[String]) -> Result<BadCli, String> {
    parse_dialect_cli(args, "bad", ".bad")
}

fn parse_dialect_cli(args: &[String], dialect: &str, ext: &str) -> Result<BadCli, String> {
    let file_path = args.first().ok_or_else(|| {
        format!(
            "usage: {dialect} <file{ext}> [--target <triple>] [--emit-asm] [--with-libc] \
             [--raw-bin] [--run]"
        )
    })?;
    if !file_path.ends_with(ext) {
        return Err(format!(
            "{dialect}: `{file_path}` is not a {ext} file - the dialect compiles {ext} sources only"
        ));
    }
    let mut cli = BadCli {
        file_path: file_path.clone(),
        triple: "x86_64-unknown-linux-gnu".to_string(),
        emit_asm: false,
        with_libc: false,
        trace: false,
        run: false,
        raw: false,
        raw_bin: false,
        no_link: false,
        linker_script: None,
        warn_unused: false,
        scratch: None,
        reserve: None,
    };
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--target" => {
                i += 1;
                cli.triple = args
                    .get(i)
                    .cloned()
                    .ok_or_else(|| format!("{dialect}: --target needs a triple"))?;
            }
            "--emit-asm" => cli.emit_asm = true,
            "--with-libc" => cli.with_libc = true,
            "--trace-lowering" => cli.trace = true,
            "--run" => cli.run = true,
            "--raw" => cli.raw = true,
            // 2026-10-20: warn when a symbolic value is defined but never
            // read (a probable typo like `vga` vs `vgaa`).
            flag if dialect == "bad" && flag.starts_with("--scratch=") => {
                if cli
                    .scratch
                    .replace(flag["--scratch=".len()..].to_string())
                    .is_some()
                {
                    return Err("duplicate --scratch option".into());
                }
            }
            flag if dialect == "bad" && flag.starts_with("--reserve=") => {
                if cli
                    .reserve
                    .replace(flag["--reserve=".len()..].to_string())
                    .is_some()
                {
                    return Err("duplicate --reserve option".into());
                }
            }
            "--warn-unused-values" => cli.warn_unused = true,
            // 2026-09-22: extract the flat loadable image (boot sector /
            // firmware blob) from the linked ELF via objcopy -O binary.
            "--raw-bin" => cli.raw_bin = true,
            // 2026-09-22: with --raw-bin, skip the link (flat boot sectors
            // with 16-bit relocs cannot link); objcopy the object directly.
            "--no-link" => cli.no_link = true,
            "--linker-script" => {
                i += 1;
                cli.linker_script = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| format!("{dialect}: --linker-script needs a path"))?,
                );
            }
            other => return Err(format!("{dialect}: unknown option `{other}`")),
        }
        i += 1;
    }
    Ok(cli)
}

/// Preferred linker: the cross_ld row. For thumb/arm bare-metal (no
/// arm-none-eabi-ld installed), ld.lld links the object directly.
fn pick_ld_bin(
    family: &str,
    regs: &briev_compiler::backend::bad::registry::BadRegisters,
) -> String {
    let responsive = |bin: &str| {
        std::process::Command::new(bin)
            .arg("--version")
            .output()
            .ok()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    let ld_row = regs.cross_ld(family).unwrap_or("ld").to_string();
    if responsive(&ld_row) {
        return ld_row;
    }
    if (family.starts_with("thumb") || family.starts_with("arm")) && responsive("ld.lld") {
        return "ld.lld".to_string();
    }
    ld_row
}

/// Link the assembled object into an ELF — one path for both the
/// --raw-bin pre-link and the ordinary output (the two branches were
/// duplicated verbatim before 2026-09-22's split refactor). The linker
/// bin comes from `pick_ld_bin` inside so the signature stays within
/// the five-param analysis bound.
fn link_bad(
    o_path: &std::path::Path,
    bin_path: &std::path::Path,
    family: &str,
    with_libc: bool,
    linker_script: Option<&std::path::Path>,
    regs: &briev_compiler::backend::bad::registry::BadRegisters,
) -> Result<(), String> {
    let ld_bin = pick_ld_bin(family, regs);
    let mut link = std::process::Command::new(&ld_bin);
    for flag in regs.cross_ld_flags(family) {
        link.arg(flag);
    }
    if let Some(script) = linker_script {
        link.arg("-T").arg(script);
    }
    link.arg(o_path).arg("-o").arg(bin_path);
    if with_libc {
        let dl = regs.dynamic_linker(family).ok_or_else(|| {
            format!(
                "bad: no dynamic-linker row for `{family}` in bad-registers.dbvl - \
                 add one to use --with-libc"
            )
        })?;
        link.arg("-lc").arg("--dynamic-linker").arg(dl);
    }
    let status = link
        .status()
        .map_err(|e| format!("bad: cannot run `ld`: {e} - is binutils installed?"))?;
    if !status.success() {
        return Err(format!(
            "bad: linking failed for `{family}` - the program needs an entry label \
             (e.g. `_start:`) or external symbols the freestanding link cannot resolve"
        ));
    }
    println!("wrote {}", bin_path.display());
    Ok(())
}

/// objcopy -O binary: flat image from the linked ELF (or directly from
/// the object under --no-link).
fn objcopy_flat(src: &std::path::Path, stem: &str, family: &str) -> Result<(), String> {
    let bin_img = std::path::PathBuf::from(format!("{stem}.bin"));
    let oc = if family == "x86_64" {
        "objcopy"
    } else {
        "llvm-objcopy"
    };
    let status = std::process::Command::new(oc)
        .arg("-O")
        .arg("binary")
        .arg(src)
        .arg(&bin_img)
        .status()
        .map_err(|e| format!("bad: cannot run `{oc}`: {e} - is binutils installed?"))?;
    if !status.success() {
        return Err(format!(
            "bad: objcopy failed to extract the flat image from {}",
            src.display()
        ));
    }
    println!("wrote {}", bin_img.display());
    Ok(())
}

/// `--run`: host exec, or qemu-<family> with the gnu cross sysroot
/// (`-L` when present, so dynamic loaders resolve). Always exits.
fn run_bad_binary(bin_path: &std::path::Path, family: &str) -> Result<(), String> {
    let host = "x86_64"; // MVP: the compiler's own host family
    if family == host {
        let abs = bin_path
            .canonicalize()
            .map_err(|e| format!("bad: cannot resolve '{}': {e}", bin_path.display()))?;
        let status = std::process::Command::new(abs)
            .status()
            .map_err(|e| format!("bad: cannot run '{}': {e}", bin_path.display()))?;
        std::process::exit(status.code().unwrap_or(1));
    }
    let qemu = format!("qemu-{family}");
    let sysroot = format!("/usr/{family}-linux-gnu");
    let mut cmd = std::process::Command::new(&qemu);
    if std::path::Path::new(&sysroot).is_dir() {
        cmd.arg("-L").arg(&sysroot);
    }
    let status = cmd.arg(bin_path).status().map_err(|e| {
        format!(
            "bad: cannot run `{qemu}`: {e} - install qemu-user for {family} to \
             use --run"
        )
    })?;
    std::process::exit(status.code().unwrap_or(1));
}

fn run_bad(args: &[String]) -> Result<(), String> {
    if args.iter().any(|a| a == "--portability") {
        return run_bad_portability(args);
    }
    let cli = parse_bad_cli(args)?;
    let source = std::fs::read_to_string(&cli.file_path)
        .map_err(|e| format!("bad: cannot read '{}': {}", cli.file_path, e))?;
    let base_dir = std::path::Path::new(&cli.file_path)
        .parent()
        .map(|p| p.to_path_buf());
    use briev_compiler::backend::bad::{AssemblyOptions, generate_configured};
    let (asm, unused) = generate_configured(
        &source,
        &cli.triple,
        AssemblyOptions {
            trace: cli.trace,
            base_dir: base_dir.as_deref(),
            friendly: !cli.raw,
            warn_unused: cli.warn_unused,
            scratch: cli.scratch.as_deref().unwrap_or("auto"),
            reserve: cli.reserve.as_deref(),
        },
    )
    .map_err(|e| format!("bad: {e}"))?;
    for u in &unused {
        eprintln!(
            "warning: `{}` (line {}) is defined but never used - check for a typo, \
             or prefix it with `_`",
            u.name, u.line
        );
    }

    emit_asm_artifacts(asm, &cli)
}

/// `brievc bad --portability [--target <triple>] [--format markdown|json]`
/// — print the compiler-backed `.bad` Portability Ledger. This command
/// takes no `.bad` input file; it reads the same registries the lowerer
/// uses and renders the strict default contract.
fn run_bad_portability(args: &[String]) -> Result<(), String> {
    let mut target: Option<String> = None;
    let mut format = "markdown".to_string();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--portability" {
            i += 1;
            continue;
        }
        if arg == "--target" {
            i += 1;
            target = Some(
                args.get(i)
                    .cloned()
                    .ok_or("bad --portability: --target needs a triple or family")?,
            );
        } else if let Some(value) = arg.strip_prefix("--target=") {
            target = Some(value.to_string());
        } else if arg == "--format" {
            i += 1;
            format = args
                .get(i)
                .cloned()
                .ok_or("bad --portability: --format needs `markdown` or `json`")?;
        } else if let Some(value) = arg.strip_prefix("--format=") {
            format = value.to_string();
        } else {
            return Err(format!(
                "bad --portability: unexpected argument `{arg}` - it takes no .bad input file; \
                 usage: brievc bad --portability [--target <triple>] [--format markdown|json]"
            ));
        }
        i += 1;
    }
    let ledger = briev_compiler::backend::bad::portability::PortabilityLedger::load_filtered(
        target.as_deref(),
    )?;
    match format.as_str() {
        "markdown" | "md" => {
            print!("{}", ledger.to_markdown());
            Ok(())
        }
        "json" => {
            println!("{}", ledger.to_json_pretty()?);
            Ok(())
        }
        other => Err(format!(
            "bad --portability: unknown format `{other}` - use `markdown` or `json`"
        )),
    }
}

/// The artifact tail shared by the dialect CLIs: write the .s, assemble,
/// link (or flatten), optionally run.
fn emit_asm_artifacts(asm: String, cli: &BadCli) -> Result<(), String> {
    let stem = std::path::Path::new(&cli.file_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "program".to_string());
    let family = cli
        .triple
        .split('-')
        .next()
        .unwrap_or(&cli.triple)
        .to_string();
    let s_path = std::path::Path::new(&cli.file_path)
        .with_extension("s")
        .to_path_buf();
    std::fs::write(&s_path, &asm)
        .map_err(|e| format!("bad: cannot write '{}': {}", s_path.display(), e))?;
    println!("wrote {}", s_path.display());
    if cli.emit_asm {
        return Ok(());
    }

    let o_path = std::path::Path::new(&cli.file_path)
        .with_extension("o")
        .to_path_buf();
    briev_compiler::backend::bad::assemble(&asm, &cli.triple, &o_path)
        .map_err(|e| format!("bad: {e}"))?;
    println!("wrote {}", o_path.display());

    let bin_path = std::path::PathBuf::from(&stem);
    let (_, regs) = briev_compiler::backend::bad::registries();
    // 2026-09-22: --raw-bin extracts the flat image. Link first (merges
    // sections — a multiboot header in its own section lands in the flat
    // image); --no-link skips the link for flat boot sectors whose 16-bit
    // relocs a 64-bit link cannot handle (objcopy flattens the .o instead).
    if cli.raw_bin && cli.no_link {
        objcopy_flat(&o_path, &stem, &family)?;
    } else {
        link_bad(
            &o_path,
            &bin_path,
            &family,
            cli.with_libc,
            cli.linker_script.as_deref().map(std::path::Path::new),
            &regs,
        )?;
        if cli.raw_bin {
            objcopy_flat(&bin_path, &stem, &family)?;
        }
    }
    if !cli.run {
        return Ok(());
    }
    run_bad_binary(&bin_path, &family)
}

/// `brievc bounty <file.bv>` — package a .bounty for install-time compilation.
fn run_bounty(args: &[String]) -> Result<(), String> {
    let file_path = args.first().ok_or("usage: brievc bounty <file.bv>")?;

    let opts = compile::BuildOptions {
        run: false,
        config_dir: None,
        file_path: file_path.clone(),
        emit_ir_only: false,
        validate_ir: false,
        verify_ir: true,
        out_dir: None,
        optimize_budget: 256,
        emit_beast_stages: vec![],
        emit_hir: false,
        backend: briev_compiler::target::BackendKind::Vm,
        vulkan_only: false,
        // 2026-08-23 (Plan 1 HCALL slice): the tamer archive must not carry
        // the LLVM-oriented stdlib prelude — those helpers are outside the
        // VM's declared surface (they'd fail the capability gate mid-stream)
        // and the compile tail provides its own runtime
        // (lib/runtime/briev_rt.c host services).
        no_stdlib: true,
        stdlib_path: None,
        disable_plugins: vec![],
        enable_plugins: vec![],
        trg_unresolved_action: briev_compiler::backend::llvm::TrgUnresolvedAction::Warn,
        // Bounty builds carry no CLI surface for causality reports — the
        // restricted option set here is hardcoded by design (see the
        // no_stdlib rationale above).
        explain_causality: false,
        explain_thread: false,
        explain_reclaim: false,
        explain_accel: false,
        extra_objects: vec![],
        shared: false,
        library_mode: false,
        keep_all_defns: false,
        glue_config: None,
        stack_threshold: 4096,
        int_bits: 64,
        allow_read: false,
        allow_write: false,
        allow_run: false,
        allow_sys_query: false,
        allow_net: false,
        // 2026-12-26 (blood-adoption P2): named guardrail — see
        // BROWSER_KERNEL_MACRO_BUDGET (src/macros/eval.rs).
        macro_budget: briev_compiler::macros::eval::BROWSER_KERNEL_MACRO_BUDGET,
        dump_vfs: false,
        update_lockfile: false,
        dump_traces: false,
        diff_mode: false,
        sysquery_overrides: std::collections::HashMap::new(),
        target: None,
        all_targets: false,
        sysquery_pairs: vec![],
        sysquery_files: vec![],
        style_css: None,
        view_html: None,
        view_bindings: vec![],
        ssr: false,
        dev: false,
        split: false,
        draw_rates: vec![],
        accel_cpu_fallback: None,
        accel_mode: None,
        deny_accel_cpu_fallback: false,
        isr_mechanism: None,
        triple_override: None,
        linker_script_override: None,
        entry_override: None,
        raw_bin: false,
        no_link: false,
        web_page_key: None,
        verify_bodies: false,
        verify_report: None,
        safe_mode: false,
        march_override: None,
        reactor_trace: false,
        reactor_stall_ms: None,
        reactor_stall_abort: false,
    };
    let source = std::fs::read_to_string(file_path)
        .map_err(|e| format!("cannot read '{}': {}", file_path, e))?;

    // 1. Compile to Typed stage
    eprintln!("[bounty] Compiling to Typed stage...");
    let (items, universe) = compile::compile_to_typed(file_path, &source, &opts)?;

    // 2. Generate obfuscation seed and obfuscate
    let noise_seed = 0xDEADBEEF; // MVP: fixed seed. Future: random.
    eprintln!("[bounty] Obfuscating identifiers...");
    let (obfuscated_items, _inverse_map) =
        briev_compiler::beastpack::obfuscate::obfuscate(&items, noise_seed);

    // 3. Serialize beastpack
    eprintln!("[bounty] Serializing .beastpack...");
    let beastpack = briev_compiler::beastpack::serialize(&obfuscated_items, &universe, noise_seed);
    eprintln!("[bounty]   .beastpack: {} bytes", beastpack.len());

    // 4. Pre-compile the tamer VM interpreter to .lair bytecode
    eprintln!("[bounty] Compiling tamer VM interpreter to .lair...");
    let tamer_source = std::fs::read_to_string("lib/tamer/main.bv")
        .map_err(|e| format!("cannot read lib/tamer/main.bv: {}", e))?;
    let (tamer_items, tamer_universe) =
        compile::compile_to_typed("lib/tamer/main.bv", &tamer_source, &opts)?;
    let mut vm = briev_compiler::backend::vm::VmBackend::new();
    let tamer_lair = vm.generate(&tamer_items, &tamer_universe);
    eprintln!("[bounty]   tamer .lair: {} bytes", tamer_lair.len());

    // 5. Compile user program to .lair too (data for tamer to interpret)
    // 2026-08-23 (Plan 1 HCALL slice): the bounty path bypasses codegen()'s
    // capability gate (it constructs VmBackend directly), so validate here —
    // out-of-surface constructs must be compile errors, never silent
    // install-time traps.
    let cap_errors = briev_compiler::backend::capabilities::validate_program(
        &obfuscated_items,
        &briev_compiler::backend::vm::CAPABILITIES,
    );
    if !cap_errors.is_empty() {
        return Err(cap_errors.join("\n"));
    }
    let mut vm2 = briev_compiler::backend::vm::VmBackend::new();
    let user_lair = vm2.generate(&obfuscated_items, &universe);
    if !vm2.errors.is_empty() {
        return Err(vm2.errors.join("\n"));
    }
    eprintln!("[bounty]   user .lair: {} bytes", user_lair.len());

    // 6. Assemble .bounty (4-section: tamer.lair + user.lair + beastpack + manifest)
    // 2026-08-23 (Plan 1 HCALL slice): ship the USER entry's bytecode offset
    // in the manifest — the tamer starts execution there instead of fn 0
    // (which is a prelude helper stub). User fns emit last, so the entry is
    // the fn with the largest bc_offset in the user .lair's fn table.
    let user_entry_bc = {
        use std::convert::TryInto;
        let hdr = |i: usize| -> u64 {
            u64::from_le_bytes(user_lair[16 + i * 8..16 + (i + 1) * 8].try_into().unwrap())
        };
        let _str_off = hdr(0);
        let fn_off = hdr(2) as usize;
        let fn_size = hdr(3) as usize;
        let bc_off = hdr(4);
        let n = fn_size / 20;
        // fn bc_offsets are RELATIVE to the bytecode section; the tamer
        // indexes from the .lair base, so ship the ABSOLUTE offset.
        bc_off
            + (0..n)
                .map(|k| {
                    u64::from_le_bytes(
                        user_lair[fn_off + k * 20 + 4..fn_off + k * 20 + 12]
                            .try_into()
                            .unwrap(),
                    )
                })
                .max()
                .unwrap_or(0)
    };
    let manifest = format!(
        r#"{{"version":1,"entry_point":"main","entry_bc":{},"noise_seed":{}}}"#,
        user_entry_bc, noise_seed
    );
    let bounty =
        briev_compiler::bounty::write_bounty_full(&tamer_lair, &user_lair, &beastpack, &manifest);

    // 6. Write .bounty file
    let output_path = file_path.replace(".bv", ".bounty");
    std::fs::write(&output_path, &bounty)
        .map_err(|e| format!("cannot write '{}': {}", output_path, e))?;
    eprintln!("[bounty] Written: {} ({} bytes)", output_path, bounty.len());
    eprintln!("[bounty] Distribute to any platform.");
    eprintln!("[bounty] Customer runs: `tamer {}`", output_path);

    Ok(())
}

/// Install the contract policy that fits this invocation.
///
/// 2026-11-20 (issue #149): one policy governs every acceptance entry, so this
/// decides in one place instead of at each call site.
///
/// * An INSPECTION run (`--verify-report`, `--verify-bodies`) was asked for a
///   document; a `deny` refusal would suppress it, so those announce.
/// * A source inside a config-exempted root is skipped, with a note on stderr,
///   because its programs pin other subjects.
/// * Everything else is acceptance and takes the configured stage.
fn install_contract_policy(args: &[String]) {
    if args
        .iter()
        .any(|a| a == "--verify-report" || a == "--verify-bodies")
    {
        briev_compiler::pipeline::install_contract_gate_for_inspection();
        return;
    }
    match source_arg(args) {
        Some(source) => briev_compiler::pipeline::install_contract_gate_for_source(source),
        None => briev_compiler::pipeline::install_contract_gate_from_config(),
    }
}

/// The `.bv` source named in an argument list, if any.
fn source_arg(args: &[String]) -> Option<&str> {
    args.iter()
        .find(|arg| !arg.starts_with("--") && arg.ends_with(".bv"))
        .map(String::as_str)
}

fn run_build(args: &[String]) -> Result<(), String> {
    // 2026-11-20 (issue #149): the contract policy is part of acceptance, not
    // a test-suite detail. `build` and `run` both land here.
    //
    // Inspection runs are the exception: `--verify-report` / `--verify-bodies`
    // were asked for a report, and a `deny` refusal would suppress it (the
    // report file is written after typechecking). They announce at `warn`.
    install_contract_policy(args);
    if briev_compiler::graphics::is_webgl_build(args) {
        return briev_compiler::graphics::build_webgl(args);
    }
    run_program_build(args)
}

fn run_program_build(args: &[String]) -> Result<(), String> {
    let opts = parse_build_args(args)?;

    // --config-dir must reach the IR-lowering tuning too (baked config is the
    // fallback): install the override BEFORE any compile step touches
    // `ir_lowering()` — the LazyLock initializes on first access.
    //
    // 2026-11-17: the flag also becomes the process's config root, so every
    // loader that resolves data through `config_resolver` (glue ABI cores,
    // module registry, and anything added later) sees the same directory the
    // user named. Without this the flag meant different things per loader:
    // `config/abi/` ignored it entirely, which broke `--config-dir` builds
    // outside the compiler repo. Fall-through consumers are unaffected — a
    // config dir without `abi/` still resolves the cores from the installation.
    if let Some(dir) = &opts.config_dir {
        briev_compiler::config_tuning::set_ir_lowering_from_dir(std::path::Path::new(dir))?;
        // SAFETY: this runs at CLI startup, before any worker thread exists and
        // before any concurrent environment access.
        unsafe {
            std::env::set_var("BRIEV_CONFIG_DIR", dir);
        }
    }

    // 2026-07-28: Phase E.2 — doppelganger resolution: .opt.bv > .derive.bv > .bv
    // Read source from the doppelganger if it exists, but pass opts.file_path
    // to compile functions so error messages and output paths use the original name.
    let doppelganger_path =
        briev_compiler::derive::Doppelganger::resolve(std::path::Path::new(&opts.file_path));
    let source = if doppelganger_path != std::path::Path::new(&opts.file_path) {
        eprintln!("[derive] using {}", doppelganger_path.display());
        std::fs::read_to_string(&doppelganger_path)
            .map_err(|e| format!("cannot read '{}': {}", doppelganger_path.display(), e))?
    } else {
        std::fs::read_to_string(&opts.file_path)
            .map_err(|e| format!("cannot read '{}': {}", opts.file_path, e))?
    };

    // 2026-07-23: Resolve SysQuery$ overrides from three sources (low→high):
    //   1. --target <name> loads per-target overrides from folio.toml profiles
    //   2. --sysquery-file <path> loads key=value pairs from a text file
    //   3. --sysquery <key=value> CLI flags (highest priority)
    // Each source merges over the previous. If no overrides from any source,
    // SysQuery$ queries the real host (backward compatible).

    // Helper: merge a HashMap into the base, later values override earlier.
    let merge_overrides = |incoming: HashMap<String, String>,
                           base: &mut HashMap<String, String>| {
        for (k, v) in incoming {
            base.insert(k, v);
        }
    };

    // Helper: read a key=value file (one pair per line, # comments, blank lines skipped).
    let load_sysquery_file = |path: &str| -> Result<HashMap<String, String>, String> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read sysquery file '{}': {}", path, e))?;
        let mut map = HashMap::new();
        for (lineno, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = trimmed.splitn(2, '=').collect();
            if parts.len() != 2 {
                return Err(format!(
                    "{}:{}: expected key=value, got '{}'",
                    path,
                    lineno + 1,
                    trimmed
                ));
            }
            map.insert(parts[0].trim().to_string(), parts[1].trim().to_string());
        }
        Ok(map)
    };

    // ── Determine what to build ──────────────────────────────────────
    // Each entry: (target_name, base_overrides_from_profile, isr_mechanism)
    let project_dir = std::path::Path::new(&opts.file_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    let manifest = briev_compiler::manifest::find_manifest(&project_dir)
        .and_then(|p| briev_compiler::manifest::Manifest::load(&p).ok());
    let target_profiles: Vec<(String, HashMap<String, String>, Option<String>)> =
        if opts.all_targets {
            // --all-targets: build EVERY profile in folio.toml — one command,
            // all binaries, from one universal source.
            let manifest = manifest.as_ref().ok_or_else(|| {
                "--all-targets requires a folio.toml with target profiles".to_string()
            })?;
            if manifest.target.is_empty() {
                return Err("--all-targets: folio.toml has no [target.*] profiles".to_string());
            }
            let mut names: Vec<_> = manifest.target.keys().cloned().collect();
            names.sort();
            names
                .iter()
                .map(|n| {
                    let p = &manifest.target[n];
                    (n.clone(), p.sysquery_overrides(), p.isr_mechanism.clone())
                })
                .collect()
        } else if let Some(ref target_name) = opts.target {
            // --target <name>: single target from folio.toml
            let manifest = manifest.as_ref().ok_or_else(|| {
                format!(
                    "--target '{}' requires a folio.toml with target profiles",
                    target_name
                )
            })?;
            let profile = manifest.target.get(target_name).ok_or_else(|| {
                format!(
                    "target '{}' not found in folio.toml. Available targets: {}",
                    target_name,
                    manifest
                        .target
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
            vec![(
                target_name.clone(),
                profile.sysquery_overrides(),
                profile.isr_mechanism.clone(),
            )]
        } else {
            // Single default build (no --target)
            vec![("default".to_string(), HashMap::new(), None)]
        };

    // ── Compile each target ───────────────────────────────────────────
    for (target_name, profile_overrides, profile_isr_mechanism) in &target_profiles {
        if target_profiles.len() > 1 {
            println!("Building for target: {}", target_name);
        }

        // Build sysquery_overrides with cascading precedence
        let mut overrides = profile_overrides.clone(); // lowest: target profile

        // Middle: --sysquery-file paths (load in order, later overrides earlier)
        for file_path in &opts.sysquery_files {
            let file_overrides = load_sysquery_file(file_path)?;
            merge_overrides(file_overrides, &mut overrides);
        }

        // Highest: --sysquery <key=value> CLI pairs (later overrides earlier)
        for (key, value) in &opts.sysquery_pairs {
            overrides.insert(key.clone(), value.clone());
        }

        let mut target_opts = opts.clone();
        target_opts.sysquery_overrides = overrides;
        // 2026-09-06 (ISR plan): the profile's ISR mechanism is the configured
        // default for mechanism-less `isr` declarations.
        target_opts.isr_mechanism = profile_isr_mechanism.clone();
        // 2026-09-22 (--all-targets): a [target.*] profile may carry the
        // triple, linker script, and bootstrap entry for its build.
        if let Some(t) = profile_overrides.get("triple") {
            target_opts.triple_override = Some(t.clone());
        }
        if let Some(l) = profile_overrides.get("linker_script") {
            target_opts.linker_script_override = Some(l.clone());
        }
        if let Some(e) = profile_overrides.get("entry") {
            target_opts.entry_override = Some(e.clone());
        }

        // 2026-10-08 (file-based routing, Part 1b): resolve this file's page
        // key from the folio.toml [web.pages] section (key -> file path). The
        // webstack emitter stamps it as data-briev-page and (in --split) writes
        // a per-file page.json manifest. None when the file is not a declared
        // page.
        let file_path = std::path::Path::new(&opts.file_path);
        target_opts.web_page_key = manifest
            .as_ref()
            .and_then(|m| {
                m.web
                    .pages
                    .iter()
                    .find(|(_, f)| std::path::Path::new(f).file_name() == file_path.file_name())
            })
            .map(|(k, _)| k.clone());

        // Per-target output directory
        if *target_name != "default" {
            let orig = target_opts.out_dir.clone();
            target_opts.out_dir = Some(
                orig.map(|d| format!("{}/{}", d, target_name))
                    .unwrap_or_else(|| format!("bin/{}", target_name)),
            );
        }

        compile::compile_source(&opts.file_path, &source, &target_opts)?;
    }

    Ok(())
}

/// 2026-12-18 (issue #268): compile one page into its private publication
/// build directory. Keeping output out of the source tree is what guarantees
/// private sources and compiler intermediates never reach the publish tree.
fn compile_published_page(
    page: &briev_compiler::web_publish::PublishPage,
    build_dir: &Path,
    split: bool,
) -> Result<(), String> {
    let file_path = page.source.to_string_lossy().to_string();
    let source = std::fs::read_to_string(&page.source)
        .map_err(|e| format!("cannot read '{}': {}", page.source.display(), e))?;
    let mut page_opts = parse_build_args(&[file_path.clone()])
        .map_err(|e| format!("page '{}': {}", page.key, e))?;
    page_opts.split = split;
    page_opts.web_page_key = Some(page.key.clone());
    page_opts.out_dir = Some(build_dir.to_string_lossy().to_string());
    compile::compile_source(&file_path, &source, &page_opts)
}

/// 2026-10-08 (file-based routing, Part 2b): `brievc web <dir>` — build every
/// page in the folio.toml `[web.pages]` set for `<dir>` and generate the shared
/// nav. Thin orchestration over `run_build` per page — NO new codegen. The
/// compiler seam (Part 1) stamps each page's key + emits a per-file page.json
/// (in `--split`); this tool reads those manifests and emits `nav.json` (the
/// ordered page set) + `nav.html` (the shared `<a href>` set) so the stdlib
/// routing library (`std/web/pages.bv`) can wire cross-page links.
///
/// Usage: `brievc web <dir> [--split]`
///   <dir>      the project directory containing folio.toml with [web.pages]
///   --split    emit separate web assets (default: one bundled HTML per page)
fn run_web(args: &[String]) -> Result<(), String> {
    let dir = args.first().ok_or("usage: brievc web <dir> [--split]")?;
    let split = args.iter().any(|a| a == "--split");

    // Resolve the folio.toml for <dir> (and its parents).
    let dir_path = std::path::Path::new(dir);
    let manifest_path = briev_compiler::manifest::find_manifest(dir_path)
        .ok_or_else(|| format!("no folio.toml found in '{}' or any parent", dir))?;
    let manifest = briev_compiler::manifest::Manifest::load(&manifest_path)
        .map_err(|e| format!("cannot load '{}': {}", manifest_path.display(), e))?;

    if manifest.web.pages.is_empty() {
        return Err(format!(
            "folio.toml at '{}' has no [web.pages] section — declare pages as [web.pages] <key> = \"<file>\"",
            manifest_path.display()
        ));
    }

    // 2026-12-18 (issue #268): opt-in static publication. The payload is a
    // deterministic directory of declared outputs, not the source tree.
    // `publish_site` compiles each page in an isolated directory, stages and
    // validates the full tree, then replaces the previous publication.
    if manifest.web.publish.is_some() {
        let project_root = manifest_path.parent().unwrap_or(dir_path);
        let report = briev_compiler::web_publish::publish_site(
            project_root,
            &manifest,
            split,
            |page, build_dir| compile_published_page(page, build_dir, split),
        )?;
        println!(
            "published {} page(s) ({} file(s)) to {}",
            report.pages,
            report.files,
            report.publish_dir.display()
        );
        return Ok(());
    }

    // Deterministic build order: sort by page key (Rule: HashMap iteration must
    // be sorted for deterministic output).
    let mut pages: Vec<(String, String)> = manifest
        .web
        .pages
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    pages.sort_by(|(k1, _), (k2, _)| k1.cmp(k2));

    // Build each page via the existing per-file compile path (Part 1 seam).
    let mut built: Vec<(String, String)> = Vec::new(); // (key, html basename)
    for (key, file) in &pages {
        let file_path = dir_path.join(file);
        if !file_path.exists() {
            return Err(format!(
                "page '{}' -> '{}' does not exist",
                key,
                file_path.display()
            ));
        }
        let source = std::fs::read_to_string(&file_path)
            .map_err(|e| format!("page '{}': cannot read: {}", key, e))?;
        // Inherit the full CLI flag surface from parse_build_args, then set the
        // page-specific overrides (split mode + the declared page key the seam
        // stamps).
        let mut page_opts = parse_build_args(&[file_path.to_string_lossy().to_string()])
            .map_err(|e| format!("page '{}': {}", key, e))?;
        page_opts.split = split;
        page_opts.web_page_key = Some(key.clone());
        compile::compile_source(&file_path.to_string_lossy(), &source, &page_opts)?;
        // The emitted html basename is the file's stem (render_bundle_html /
        // render_index_html write <stem>.html).
        let stem = std::path::Path::new(file)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| key.clone());
        built.push((key.clone(), stem));
    }

    // Generate the shared nav from the built page set.
    let nav_json = render_nav_json(&built);
    let nav_html = render_nav_html(&built);
    let nav_json_path = dir_path.join("nav.json");
    let nav_html_path = dir_path.join("nav.html");
    std::fs::write(&nav_json_path, &nav_json)
        .map_err(|e| format!("cannot write '{}': {}", nav_json_path.display(), e))?;
    std::fs::write(&nav_html_path, &nav_html)
        .map_err(|e| format!("cannot write '{}': {}", nav_html_path.display(), e))?;
    println!("wrote {}", nav_json_path.display());
    println!("wrote {}", nav_html_path.display());
    println!("built {} page(s)", built.len());
    Ok(())
}

/// 2026-10-08 (stabilise-for-use T3): `brievc watch <dir>` — the .rbv dev
/// loop. Builds every page in the folio.toml `[web.pages]` set once, then
/// watches the directory and rebuilds on change (debounced via watch.rs).
/// Thin orchestration over the per-file build (Part 1 seam) — NO new codegen.
///
/// Usage: `brievc watch <dir> [--split] [--once]`
///   <dir>      the project directory containing folio.toml with [web.pages]
///   --split    emit separate web assets (default: one bundled HTML per page)
///   --once     build once and exit (no watch loop) — for CI / testing the
///              rebuild path without a live watcher.
fn run_watch(args: &[String]) -> Result<(), String> {
    let dir = args
        .first()
        .ok_or("usage: brievc watch <dir> [--split] [--once]")?;
    let split = args.iter().any(|a| a == "--split");
    let once = args.iter().any(|a| a == "--once");
    let dir_path = std::path::Path::new(dir);
    if !dir_path.exists() {
        return Err(format!("'{}' does not exist", dir_path.display()));
    }

    // Resolve the folio.toml for <dir> (and its parents) + the page set.
    let manifest_path = briev_compiler::manifest::find_manifest(dir_path)
        .ok_or_else(|| format!("no folio.toml found in '{}' or any parent", dir))?;
    let manifest = briev_compiler::manifest::Manifest::load(&manifest_path)
        .map_err(|e| format!("cannot load '{}': {}", manifest_path.display(), e))?;
    if manifest.web.pages.is_empty() {
        return Err(format!(
            "folio.toml at '{}' has no [web.pages] section — declare pages as [web.pages] <key> = \"<file>\"",
            manifest_path.display()
        ));
    }

    // Deterministic build order: sort by page key (Rule: HashMap iteration
    // must be sorted for deterministic output).
    let mut pages: Vec<(String, String)> = manifest
        .web
        .pages
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    pages.sort_by(|(k1, _), (k2, _)| k1.cmp(k2));

    // Initial build + nav. Markdown inputs become explicit page dependencies
    // for the watch loop (including files outside the project tree).
    let built = build_pages_with_deps(dir_path, &pages, split)?;
    write_nav_into(dir_path, &page_pairs(&built))?;
    println!("built {} page(s)", built.len());

    if once {
        return Ok(());
    }

    // Watch loop: rebuild on change, debounced (300 ms).
    run_watch_loop(dir_path, &pages, split, &built)
}

#[derive(Debug, Clone)]
struct BuiltPage {
    key: String,
    stem: String,
    dependencies: Vec<PathBuf>,
}

fn page_pairs(pages: &[BuiltPage]) -> Vec<(String, String)> {
    pages
        .iter()
        .map(|page| (page.key.clone(), page.stem.clone()))
        .collect()
}

/// Build every page in the set and retain each page's Markdown dependencies.
fn build_pages_with_deps(
    dir_path: &std::path::Path,
    pages: &[(String, String)],
    split: bool,
) -> Result<Vec<BuiltPage>, String> {
    let mut built = Vec::new();
    for (key, file) in pages {
        let file_path = dir_path.join(file);
        if !file_path.exists() {
            return Err(format!(
                "page '{}' -> '{}' does not exist",
                key,
                file_path.display()
            ));
        }
        let source = std::fs::read_to_string(&file_path)
            .map_err(|e| format!("page '{}': cannot read: {}", key, e))?;
        let mut page_opts = parse_build_args(&[file_path.to_string_lossy().to_string()])
            .map_err(|e| format!("page '{}': {}", key, e))?;
        page_opts.split = split;
        page_opts.web_page_key = Some(key.clone());
        let report =
            compile::compile_source_with_report(&file_path.to_string_lossy(), &source, &page_opts)?;
        let stem = std::path::Path::new(file)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| key.clone());
        let dependencies = report
            .markdown_dependencies
            .into_iter()
            .map(|path| canonical_or_self(&path))
            .collect();
        built.push(BuiltPage {
            key: key.clone(),
            stem,
            dependencies,
        });
    }
    Ok(built)
}

/// 2026-10-08 (stabilise-for-use T3): write nav.json + nav.html for the built
/// page set into `dir` (same as `brievc web`).
fn write_nav_into(dir: &std::path::Path, built: &[(String, String)]) -> Result<(), String> {
    let nav_json_path = dir.join("nav.json");
    let nav_html_path = dir.join("nav.html");
    std::fs::write(&nav_json_path, render_nav_json(built))
        .map_err(|e| format!("cannot write '{}': {}", nav_json_path.display(), e))?;
    std::fs::write(&nav_html_path, render_nav_html(built))
        .map_err(|e| format!("cannot write '{}': {}", nav_html_path.display(), e))?;
    Ok(())
}

/// 2026-10-08 (stabilise-for-use T3): the live watch loop — poll for changed
/// `.rbv` / `folio.toml` and changed Markdown dependencies, rebuilding only
/// the pages whose inputs changed.
fn run_watch_loop(
    dir_path: &std::path::Path,
    pages: &[(String, String)],
    split: bool,
    built: &[BuiltPage],
) -> Result<(), String> {
    let manager = briev_compiler::watch::WatchManager::new(300);
    manager
        .start(dir_path)
        .map_err(|e| format!("watcher start failed: {}", e))?;
    println!("watching {} — press Ctrl-C to stop", dir_path.display());

    let nav_html_path = dir_path.join("nav.html");
    let mut dependency_map = dependency_map(built);
    let mut last_build_time = std::time::SystemTime::now();
    let mut last_build_attempt = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let changed = find_changed_files(dir_path, &dependency_map, &last_build_time);
        if changed.is_empty() {
            continue;
        }
        if last_build_attempt.elapsed() < std::time::Duration::from_millis(300) {
            continue;
        }
        let targets = affected_page_keys(&changed, pages, &dependency_map);
        for path in &changed {
            println!("change detected ({})", path.display());
        }
        rebuild_selected_pages(
            dir_path,
            pages,
            split,
            &targets,
            &mut dependency_map,
            &nav_html_path,
        );
        last_build_time = std::time::SystemTime::now();
        last_build_attempt = std::time::Instant::now();
    }
}

fn dependency_map(built: &[BuiltPage]) -> HashMap<String, Vec<PathBuf>> {
    built
        .iter()
        .map(|page| (page.key.clone(), page.dependencies.clone()))
        .collect()
}

fn affected_page_keys(
    changed: &[PathBuf],
    pages: &[(String, String)],
    dependencies: &HashMap<String, Vec<PathBuf>>,
) -> Vec<String> {
    let full_rebuild = changed.iter().any(|path| {
        path.extension().and_then(|e| e.to_str()) == Some("rbv")
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "folio.toml")
    });
    if full_rebuild {
        return pages.iter().map(|(key, _)| key.clone()).collect();
    }
    let changed: HashSet<_> = changed.iter().map(|path| canonical_or_self(path)).collect();
    let mut targets = Vec::new();
    for (key, _) in pages {
        if dependencies
            .get(key)
            .is_some_and(|deps| deps.iter().any(|dep| changed.contains(dep)))
        {
            targets.push(key.clone());
        }
    }
    targets
}

fn rebuild_selected_pages(
    dir_path: &std::path::Path,
    pages: &[(String, String)],
    split: bool,
    targets: &[String],
    dependency_map: &mut HashMap<String, Vec<PathBuf>>,
    nav_html_path: &std::path::Path,
) {
    if targets.is_empty() {
        return;
    }
    let wanted: HashSet<_> = targets.iter().cloned().collect();
    let subset: Vec<(String, String)> = pages
        .iter()
        .filter(|(key, _)| wanted.contains(key))
        .cloned()
        .collect();
    match build_pages_with_deps(dir_path, &subset, split) {
        Ok(built) => {
            for page in &built {
                dependency_map.insert(page.key.clone(), page.dependencies.clone());
            }
            let all_pairs = pages.to_vec();
            let _ = std::fs::write(dir_path.join("nav.json"), render_nav_json(&all_pairs));
            let _ = std::fs::write(nav_html_path, render_nav_html(&all_pairs));
            println!("rebuilt {} page(s)", built.len());
        }
        Err(error) => eprintln!("rebuild failed: {}", error),
    }
}

/// Find changed project inputs (`.rbv`, `.md`, `folio.toml`) and changed
/// Markdown dependencies outside the project tree. Returns every changed path
/// in deterministic order.
fn find_changed_files(
    dir: &std::path::Path,
    dependencies: &HashMap<String, Vec<PathBuf>>,
    since: &std::time::SystemTime,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    walk_watchable(dir, &mut candidates);
    for deps in dependencies.values() {
        candidates.extend(deps.iter().cloned());
    }
    candidates.sort();
    candidates.dedup();
    candidates
        .into_iter()
        .filter(|path| path_modified(path).is_some_and(|mtime| mtime > *since))
        .collect()
}

/// Recursively find `.rbv`, `.md` and `folio.toml` files.
fn walk_watchable(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_watchable(&path, out);
            continue;
        }
        if is_watchable(&path) {
            out.push(path);
        }
    }
}

/// True for an input the project watch loop observes.
fn is_watchable(path: &std::path::Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rbv" | "md")
    ) || path.file_name().and_then(|n| n.to_str()) == Some("folio.toml")
}

fn canonical_or_self(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// 2026-10-08 (stabilise-for-use T3): a file's mtime, if it can be read.
fn path_modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// 2026-10-08 (file-based routing, Part 2b): the ordered page set as JSON.
fn render_nav_json(pages: &[(String, String)]) -> String {
    let entries: Vec<String> = pages
        .iter()
        .map(|(key, stem)| format!("{{\"key\": \"{}\", \"html\": \"{}.html\"}}", key, stem))
        .collect();
    format!("[\n{}\n]\n", entries.join(",\n"))
}

/// 2026-10-08 (file-based routing, Part 2b): the shared `<a href>` nav.
fn render_nav_html(pages: &[(String, String)]) -> String {
    let links: Vec<String> = pages
        .iter()
        .map(|(key, stem)| format!("<a href=\"{}.html\">{}</a>", stem, key))
        .collect();
    format!(
        "<nav class=\"briev-pages\">\n{}\n</nav>\n",
        links.join("\n")
    )
}

fn run_reactor_view(args: &[String], proof: bool) -> Result<(), String> {
    use std::io::Write;

    let command = if proof { "reactor-proof" } else { "mermaid" };
    let [file] = args else {
        return Err(format!("usage: brievc {command} <file.bv>"));
    };
    if !file.ends_with(".bv") || file.starts_with('-') {
        return Err(format!(
            "{command} needs a native .bv file. Use brievc {command} <file.bv>."
        ));
    }
    let source =
        std::fs::read_to_string(file).map_err(|error| format!("cannot read '{file}': {error}"))?;
    briev_compiler::pipeline::install_contract_gate_for_source(file);
    let report = if proof {
        briev_compiler::analysis::reactor_proof::from_source(file, &source)?
    } else {
        briev_compiler::mermaid::from_source(file, &source)?
    };
    std::io::stdout()
        .lock()
        .write_all(report.as_bytes())
        .map_err(|error| format!("cannot write {command} output: {error}"))
}

fn run_check(args: &[String]) -> Result<(), String> {
    // 2026-11-20 (issue #149): `check` must answer the same question the
    // conformance sweep answers. Before this, a change could pass `check`
    // and fail CI on an unprovable call site.
    install_contract_policy(args);
    // 2026-11-17 (issue #5): `brievc check --validate` runs the backend
    // normalizer + codegen + `opt -passes=verify` (no link) so a program
    // whose frontend typechecks but whose emitted IR is invalid is caught
    // by `check`, not just `build`. Default `check` (no flag) stays
    // frontend-only and cheap — the conformance sweep depends on that.
    let validate = args.iter().any(|a| a.as_str() == "--validate");
    // 2026-11-18 (dogfooding gap G0): `--stdlib-path` was accepted by
    // `build`/`run` but silently ignored by `check` — a file outside the
    // Briev tree could never be typechecked. Parse it here and hand it to
    // `check_source_with_options`. Also accept the sibling env var the
    // resolver already honours in the other commands.
    let flags = parse_check_flags(args);
    if let Some(error) = flags.error {
        return Err(error);
    }
    let file_path = flags.file_path.ok_or("missing file argument")?;
    // No `BRIEV_STDLIB_PATH` fallback here: `ImportResolver::resolve_stdlib_root`
    // already consults it as its second source, so reading it twice would create
    // two places that must agree. The flag is the only thing `check` was missing.
    let stdlib_path = flags.stdlib_path;
    let source = {
        let p = std::path::Path::new(&file_path);
        let doppel = briev_compiler::derive::Doppelganger::resolve(p);
        if doppel != p {
            std::fs::read_to_string(&doppel)
                .map_err(|e| format!("cannot read '{}': {}", doppel.display(), e))?
        } else {
            std::fs::read_to_string(&file_path)
                .map_err(|e| format!("cannot read '{}': {}", file_path, e))?
        }
    };
    // 2026-08-09 (Phase 13, SPEC 22.6): `briev check file.dbv|file.dbvl`
    // dispatches to the Data Briev check (parse + validate asserted schemas),
    // not the .bv source pipeline.
    let ext = get_extension(file_path.as_str());
    if ext == ".dbv" || ext == ".dbvl" {
        return compile::check_data_source(file_path.as_str(), &source);
    }
    if validate {
        // Run the full build pipeline (frontend + normalizer + codegen) but
        // stop before linking: `compile_source` with `validate_ir = true`
        // validates the emitted `.ll` with `opt -passes=verify` and returns.
        let opts = briev_compiler::pipeline::BuildOptions {
            file_path: file_path.clone(),
            validate_ir: true,
            draw_rates: flags.draw_rates,
            stdlib_path: stdlib_path.clone(),
            ..Default::default()
        };
        return compile::compile_source(&file_path, &source, &opts);
    }
    compile::check_source_with_options(&file_path, &source, stdlib_path, flags.draw_rates)
}

/// The sub-command flags `check` understands: the optional validate flag,
/// the optional stdlib path, and the file. Parsed once, additively, with the
/// flag pair consumed in one hop (no nested scan).
struct CheckFlags {
    draw_rates: Vec<String>,
    /// The file argument (the first non-flag token).
    file_path: Option<String>,
    /// The `--stdlib-path` value, when supplied.
    stdlib_path: Option<String>,
    /// A flag that was given without its value.
    error: Option<String>,
}

fn parse_check_flags(args: &[String]) -> CheckFlags {
    let mut flags = CheckFlags {
        draw_rates: vec![],
        file_path: None,
        stdlib_path: None,
        error: None,
    };
    let mut index = 0;
    while index < args.len() {
        match draw_rate(args, index, &mut flags.draw_rates) {
            Ok(true) => {
                index += 2;
                continue;
            }
            Err(error) => {
                flags.error = Some(error);
                return flags;
            }
            Ok(false) => {}
        }
        match args[index].as_str() {
            "--stdlib-path" => {
                // A flag with no value is a mistake, not a no-op: silently
                // stopping here reported "missing file argument" for
                // `check --stdlib-path` and ignored the flag entirely when the
                // file came first. `build` already says this precisely.
                let Some(value) = args.get(index + 1) else {
                    flags.error = Some("--stdlib-path requires a path argument".to_string());
                    return flags;
                };
                flags.stdlib_path = Some(value.clone());
                index += 2;
            }
            other if other != "--validate" && flags.file_path.is_none() => {
                flags.file_path = Some(other.to_string());
                index += 1;
            }
            _ => index += 1,
        }
    }
    flags
}

fn run_memcheck_cmd(args: &[String]) -> Result<(), String> {
    let mut deny = false;
    let mut stdlib_path: Option<std::path::PathBuf> = None;
    let mut file_path = String::new();
    let mut ai = 0usize;
    while ai < args.len() {
        match args[ai].as_str() {
            "--deny-memory-ambiguity" => deny = true,
            "--stdlib-path" => {
                ai += 1;
                if ai < args.len() {
                    stdlib_path = Some(std::path::PathBuf::from(args[ai].clone()));
                }
            }
            other => file_path = other.to_string(),
        }
        ai += 1;
    }
    if file_path.is_empty() {
        return Err(
            "usage: brievc memcheck [--deny-memory-ambiguity] [--stdlib-path <dir>] <file.bv>"
                .to_string(),
        );
    }
    let source = std::fs::read_to_string(&file_path)
        .map_err(|e| format!("cannot read '{}': {}", file_path, e))?;
    let tokens =
        briev_compiler::lexer::tokenize(&source).map_err(|e| format!("lex failed: {}", e))?;
    let mut parser = briev_compiler::parser::Parser::new(tokens, &source);
    let items = parser
        .parse_program()
        .map_err(|e| format!("parse failed: {}", e))?;
    // Resolve imports so stdlib/saltpetre callables participate in the
    // freshness/escape summaries (concat, get_env, face_param, ...).
    if stdlib_path.is_none() {
        if let Ok(home) = std::env::var("BRIEV_HOME") {
            stdlib_path = Some(std::path::PathBuf::from(home).join("lib"));
        }
    }
    let mut items = items;
    if let Some(sp) = &stdlib_path {
        // Same plugin factory as the build pipeline: without it the prelude
        // plugin does not inject, and prelude-defined helpers (fresh_string,
        // coll_destroy, ...) resolve as unknown callables in the census.
        let config_dir = std::env::var("BRIEV_HOME")
            .ok()
            .map(|h| format!("{h}/config"));
        let opts = briev_compiler::pipeline::BuildOptions {
            stdlib_path: Some(sp.display().to_string()),
            config_dir,
            file_path: file_path.clone(),
            ..Default::default()
        };
        let mut resolver = briev_compiler::import_resolver::ImportResolver::new()
            .with_stdlib_path(Some(sp.clone()));
        resolver.plugin_factory = Some(briev_compiler::pipeline::module_plugin_factory(
            &opts, &file_path,
        ));
        items = resolver
            .resolve_imports(items, &std::path::PathBuf::from(&file_path))
            .map_err(|e| format!("import resolution failed: {}", e))?;
    }
    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
        let names: Vec<&str> = items
            .iter()
            .filter_map(|i| match i {
                briev_compiler::ast::TopLevel::Definition(d) => Some(d.name.as_str()),
                _ => None,
            })
            .collect();
        eprintln!(
            "[memcheck-dbg] defs={} fresh_string={} b64_char={} concat={}",
            names.len(),
            names.contains(&"fresh_string"),
            names.contains(&"b64_char"),
            names.contains(&"concat")
        );
    }
    // 2026-11-13: the prelude plugin stage (cast_lanes.bv injection) runs in
    // the build pipeline, not in bare resolve_imports. Inline cast_lanes
    // directly when absent so prelude-defined helpers participate in the
    // census instead of resolving as unknown calls.
    let has_fresh = items.iter().any(|i| {
        matches!(i,
        briev_compiler::ast::TopLevel::Definition(d) if d.name == "fresh_string")
    });
    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
        eprintln!("[inline-dbg] has_fresh={has_fresh} stdlib_path={stdlib_path:?}");
    }
    if !has_fresh {
        if let Some(sp) = &stdlib_path {
            let cl_path = sp.join("std/cast_lanes.bv");
            match std::fs::read_to_string(&cl_path) {
                Ok(cl_src) => {
                    let cl_tokens = briev_compiler::lexer::tokenize(&cl_src)
                        .map_err(|e| format!("lex failed (cast_lanes): {}", e))?;
                    let mut cl_parser = briev_compiler::parser::Parser::new(cl_tokens, &cl_src);
                    let cl_items = cl_parser
                        .parse_program()
                        .map_err(|e| format!("parse failed (cast_lanes): {}", e))?;
                    let n_cl = cl_items.len();
                    items.extend(cl_items);
                    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
                        eprintln!("[inline-dbg] cast_lanes inlined: {n_cl} items");
                    }
                }
                Err(e) => {
                    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
                        eprintln!("[inline-dbg] read failed: {e}");
                    }
                }
            }
        }
    }
    let report = briev_compiler::macros::memcheck::run_memcheck(&items);
    briev_compiler::macros::memcheck::print_memcheck(&report);

    // ── owned-storage tier (function-local String/List) ────────────────
    // Runs the real insert pass on a clone; the compiled program is
    // unaffected. Events group into releases / conservative drops /
    // undecided owners per the memory-decisions plan.
    let mut program = briev_compiler::hir::lower_program(&items);
    let universe = briev_compiler::type_universe::TypeUniverse::new();
    let graph = briev_compiler::casting::graph::CastingGraph::new();
    briev_compiler::hir::typing::annotate_types(&mut program, &universe, &graph);
    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
        let items_fresh = items
            .iter()
            .filter(|i| {
                matches!(i,
            briev_compiler::ast::TopLevel::Definition(d) if d.name == "fresh_string")
            })
            .count();
        let items_coll = items
            .iter()
            .filter(|i| {
                matches!(i,
            briev_compiler::ast::TopLevel::Definition(d) if d.name == "coll_destroy")
            })
            .count();
        eprintln!(
            "[owned-dbg] items fresh_string defs={items_fresh} coll_destroy defs={items_coll} total={}",
            items.len()
        );
    }
    let escapes = briev_compiler::analysis::allocation::summarize_escapes_pub(&items);
    // W3′ (2026-12-10): report frees of values the analysis PROVED escape. This
    // is report mode — the compile-error arm (Stage C of
    // plans/2026-12-10-w3-escape-hatch-veto.md) is enabled only once this census
    // has no false positives, so the flip is evidence-based rather than hopeful.
    let free_escapes = briev_compiler::analysis::allocation::free_of_escaping_allocs(&mut items);
    println!("=== memcheck — escape/free contradictions (W3′) ===");
    if free_escapes.is_empty() {
        println!("  none — no allocation is freed after the analysis proved it escapes");
    }
    for hit in &free_escapes {
        println!(
            "  {}: `{}` {} — the `Free#` is a use-after-free: the value outlives this scope",
            hit.function,
            hit.value,
            hit.escape.describe()
        );
    }
    if std::env::var("BRIEV_MEMCHECK_DEBUG").is_ok() {
        let names: Vec<String> = program.callables.iter().map(|c| c.name.clone()).collect();
        let fresh: Vec<_> = names.iter().filter(|n| n.contains("fresh")).collect();
        eprintln!(
            "[owned-dbg] post-lower callables={} fresh-names={fresh:?} has_fresh_string={}",
            names.len(),
            names.contains(&"fresh_string".to_string())
        );
    }
    let events = briev_compiler::hir::owned_storage::memcheck_owned(&program, &escapes);
    let mut releases = 0usize;
    let mut undecided: Vec<&briev_compiler::hir::owned_storage::OwnedEvent> = Vec::new();
    let mut drops: Vec<&briev_compiler::hir::owned_storage::OwnedEvent> = Vec::new();
    let mut statics: Vec<&briev_compiler::hir::owned_storage::OwnedEvent> = Vec::new();
    // 2026-12-11: a GAP is not a conservative drop. The pass believed the value
    // owned storage and the derivation could not name a releaser, so it skipped
    // the release. Reported separately and counted, so a corpus sweep can assert
    // ZERO instead of the gap hiding among the intentional leaks.
    let mut gaps: Vec<&briev_compiler::hir::owned_storage::OwnedEvent> = Vec::new();
    for e in &events {
        match &e.kind {
            briev_compiler::hir::owned_storage::OwnedEventKind::Release { .. } => releases += 1,
            briev_compiler::hir::owned_storage::OwnedEventKind::UndecidedInit(_) => {
                undecided.push(e)
            }
            briev_compiler::hir::owned_storage::OwnedEventKind::Static => statics.push(e),
            briev_compiler::hir::owned_storage::OwnedEventKind::GapNoKind => gaps.push(e),
            _ => drops.push(e),
        }
    }
    println!("=== memcheck — owned String/List locals ===");
    println!("  releases inserted: {releases}");
    println!(
        "  ownership gaps (owned but no named releaser): {}",
        gaps.len()
    );
    for e in &gaps {
        println!("    {} in {}", e.name, e.function);
    }
    if !undecided.is_empty() {
        println!(
            "  undecided owners ({}) — the pass could not prove freshness:",
            undecided.len()
        );
        for e in &undecided {
            let why = match &e.kind {
                briev_compiler::hir::owned_storage::OwnedEventKind::UndecidedInit(w) => w.as_str(),
                _ => "",
            };
            println!("    {} in {}: {why}", e.name, e.function);
        }
    }
    if !statics.is_empty() {
        println!(
            "  static-backed locals (no allocation, no owner): {}",
            statics.len()
        );
        for e in &statics {
            println!("    {} in {}", e.name, e.function);
        }
    }
    if !drops.is_empty() {
        println!(
            "  conservative drops (leaks by design, never unsound): {}",
            drops.len()
        );
        for e in &drops {
            let why = match &e.kind {
                briev_compiler::hir::owned_storage::OwnedEventKind::Alias => "aliased".to_string(),
                briev_compiler::hir::owned_storage::OwnedEventKind::EscapeCall(c) => {
                    format!("escapes via {c}")
                }
                briev_compiler::hir::owned_storage::OwnedEventKind::ConsumeCall(c) => {
                    format!("consumed by {c}")
                }
                briev_compiler::hir::owned_storage::OwnedEventKind::Kept => "keep".to_string(),
                briev_compiler::hir::owned_storage::OwnedEventKind::ExplicitFree => {
                    "explicit free".to_string()
                }
                briev_compiler::hir::owned_storage::OwnedEventKind::Store => {
                    "stored into state/collection".to_string()
                }
                briev_compiler::hir::owned_storage::OwnedEventKind::ReturnBorrow => {
                    "returned expression borrows it".to_string()
                }
                briev_compiler::hir::owned_storage::OwnedEventKind::Borrow => {
                    "borrow-shaped init (container storage)".to_string()
                }
                _ => "other".to_string(),
            };
            println!("    {} in {}: {why}", e.name, e.function);
        }
    }
    println!("=== end owned tier ===");
    if deny && !undecided.is_empty() {
        return Err(format!(
            "--deny-memory-ambiguity: {} undecided owner(s) (see the owned tier above)",
            undecided.len()
        ));
    }
    Ok(())
}

/// `brievc freshness` — stale-binary guard (INDEX.md quick win).
/// 2026-09-28: the baked-in configs (`include_str!` in config_tuning,
/// footprints, e_series, meta-vocab, stdlib splices) mean a `brievc` built
/// BEFORE a source/config edit silently compiles with the old behavior.
/// This command compares the binary's mtime against the newest mtime in
/// `src/` and `config/` (the two `include_str!` trees) and reports the
/// offending file. Exit 0 = fresh, 1 = stale (rebuild required).
pub(crate) fn run_freshness_check() -> Result<(), String> {
    let bin =
        std::env::current_exe().map_err(|e| format!("cannot resolve current executable: {}", e))?;
    let bin_mtime = std::fs::metadata(&bin)
        .and_then(|m| m.modified())
        .map_err(|e| format!("cannot stat {}: {}", bin.display(), e))?;
    let bsec = bin_mtime
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let mut newest: Option<(i64, std::path::PathBuf)> = None;
    // Scan the compiler's OWN tree, never the caller's working directory:
    // resolving from cwd compared a consumer project's sources against this
    // binary and called the consumer's files stale.
    let resource_root = briev_compiler::resource_root();
    for dir in ["src", "config"] {
        let root = resource_root.join(dir);
        let root = root.as_path();
        if !root.exists() {
            continue;
        }
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for entry in rd.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let ext = match p.extension().and_then(|e| e.to_str()) {
                    Some(e) => e,
                    None => continue,
                };
                if !matches!(ext, "rs" | "dbvl" | "dbv" | "toml" | "bv") {
                    continue;
                }
                let Ok(m) = entry.metadata() else { continue };
                let Ok(t) = m.modified() else { continue };
                let tsec = t
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                if tsec > bsec {
                    match newest {
                        None => newest = Some((tsec, p)),
                        Some((nt, _)) if tsec > nt => newest = Some((tsec, p)),
                        Some(_) => {}
                    }
                }
            }
        }
    }
    match newest {
        // Return rather than exit: the build path (C6) calls this to WARN, and
        // exiting here aborted a consumer's compile. The CLI still fails the
        // command because `main` maps Err to a non-zero exit.
        Some((_, p)) => {
            return Err(format!(
                "STALE: {} is newer than {} — run `cargo build --release` before trusting brievc",
                p.display(),
                bin.display()
            ));
        }
        None => println!("fresh: {} is up to date with src/ + config/", bin.display()),
    }
    Ok(())
}

fn run_audit_cmd(args: &[String]) -> Result<(), String> {
    let source_file = args.first().map(|s| s.as_str());
    let results = briev_compiler::macros::audit::run_audit(source_file)?;
    briev_compiler::macros::audit::print_audit(&results);
    Ok(())
}

/// `brievc ownership <file.bv>` — audit report of every FFI boundary's
/// ownership class (value / owned / zero-copy / borrowed / zero-cost).
/// 2026-08-31 (boundary ownership plan §5): the compiler's view of each
/// export/frgn parameter and return — is this boundary copy-free, and why.
fn run_ownership_cmd(args: &[String]) -> Result<(), String> {
    let file_path = args.first().ok_or("usage: brievc ownership <file.bv>")?;
    let source = std::fs::read_to_string(file_path)
        .map_err(|e| format!("cannot read '{}': {}", file_path, e))?;
    let (items, universe) = briev_compiler::library::parse_and_check(file_path, &source)?;
    let ownership = briev_compiler::analysis::boundary_ownership::compute_boundary_ownership(
        &items,
        Some(&universe),
        &|_| None,
    );

    println!("== Boundary ownership: {}", file_path);
    let mut export_names: Vec<&String> = ownership.exports.keys().collect();
    export_names.sort();
    for name in export_names {
        let e = &ownership.exports[name];
        let params: Vec<String> = e.params.iter().map(|o| o.as_str().to_string()).collect();
        let ret = e
            .ret
            .map(|o| o.as_str().to_string())
            .unwrap_or_else(|| "void".to_string());
        println!(
            "  export {:<24} params: [{}]  return: {}",
            name,
            params.join(", "),
            ret
        );
    }
    let mut frgn_names: Vec<&String> = ownership.frgns.keys().collect();
    frgn_names.sort();
    for name in frgn_names {
        let e = &ownership.frgns[name];
        let params: Vec<String> = e.params.iter().map(|o| o.as_str().to_string()).collect();
        let ret = e
            .ret
            .map(|o| o.as_str().to_string())
            .unwrap_or_else(|| "void".to_string());
        println!(
            "  frgn   {:<24} params: [{}]  return: {}",
            name,
            params.join(", "),
            ret
        );
    }
    Ok(())
}

/// `brievc registry {add,list,remove}` — manage the compiler registry.
/// 2026-07-26: Phase 1f — Per-user registry directory.
fn run_registry(args: &[String]) -> Result<(), String> {
    let sub = args.first().ok_or("expected 'add', 'list', or 'remove'")?;
    match sub.as_str() {
        "add" => {
            let path = args
                .get(1)
                .ok_or("missing path argument for 'registry add'")?;
            let source = std::path::Path::new(path);
            let name = args
                .get(2)
                .and_then(|s| {
                    if s.starts_with("--name=") {
                        Some(&s[7..])
                    } else {
                        None
                    }
                })
                .or_else(|| source.file_stem().and_then(|s| s.to_str()))
                .ok_or("could not infer registry name from path; use --name=<name>")?;
            briev_compiler::registry::add(source, name)?;
            Ok(())
        }
        "list" => {
            let entries = briev_compiler::registry::list()?;
            if entries.is_empty() {
                println!("(registry is empty)");
            } else {
                println!("{:<30} {:<15} {:>10}", "Name", "Type", "Size");
                println!("{:-<30} {:-<15} {:-<10}", "", "", "");
                for (name, kind, size) in &entries {
                    let size_str = if *size > 0 {
                        if *size > 1024 {
                            format!("{}k", size / 1024)
                        } else {
                            format!("{}b", size)
                        }
                    } else {
                        "-".to_string()
                    };
                    println!("{:<30} {:<15} {:>10}", name, kind, size_str);
                }
            }
            Ok(())
        }
        "remove" => {
            let name = args
                .get(1)
                .ok_or("missing name argument for 'registry remove'")?;
            briev_compiler::registry::remove(name)?;
            Ok(())
        }
        _ => Err(format!(
            "unknown registry subcommand '{}'. Use 'add', 'list', or 'remove'",
            sub
        )),
    }
}

/// `briev-compiler register <name>` — register a project/target schema.
/// 2026-07-15: Phase 7 — Stub implementation.
fn run_register(_args: &[String]) -> Result<(), String> {
    eprintln!("register: not yet implemented — schema registration is a future feature");
    Ok(())
}

fn run_derive(args: &[String]) -> Result<(), String> {
    let (config, positional) = briev_compiler::derive::parse_derive_flags(args)?;
    let file_path = positional.first().ok_or("missing file argument\nusage: briev derive [--stochastic] [--iterations N] [--temperature T] [--enumerative-depth N] <file.bv>")?;
    briev_compiler::derive::handle_derive_command(&config, file_path)
}

fn run_accept(args: &[String]) -> Result<(), String> {
    let use_opt = args.iter().any(|a| a == "--opt");
    let file_path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .ok_or("missing file argument\nusage: briev accept [--opt] <file.bv>")?;
    briev_compiler::derive::handle_accept_command(file_path, use_opt)
}

/// Load TargetConfig with optional --config-dir override.
/// 2026-07-16: P1 — Respects runtime config directory when set.
fn load_target_config(config_dir: Option<&str>) -> TargetConfig {
    match config_dir {
        Some(dir) => {
            match briev_compiler::dbriev::config_db::resolve_config_file(
                std::path::Path::new(dir),
                "targets",
            ) {
                Some(path) => TargetConfig::load_from(&path).unwrap_or_else(|e| {
                    eprintln!(
                        "warning: cannot load '{}': {} — using baked fallback",
                        path.display(),
                        e
                    );
                    TargetConfig::load()
                }),
                None => {
                    eprintln!(
                        "warning: no targets config found in '{}' — using baked fallback",
                        dir
                    );
                    TargetConfig::load()
                }
            }
        }
        None => TargetConfig::load(),
    }
}

/// `briev doc <file.bv>` — generate HTML documentation.
fn run_doc(args: &[String]) -> Result<(), String> {
    let file_path = args.first().ok_or("usage: briev doc <file.bv>")?;
    briev_compiler::doc::generate_doc(file_path)
}

/// `briev-compiler config <subcommand>` — manage config profiles.
/// Subcommands: list, show, set <name>, init <name>
fn run_config(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(|s| s.as_str()).unwrap_or("show");
    match sub {
        "list" => {
            let profiles = briev_compiler::config_resolver::list_profiles()?;
            if profiles.is_empty() {
                println!("no profiles configured");
            } else {
                println!("available profiles:");
                for p in &profiles {
                    println!("  {}", p);
                }
            }
            Ok(())
        }
        "show" => briev_compiler::config_resolver::show_active_profile(),
        "set" => {
            let name = args
                .get(1)
                .ok_or("usage: briev-compiler config set <profile-name>")?;
            briev_compiler::config_resolver::set_active_profile(name)
        }
        "init" => {
            let name = args
                .get(1)
                .ok_or("usage: briev-compiler config init <profile-name>")?;
            briev_compiler::config_resolver::init_profile(name)
        }
        _ => Err(format!(
            "unknown config subcommand '{}'. Use: list, show, set <name>, init <name>",
            sub
        )),
    }
}

/// `briev export <file.bv> <language> [--out <dir>]`
/// 2026-07-22: Generate a GLUE bridge for the target language.
/// `brievc render <lang> [--check]` — write (or verify) the generated boundary
/// protocols for one language adapter.
fn run_render(args: &[String]) -> Result<(), String> {
    let mut lang: Option<String> = None;
    let mut check = false;
    for arg in args {
        if arg == "--check" {
            check = true;
        } else if lang.is_none() {
            lang = Some(arg.clone());
        } else {
            return Err(format!("render: unexpected argument `{arg}`"));
        }
    }
    let lang = lang.ok_or_else(|| "render: usage `brievc render <lang> [--check]`".to_string())?;
    let target = briev_compiler::glue::config::load_glue_language(&lang)?;
    let descriptor = format!("lib/glue/{lang}/glue.dbv");
    let out = std::path::PathBuf::from(format!("lib/glue/{lang}/protocols.bv"));
    let fresh =
        briev_compiler::glue::generator::render_and_write(&target, &descriptor, &out, check)?;
    if check {
        println!("render: {lang} protocols fresh");
    } else if fresh {
        println!("render: {lang} protocols already up to date");
    } else {
        println!("render: wrote {}", out.display());
    }
    Ok(())
}

fn run_export(args: &[String]) -> Result<(), String> {
    let file_path = args
        .first()
        .ok_or("usage: briev export <file.bv> <language> [--out <dir>]")?;
    let language = args
        .get(1)
        .ok_or("usage: briev export <file.bv> <language> [--out <dir>]")?;
    let mut out_dir = ".".to_string();
    let mut i = 2;
    while i < args.len() {
        if args[i] == "--out" {
            out_dir = args
                .get(i + 1)
                .ok_or("--out requires a directory argument")?
                .clone();
            i += 2;
        } else {
            return Err(format!("unknown flag: {}", args[i]));
        }
    }
    briev_compiler::glue::export::run_export_cli(file_path, language, &out_dir)
}

/// `briev extension <file.bv> <language> [--out <dir>]` — build a native
/// host-language extension module (e.g. a CPython C-extension, no ctypes).
fn run_extension(args: &[String]) -> Result<(), String> {
    let file_path = args
        .first()
        .ok_or("usage: briev extension <file.bv> <language> [--out <dir>]")?;
    let language = args
        .get(1)
        .ok_or("usage: briev extension <file.bv> <language> [--out <dir>]")?;
    let mut out_dir = ".".to_string();
    let mut i = 2;
    while i < args.len() {
        if args[i] == "--out" {
            out_dir = args
                .get(i + 1)
                .ok_or("--out requires a directory argument")?
                .clone();
            i += 2;
        } else {
            return Err(format!("unknown flag: {}", args[i]));
        }
    }
    briev_compiler::glue::export::run_extension_cli(file_path, language, &out_dir)
}

/// `briev bindings <file.bv> <language> [--out <dir>]` — render only the
/// language's config-driven bindings templates (e.g. briev_types.h).
fn run_bindings(args: &[String]) -> Result<(), String> {
    let file_path = args
        .first()
        .ok_or("usage: briev bindings <file.bv> <language> [--out <dir>]")?;
    let language = args
        .get(1)
        .ok_or("usage: briev bindings <file.bv> <language> [--out <dir>]")?;
    let mut out_dir = ".".to_string();
    let mut i = 2;
    while i < args.len() {
        if args[i] == "--out" {
            out_dir = args
                .get(i + 1)
                .ok_or("--out requires a directory argument")?
                .clone();
            i += 2;
        } else {
            return Err(format!("unknown flag: {}", args[i]));
        }
    }
    briev_compiler::glue::export::run_bindings_cli(file_path, language, &out_dir)
}

/// Link a generated GPU runner or analyze a foreign library for declarations.
fn run_link(args: &[String]) -> Result<(), String> {
    let usage = "usage: brievc link <program_runner.c|library.so/a/o>";
    let input = args.first().ok_or(usage)?;
    let path = std::path::Path::new(input);
    if input.ends_with("_runner.c") {
        if args.len() != 1 {
            return Err(usage.into());
        }
        let binary = compile::link_accel_runner(path)?;
        println!("wrote {}", binary.display());
        return Ok(());
    }
    let result = briev_compiler::glue::link::analyze_library(path)?;
    briev_compiler::glue::link::print_link_summary(&result);
    let bridge_bv = briev_compiler::glue::link::generate_bridge_bv(&result);
    println!("{}", bridge_bv);
    Ok(())
}

/// 2026-10-06 (package/module v0, folio): the nearest `folio.toml`.
fn project_manifest_path() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("cannot determine cwd: {e}"))?;
    briev_compiler::manifest::find_manifest(&cwd)
        .ok_or_else(|| "no folio.toml found in this directory or any parent".to_string())
}

/// `brievc update` — refresh unpinned git deps and rewrite `folio.lock`.
fn run_update() -> Result<(), String> {
    let path = project_manifest_path()?;
    let manifest = briev_compiler::manifest::Manifest::load(&path).map_err(|e| e.to_string())?;
    let root = path.parent().unwrap_or(Path::new("."));
    let deps = briev_compiler::packages::resolve_dependencies(
        &manifest,
        root,
        briev_compiler::packages::ResolveMode::Update,
    )
    .map_err(|e| e.to_string())?;
    let git = deps.iter().filter(|d| d.rev.is_some()).count();
    println!(
        "updated {} dependencies ({git} git) — wrote folio.lock",
        deps.len()
    );
    Ok(())
}

/// Flags for `brievc add`.
struct AddFlags {
    git: Option<String>,
    path: Option<String>,
    tag: Option<String>,
    rev: Option<String>,
    branch: Option<String>,
}

fn parse_add_flags(args: &[String]) -> Result<AddFlags, String> {
    let mut f = AddFlags {
        git: None,
        path: None,
        tag: None,
        rev: None,
        branch: None,
    };
    let mut i = 1;
    while i < args.len() {
        let next = args.get(i + 1).cloned();
        match args[i].as_str() {
            "--git" => f.git = Some(next.ok_or("--git needs a URL")?),
            "--path" => f.path = Some(next.ok_or("--path needs a directory")?),
            "--tag" => f.tag = Some(next.ok_or("--tag needs a ref")?),
            "--rev" => f.rev = Some(next.ok_or("--rev needs a commit")?),
            "--branch" => f.branch = Some(next.ok_or("--branch needs a name")?),
            other => return Err(format!("unknown argument '{other}'")),
        }
        i += 2;
    }
    Ok(f)
}

/// `brievc add <name> --git <url> [--tag|--rev|--branch <r>] | --path <dir>`
fn run_add(args: &[String]) -> Result<(), String> {
    let name = args
        .first()
        .ok_or("usage: brievc add <name> --git <url> [--tag|--rev|--branch <r>] | --path <dir>")?;
    let flags = parse_add_flags(args)?;
    let dep = match (flags.git, flags.path) {
        (Some(url), None) => {
            briev_compiler::manifest::Dependency::Git(briev_compiler::manifest::GitDependency {
                git: url,
                rev: flags.rev,
                tag: flags.tag,
                branch: flags.branch,
            })
        }
        (None, Some(p)) => {
            briev_compiler::manifest::Dependency::Path(briev_compiler::manifest::PathDependency {
                path: PathBuf::from(p),
            })
        }
        _ => return Err("specify exactly one of --git <url> or --path <dir>".to_string()),
    };

    let cwd = std::env::current_dir().map_err(|e| format!("cannot determine cwd: {e}"))?;
    let path =
        briev_compiler::manifest::find_manifest(&cwd).unwrap_or_else(|| cwd.join("folio.toml"));
    let mut manifest = if path.exists() {
        briev_compiler::manifest::Manifest::load(&path).map_err(|e| e.to_string())?
    } else {
        briev_compiler::manifest::create_default_manifest(&path).map_err(|e| e.to_string())?
    };
    manifest.add_dependency(name.clone(), dep);
    manifest.save(&path).map_err(|e| e.to_string())?;
    let root = path.parent().unwrap_or(Path::new("."));
    briev_compiler::packages::resolve_dependencies(
        &manifest,
        root,
        briev_compiler::packages::ResolveMode::Build,
    )
    .map_err(|e| e.to_string())?;
    println!("added '{name}' to {}", path.display());
    Ok(())
}

/// `brievc remove <name>`
fn run_remove(args: &[String]) -> Result<(), String> {
    let name = args.first().ok_or("usage: brievc remove <name>")?;
    let path = project_manifest_path()?;
    let mut manifest =
        briev_compiler::manifest::Manifest::load(&path).map_err(|e| e.to_string())?;
    if manifest.remove_dependency(name).is_none() {
        return Err(format!(
            "'{name}' is not a dependency in {}",
            path.display()
        ));
    }
    manifest.save(&path).map_err(|e| e.to_string())?;
    let root = path.parent().unwrap_or(Path::new("."));
    briev_compiler::packages::resolve_dependencies(
        &manifest,
        root,
        briev_compiler::packages::ResolveMode::Build,
    )
    .map_err(|e| e.to_string())?;
    println!("removed '{name}'");
    Ok(())
}

fn run_init(name: Option<&str>) -> Result<(), String> {
    let name = name.unwrap_or("my_project");
    let dir = Path::new(name);
    std::fs::create_dir_all(dir.join("src"))
        .map_err(|e| format!("cannot create project: {}", e))?;
    // 2026-10-06 (package/module v0, folio): scaffold a folio.toml and a
    // RUNNABLE entry. The old `defn main` was never an entry (the backend
    // filters a Briev defn named `main`, llvm/mod.rs:5380) and built to an
    // empty program. The entry uses `beginprogram` (SPEC §11.5.1) — no
    // compiler-special-cased `Main`.
    let folio =
        format!("[project]\nname = \"{name}\"\nversion = \"0.1.0\"\nentry = \"src/main.bv\"\n");
    std::fs::write(dir.join("folio.toml"), folio)
        .map_err(|e| format!("cannot write folio.toml: {}", e))?;
    let main_bv =
        "node entry [beginprogram][true] {\n    println!(\"Hello, Briev!\");\n    term;\n};\n";
    std::fs::write(dir.join("src").join("main.bv"), main_bv)
        .map_err(|e| format!("cannot write main.bv: {}", e))?;
    println!("Created project '{name}'");
    println!("  next: cd {name} && brievc run src/main.bv");
    Ok(())
}

/// `briev install-highlighter [--vsix-only]`
/// 2026-07-25: Build & install the VS Code / VSCodium syntax highlighter .vsix.
/// Detects the highlighter directory relative to the executable or CWD.
/// Detects `codium` or `code` CLI for automatic installation.
/// --vsix-only: just build the .vsix, don't install.
fn run_install_highlighter(args: &[String]) -> Result<(), String> {
    let mut vsix_only = false;
    for arg in args {
        if arg == "--vsix-only" {
            vsix_only = true;
        }
    }

    // Find the syntax-highlighter directory.
    // Strategy: check executable-relative first, then CWD, then parent of CWD.
    let hl_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let mut p = exe.clone();
            p.pop(); // target/release/ or target/debug/
            p.pop(); // target/
            p.pop(); // project root
            p.push("syntax-highlighter");
            if p.join("package.json").exists() {
                Some(p)
            } else {
                None
            }
        })
        .or_else(|| {
            let cwd = std::env::current_dir().ok()?;
            let candidates = vec![
                cwd.join("syntax-highlighter"),
                cwd.clone(),
                cwd.parent()?.join("syntax-highlighter"),
            ];
            candidates
                .into_iter()
                .find(|p| p.join("package.json").exists())
        })
        .ok_or_else(|| {
            "cannot find syntax-highlighter/ directory (looked relative to executable and CWD)"
                .to_string()
        })?;

    eprintln!("Building highlighter .vsix in: {}", hl_dir.display());

    // Run `npx vsce package` (or plain `vsce` if on PATH)
    let vsce_cmd = if std::process::Command::new("vsce")
        .arg("--version")
        .output()
        .is_ok()
    {
        "vsce"
    } else {
        "npx"
    };
    let mut cmd = std::process::Command::new(vsce_cmd);
    if vsce_cmd == "npx" {
        cmd.args(["--yes", "vsce", "package"]);
    } else {
        cmd.arg("package");
    }
    cmd.current_dir(&hl_dir);

    let status = cmd
        .status()
        .map_err(|e| format!("failed to run {}: {}", vsce_cmd, e))?;
    if !status.success() {
        return Err("vsce package failed — see output above".into());
    }

    // Find the generated .vsix
    let vsix_path = std::fs::read_dir(&hl_dir)
        .map_err(|e| format!("cannot read highlighter dir: {}", e))?
        .filter_map(|e| e.ok())
        .find(|e| e.path().extension().map(|x| x == "vsix").unwrap_or(false))
        .map(|e| e.path())
        .ok_or_else(|| "no .vsix file found after build".to_string())?;

    eprintln!("Built: {}", vsix_path.display());

    if vsix_only {
        return Ok(());
    }

    // Detect editor CLI: prefer codium over code
    let editor = ["codium", "code", "code-insiders"]
        .into_iter()
        .find(|bin| {
            std::process::Command::new(bin)
                .arg("--version")
                .output()
                .is_ok()
        })
        .ok_or_else(|| {
            "no editor CLI found (tried: codium, code, code-insiders). ".to_string()
                + "Install the .vsix manually or use --vsix-only"
        })?;

    let status = std::process::Command::new(&editor)
        .args(["--install-extension", &vsix_path.to_string_lossy()])
        .status()
        .map_err(|e| format!("failed to run {}: {}", editor, e))?;

    if status.success() {
        eprintln!(
            "Installed highlighter via {} — restart the editor to apply.",
            editor
        );
    } else {
        return Err(format!("{} --install-extension failed", editor));
    }

    Ok(())
}

#[cfg(test)]
mod markdown_watch_tests {
    use super::*;

    #[test]
    fn markdown_change_selects_only_dependent_pages() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared.md");
        let unrelated = dir.path().join("unrelated.md");
        std::fs::write(&shared, "# Shared\n").unwrap();
        std::fs::write(&unrelated, "# Unrelated\n").unwrap();
        let pages = vec![
            ("a".to_string(), "a.rbv".to_string()),
            ("b".to_string(), "b.rbv".to_string()),
        ];
        let deps = HashMap::from([
            ("a".to_string(), vec![canonical_or_self(&shared)]),
            ("b".to_string(), vec![canonical_or_self(&unrelated)]),
        ]);
        let changed = vec![shared];
        assert_eq!(
            affected_page_keys(&changed, &pages, &deps),
            vec!["a".to_string()]
        );
    }

    #[test]
    fn rbv_change_selects_every_page() {
        let dir = tempfile::tempdir().unwrap();
        let changed = vec![dir.path().join("a.rbv")];
        let pages = vec![
            ("a".to_string(), "a.rbv".to_string()),
            ("b".to_string(), "b.rbv".to_string()),
        ];
        assert_eq!(
            affected_page_keys(&changed, &pages, &HashMap::new()),
            vec!["a".to_string(), "b".to_string()]
        );
    }
}
