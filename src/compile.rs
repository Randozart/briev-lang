// ── Compilation Pipeline ──────────────────────────────────────────────
// 2026-07-12: Phase 7 — Compile a Briev source file end-to-end.
// Pipeline: lex -> parse -> typecheck -> codegen -> output.
// 2026-07-14: Wire real LlvmBackend instead of stub codegen.
//             Add binary compilation via clang. Add --out / --optimize-budget flags.
// 2026-07-14: Plugin path — serialize to BEAST, run external plugins, deserialize.
// 2026-07-15: Phase 2 — Wire per-stage plugin dispatch into pipeline.
//             Front: on_ast after parse, Mid: on_ast after typecheck,
//             Post/Back: on_ir after codegen. Per-extension plugin selection
//             from config/targets.dbvl. System plugin discovery from
//             plugins/{front,mid,post,back}/.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use briev_compiler::abv_import::CompileAbv;
use briev_compiler::ast::{StageKind, TopLevel};
use briev_compiler::backend::llvm::LlvmBackend;
use briev_compiler::backend::spirv::runner::RunnerArtifact;
use briev_compiler::target::{get_extension, BackendKind};
use briev_compiler::type_universe::TypeUniverse;

/// Re-export the LLVM backend's TrgUnresolvedAction for CLI flag parsing.
/// 2026-07-15: Phase 7i — Defined in the backend to avoid circular deps.
pub use briev_compiler::backend::llvm::TrgUnresolvedAction;
// 2026-08-23 (Phase 10): frontend pipeline moved into the LIB so the sweep
// and library consumers run the real path.
use briev_compiler::pipeline::{
    beast_requested, compile_view, effective_view_html, emit_beast_snapshot, load_target_config,
    resolve_bind_routes, snapshot_base, view_external_roots, view_root_signals, CompiledView,
    ViewMountSpecs,
};
pub use briev_compiler::pipeline::{
    check_data_source, check_source, compile_to_typed, BeastFilter, BeastPosition, BeastStage,
    BuildOptions,
};

/// Pipeline stage at which to emit a BEAST snapshot or IR snapshot.
/// 2026-07-21: Expanded to granular stages matching the pipeline.
/// AST stages emit .beast files; IR stages emit .ir files.

/// Snapshot position relative to plugin execution.
/// 2026-07-23: Used by --emit-beast for pre/post plugin snapshots.

/// A BEAST snapshot filter: emit at a specific (stage, position) pair.
/// 2026-07-23: --emit-beast accepts stage.position (before/after) or plain stage (both).

/// Options parsed from the `briev-compiler build` CLI flags.

/// Compile a Briev source file: produce an executable binary (or `.ll` with `--llvm`).
/// 2026-07-25: Evaluate pending $let/$const compile-time variable initializers.
/// Called after both extract_inline_stage_blocks calls, before any stage blocks
/// execute. This ensures $let/$const values are available to all stage blocks.

/// 2026-07-25: Resolve comptime variable references in const initializers and
/// trg instance expressions. Replaces Expr::Identifier references to $let/$const
/// names with their evaluated NavValue literals before type checking / codegen.

/// 2026-07-25: Convert a NavValue to its corresponding Expr literal.

/// Normalize source text by file kind before lexing.
///
/// `.rbv` files carry `<view>`/`<style>` markup that must not reach the lexer.
/// The Briev parser consumes only extracted Briev source, while webstack output
/// still receives the extracted HTML/CSS payload.

/// 2026-08-11 (Phase 1 view wiring): compile the view markup with the
/// ViewCompiler — element IDs injected, b-* bindings extracted, directives
/// validated per SPEC 21.4 — and, for the `.s` strict profile, run the SRBV
/// view-state verification. Runs BEFORE codegen so the returned view-referenced
/// fields can protect state slots from dead-field elimination (the DOM consumes
/// them — observability-as-liveness).

/// 2026-08-11: the state fields a view actually references (root names of
/// directive signals). Cache-slots and dead-field elimination must keep them.

/// 2026-08-11 (Phase 2a2, SPEC 21.4): resolve `b-bind:value` input routes.
/// A field's route is the UNIQUE transaction whose write_set contains it (the
/// write-contract proof), and the JS marshalling category of that transaction's
/// SOLE parameter. Resolved from the transition graph — the same write sets
/// the webstack flush batch covers, so a resolved route is guaranteed to flush
/// back to the DOM. Returns field → Ok(route) or Err(reason):
/// - no writer → "no transaction writes '<field>'";
/// - multiple writers → "ambiguous — transactions ... write '<field>'";
/// - the sole writer takes no/several params → "transaction '<txn>' takes N
///   parameter(s); b-bind requires exactly one".

/// 2026-08-27 (cbv-HW plan Slice A): copy every `extern` cell's referenced
/// HDL source beside the output artifacts so verilator/Vivado link lines
/// resolve blackbox references without user setup. Missing file -> hard
/// error naming symbol + path.
pub fn copy_extern_companions(
    items: &[briev_compiler::ast::TopLevel],
    main_file: &str,
) -> Result<(), String> {
    let base_dir = std::path::Path::new(main_file)
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."));
    let base_out = main_file.strip_suffix(".bv").unwrap_or(main_file);
    for item in items {
        let briev_compiler::ast::TopLevel::Cell(c) = item else {
            continue;
        };
        let Some(rel) = &c.extern_source else {
            continue;
        };
        let src_path: std::path::PathBuf = base_dir.to_path_buf().join(rel);
        if !src_path.exists() {
            return Err(format!(
                "extern cell '{}' references '{}' which does not exist — \
                 create the HDL source or fix the path",
                c.name, rel
            ));
        }
        let fname = rel.rsplit('/').next().unwrap_or(rel);
        let dest = format!("{}.extern.{}", base_out, fname);
        std::fs::copy(&src_path, &dest)
            .map_err(|e| format!("cannot copy '{}': {}", src_path.display(), e))?;
        eprintln!("copied extern source: {}", dest);
    }
    Ok(())
}

/// `.abv` assumes GPU (2026-08-31, plan abv-gpu-by-default B3): the
/// extension IS the accel intent. 2026-11-08 (attr plan): expressed as the
/// compiler mode (`--accel`), never as injected source metadata; an explicit
/// flag always wins at the call site.
fn abv_accel_default(file_path: &str) -> Option<briev_compiler::analysis::accel::AccelMode> {
    (get_extension(file_path) == ".abv")
        .then_some(briev_compiler::analysis::accel::AccelMode::TryAll)
}

/// 2026-10-07 (host-boundary decision record, D7): read the web host
/// module(s) named by `frgn ... from "<path>.js"` and concatenate their
/// source for inlining into the generated shim. Paths resolve like imports:
/// `<resource_root>/lib/<path>`, then `<resource_root>/<path>`, then as-is.
fn read_web_host_modules(decls: &[briev_compiler::ast::ForeignBinding]) -> Result<String, String> {
    let mut paths: Vec<String> = decls
        .iter()
        .filter_map(|fb| match &fb.from {
            briev_compiler::ast::FromSpec::Literal(p) => Some(p.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    paths.sort();
    paths.dedup();
    let mut out = String::new();
    for rel in paths {
        let path = resolve_web_host_path(&rel).ok_or_else(|| {
            format!(
                "web host module '{}' not found (referenced by a `frgn ... from` clause)",
                rel
            )
        })?;
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read web host module '{}': {}", path.display(), e))?;
        out.push_str(&content);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    Ok(out)
}

/// Resolve a `frgn ... from "<path>.js"` host-module path like an import:
/// stdlib-relative (`<root>/lib/<path>`), then compiler-root-relative, then
/// as-is.
fn resolve_web_host_path(rel: &str) -> Option<std::path::PathBuf> {
    let root = briev_compiler::resource_root();
    for cand in [
        root.join("lib").join(rel),
        root.join(rel),
        std::path::PathBuf::from(rel),
    ] {
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

pub fn check_source_with_options(
    file_path: &str,
    source: &str,
    stdlib_path: Option<String>,
) -> Result<(), String> {
    let opts = BuildOptions {
        file_path: file_path.to_string(),
        stdlib_path: stdlib_path.clone(),
        ..Default::default()
    };
    briev_compiler::pipeline::check_source_with_abv(
        file_path,
        source,
        stdlib_path,
        Some(abv_compiler(opts, true)),
    )
}

fn validate_abv_host(host: &BuildOptions) -> Result<(), String> {
    let triple = host.triple_override.clone().or_else(|| {
        load_target_config(host)
            .lookup(".bv")
            .and_then(|entry| entry.target_triple.clone())
    });
    let native = cfg!(all(target_os = "linux", target_arch = "x86_64"))
        && triple
            .as_deref()
            .is_none_or(|t| t.starts_with("x86_64-") && t.contains("linux"));
    let executable = matches!(
        (
            host.backend,
            host.int_bits,
            host.raw_bin,
            host.shared,
            host.library_mode
        ),
        (BackendKind::Llvm, 64, false, false, false)
    );
    let source = Path::new(&host.file_path);
    if !native
        || !executable
        || get_extension(&host.file_path) != ".bv"
        || briev_compiler::conformance::is_bare(source)
    {
        return Err("accelerated imports require a native x86-64 Linux Briev executable".into());
    }
    Ok(())
}

fn abv_compiler(host: BuildOptions, check: bool) -> Box<CompileAbv> {
    Box::new(move |path| {
        validate_abv_host(&host)?;
        let file_path = path
            .to_str()
            .ok_or("accelerated module path is not UTF-8")?;
        let source = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read accelerated module '{}': {e}", path.display()))?;
        let opts = BuildOptions {
            file_path: file_path.to_string(),
            backend: BackendKind::Spirv,
            stdlib_path: host.stdlib_path.clone(),
            config_dir: host.config_dir.clone(),
            no_stdlib: host.no_stdlib,
            explain_accel: host.explain_accel,
            disable_plugins: host.disable_plugins.clone(),
            enable_plugins: host.enable_plugins.clone(),
            allow_read: host.allow_read,
            allow_write: host.allow_write && !check,
            allow_run: host.allow_run && !check,
            allow_sys_query: host.allow_sys_query,
            allow_net: host.allow_net && !check,
            macro_budget: host.macro_budget,
            ..Default::default()
        };
        let mut artifact = None;
        briev_compiler::config_tuning::with_module_ir_lowering(|| {
            compile_program(file_path, &source, &opts, Some(&mut artifact), check, None)
        })
        .map_err(|e| format!("accelerated module '{}': {e}", path.display()))?;
        artifact.ok_or_else(|| format!("accelerated module '{}' emitted no runner", path.display()))
    })
}

/// Facts discovered while compiling a page that callers outside the compiler
/// need for incremental workflows. Markdown dependencies are canonical file
/// paths read by `b-markdown` during this build.
#[derive(Debug, Clone, Default)]
pub struct BuildReport {
    pub markdown_dependencies: Vec<PathBuf>,
}

/// Locate the exact source position of one view fragment inside its authored
/// RBV file. The parser trims section bodies; searching from the containing
/// declaration preserves the line/column of the first markup byte.
fn markdown_view_origin(
    file: &Path,
    source: &str,
    view_html: &str,
    search_from: usize,
    fallback_line: usize,
) -> briev_compiler::rbv::markdown::ViewOrigin {
    let offset = source
        .get(search_from..)
        .and_then(|tail| tail.find(view_html))
        .map(|found| search_from + found)
        .or_else(|| source.find(view_html))
        .unwrap_or(0);
    let line = 1 + source[..offset]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    let column = source[..offset]
        .rfind('\n')
        .map(|newline| source[newline + 1..offset].chars().count() + 1)
        .unwrap_or_else(|| source[..offset].chars().count() + 1);
    briev_compiler::rbv::markdown::ViewOrigin::new(
        file,
        if offset == 0 && !view_html.is_empty() {
            fallback_line
        } else {
            line
        },
        column,
    )
}

/// Protect every `b-markdown` element in the root view and in render
/// fragments before component expansion and `ViewCompiler` discovery.
fn protect_markdown_views(
    preprocessed: &mut briev_compiler::pipeline::PreprocessedSource,
    items: &mut [TopLevel],
    root_file: &str,
    root_source: &str,
    context: &mut briev_compiler::rbv::markdown::MarkdownContext,
) -> Result<(), String> {
    if let Some(root_view) = preprocessed.view_html.clone() {
        let origin = markdown_view_origin(Path::new(root_file), root_source, &root_view, 0, 1);
        preprocessed.view_html = Some(context.protect_html(&root_view, &origin)?);
    }
    for item in items.iter_mut() {
        let TopLevel::RenderBlock(render) = item else {
            continue;
        };
        if !render.view_html.contains("b-markdown") {
            continue;
        }
        let source_path = render
            .source_path
            .clone()
            .unwrap_or_else(|| PathBuf::from(root_file));
        let source = if source_path == Path::new(root_file) {
            root_source.to_string()
        } else {
            std::fs::read_to_string(&source_path).unwrap_or_default()
        };
        let search_from = render.span.map(|span| span.start).unwrap_or(0);
        let fallback_line = render.span.map(|span| span.line).unwrap_or(1);
        let origin = markdown_view_origin(
            &source_path,
            &source,
            &render.view_html,
            search_from,
            fallback_line,
        );
        render.view_html = context.protect_html(&render.view_html, &origin)?;
    }
    Ok(())
}

pub fn compile_source(file_path: &str, source: &str, opts: &BuildOptions) -> Result<(), String> {
    compile_program(file_path, source, opts, None, false, None)
}

pub fn compile_source_with_report(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
) -> Result<BuildReport, String> {
    let mut report = BuildReport::default();
    compile_program(file_path, source, opts, None, false, Some(&mut report))?;
    Ok(report)
}

fn emitting_llvm_ir(opts: &BuildOptions, extension: &str) -> bool {
    opts.emit_ir_only && opts.backend == BackendKind::Llvm && extension == ".ll"
}

/// Packaged targets write their artifacts during target generation.
fn write_text_output(backend: BackendKind, path: &str, output: &str) -> Result<(), String> {
    if matches!(
        backend,
        BackendKind::Spirv | BackendKind::Vm | BackendKind::Ptx
    ) {
        return Ok(());
    }
    if let Some(parent) = std::path::Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create output dir '{}': {e}", parent.display()))?;
    }
    std::fs::write(path, output).map_err(|e| format!("cannot write '{path}': {e}"))?;
    println!("wrote {path}");
    Ok(())
}

fn compile_program(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
    mut capture_abv: Option<&mut Option<RunnerArtifact>>,
    read_only: bool,
    mut build_report: Option<&mut BuildReport>,
) -> Result<(), String> {
    // 2026-12-24 (PE-0 proof-deficit census): diagnostic scope; inert unless
    // BRIEV_PROOF_CENSUS is set, and it never changes emitted IR.
    let _proof_census = briev_compiler::proof_census::scope();
    briev_compiler::plugin::env_plugin::clear_compile_env_reads();
    // 2026-09-14 (machine-entry plan): effective mechanism — CLI override,
    // else the target profile's row (keyed by triple, longest prefix).
    let check_isr_mechanism = opts
        .isr_mechanism
        .clone()
        .or_else(|| {
            briev_compiler::config_tuning::target_settings_for(
                opts.triple_override.as_deref().unwrap_or(""),
            )
            .isr_mechanism
        })
        .or_else(|| {
            briev_compiler::config_tuning::target_settings_for(&get_extension(&opts.file_path))
                .isr_mechanism
                .take()
        })
        .or_else(|| {
            load_target_config(opts)
                .lookup(&get_extension(&opts.file_path))
                .and_then(|e| e.target_triple.clone())
                .and_then(|t| briev_compiler::config_tuning::target_settings_for(&t).isr_mechanism)
        });
    let late_isr_mechanism = check_isr_mechanism.clone();
    struct PhaseEnd {
        enabled: bool,
        start: std::time::Instant,
    }
    impl Drop for PhaseEnd {
        fn drop(&mut self) {
            if self.enabled {
                eprintln!("write/verify: {} us", self.start.elapsed().as_micros());
            }
        }
    }
    let phase_timings = std::env::var("BRIEV_PHASE_TIMINGS").map_or(false, |value| value == "1");
    let mut phase_start = std::time::Instant::now();
    let mark_phase = |name: &str, start: &mut std::time::Instant| {
        if phase_timings {
            eprintln!("{name}: {} us", start.elapsed().as_micros());
        }
        *start = std::time::Instant::now();
    };
    // Keep the authored root text for view-origin diagnostics; `source` below
    // is the prelexed Briev-only text with RBV markup masked.
    let original_source = source.to_string();
    let prepared = briev_compiler::pipeline::prepare_frontend(
        file_path,
        source,
        opts,
        briev_compiler::pipeline::FrontendConfig {
            resolve_mode: if read_only {
                briev_compiler::packages::ResolveMode::Check
            } else {
                briev_compiler::packages::ResolveMode::Build
            },
            compile_abv: Some(abv_compiler(opts.clone(), read_only)),
            isr_mechanism: check_isr_mechanism,
            validate_bad_gpu_target: true,
            runs_late_ast_plugins: true,
        },
    )?;
    let briev_compiler::pipeline::PreparedFrontend {
        items,
        universe,
        plugins,
        resolver,
        mut preprocessed,
        source,
        pre_macro_items,
        root_facts,
        deferred_guard_lowering,
        elaborated_software_hold,
    } = prepared;
    let mut items = items;
    let mut universe = universe;
    let mut pm = plugins;
    let user_txns = root_facts.user_txns;
    let own_decl_names = root_facts.own_decl_names;
    let imported_decl_names = resolver.imported_decl_names();
    // 2026-12-29: audit and advisories inspect the same pre-rewrite revision.
    // End the borrow before the build rewrites below.
    let advisories = briev_compiler::analysis::advisories::Advisories::new(&items);
    emit_typed_hir_diagnostics(file_path, &items, advisories.program(), opts)?;

    // 2026-10-14 (fix/sbv-hardware-validator-gate): the `.sbv` (Silicon)
    // synthesizability gate — mirrors the `check`-path call in
    // src/pipeline.rs `parse_and_check` so acceptance never diverges between
    // `brievc check` and `brievc build`. See HardwareValidator::enforce_silicon.
    briev_compiler::hardware_validator::HardwareValidator::enforce_silicon(
        file_path, &items, &source,
    )?;
    let strict_profile = briev_compiler::conformance::is_strict(std::path::Path::new(file_path));
    {
        // 2026-08-22 (spec-conformance plan Phase 2): identifier casing advisory
        // (SPEC §4.1 — user-declared violations warn, never error).
        advisories.validate_termination_and_casing()?;
        // 2026-10-16 (term-semantics plan step 7): the state-purity probe —
        // observability as liveness. An effective-Void defn/txn whose body
        // has no observable effect (no FFI/intrinsic call, no state write,
        // no transitively-effectful call) is dead weight the reactor still
        // schedules; the author almost certainly meant something else. Born
        // composite via diagnostics::Block (what/why/fix); warn, never error.
        for b in advisories.purity() {
            eprintln!("{}", b.render().trim_end());
        }
    }
    drop(advisories);
    let write_strict_report = capture_abv.is_none();
    validate_strict_profile(file_path, &items, strict_profile, write_strict_report)?;
    validate_task_ownership_gates(&items, &universe, opts)?;
    apply_typed_rewrites(&mut items, &universe);
    validate_reactive_laws(&items, opts, opts.explain_causality)?;
    let late_validation = LateValidationContext {
        file_path,
        source: &source,
        opts,
        strict_profile,
        write_strict_report,
        elaborated_software_hold,
        isr_mechanism: late_isr_mechanism.as_deref(),
        own_decl_names: &own_decl_names,
        imported_decl_names: &imported_decl_names,
    };
    mark_phase("frontend", &mut phase_start);

    // ── Normalizer pass ───────────────────────────────────────────────
    // 2026-07-29: Pass int_bits for protocol-driven llvm_type resolution.
    let int_bits = opts.int_bits;
    normalize_for_backend(&mut items, &mut universe, opts.backend, int_bits)?;

    emit_beast_snapshot(
        file_path,
        BeastStage::Normalize,
        BeastPosition::Before,
        &items,
        &universe,
        opts,
    )?;
    if pm.run_ast_with_edits(StageKind::Normalized, &mut items, &mut universe)? {
        revalidate_after_late_stage(
            &late_validation,
            StageKind::Normalized,
            &mut items,
            &mut universe,
        )?;
    }
    emit_beast_snapshot(
        file_path,
        BeastStage::Normalize,
        BeastPosition::After,
        &items,
        &universe,
        opts,
    )?;

    validate_protocol_definitions(&items)?;
    validate_frgn_call_guards(&items)?;
    validate_contract_tautologies(&items)?;
    if opts.verify_bodies || strict_profile {
        verify_body_contracts(
            opts,
            &items,
            &universe,
            BodyVerifyOrigins {
                own: &own_decl_names,
                imported: &imported_decl_names,
            },
            true,
        )?;
    }
    validate_watchdogs_and_roundtrips(&items, &universe)?;

    emit_beast_snapshot(
        file_path,
        BeastStage::Verify,
        BeastPosition::Before,
        &items,
        &universe,
        opts,
    )?;
    if pm.run_ast_with_edits(StageKind::Verified, &mut items, &mut universe)? {
        revalidate_after_late_stage(
            &late_validation,
            StageKind::Verified,
            &mut items,
            &mut universe,
        )?;
    }
    emit_beast_snapshot(
        file_path,
        BeastStage::Verify,
        BeastPosition::After,
        &items,
        &universe,
        opts,
    )?;

    mark_phase("verification", &mut phase_start);

    // ── Slice narrowing ───────────────────────────────────────────────
    // 2026-07-26: Convert constant-bounds Expr::Slice to direct array access.
    briev_compiler::analysis::narrow_slice::narrow_slices(&mut items);

    validate_escape_frees(&mut items)?;

    let mut allocation_facts = analyze_allocation_and_threads(&mut items, opts)?;
    mark_phase("allocation", &mut phase_start);

    emit_beast_snapshot(
        file_path,
        BeastStage::Alloc,
        BeastPosition::Before,
        &items,
        &universe,
        opts,
    )?;
    if pm.run_ast_with_edits(StageKind::Allocated, &mut items, &mut universe)? {
        revalidate_after_late_stage(
            &late_validation,
            StageKind::Allocated,
            &mut items,
            &mut universe,
        )?;
        allocation_facts = analyze_allocation_and_threads(&mut items, opts)
            .map_err(|error| late_stage_error(StageKind::Allocated, file_path, error))?;
    }
    emit_beast_snapshot(
        file_path,
        BeastStage::Alloc,
        BeastPosition::After,
        &items,
        &universe,
        opts,
    )?;

    validate_dangling_pointers(&items)?;

    emit_beast_snapshot(
        file_path,
        BeastStage::Provenance,
        BeastPosition::Before,
        &items,
        &universe,
        opts,
    )?;
    if pm.run_ast_with_edits(StageKind::Provenanced, &mut items, &mut universe)? {
        revalidate_after_late_stage(
            &late_validation,
            StageKind::Provenanced,
            &mut items,
            &mut universe,
        )?;
        allocation_facts = analyze_allocation_and_threads(&mut items, opts)
            .map_err(|error| late_stage_error(StageKind::Provenanced, file_path, error))?;
        validate_dangling_pointers(&items)
            .map_err(|error| late_stage_error(StageKind::Provenanced, file_path, error))?;
    }
    emit_beast_snapshot(
        file_path,
        BeastStage::Provenance,
        BeastPosition::After,
        &items,
        &universe,
        opts,
    )?;
    if deferred_guard_lowering {
        // Allocation IDs belong to the body that will be emitted. Stamping
        // them again also covers calls removed by the final guard proof.
        briev_compiler::pipeline::check_types(
            &mut items,
            &universe,
            late_validation.isr_mechanism,
            file_path.ends_with(".ebv"),
        )?;
        allocation_facts = analyze_allocation_and_threads(&mut items, opts)?;
    }
    if opts.explain_thread {
        explain_thread_placement(&items, &allocation_facts.thread_plan);
    }
    emit_hir_snapshot(file_path, "prov", &items, opts)?;

    // 2026-07-16: P4 — Collect extra objects from ForeignBinding FromSpec paths
    // for linking into the final binary. 2026-09-22: a `bootstrap node`/
    // `bootstrap bad` on bare-metal is an authored entry — skip briev_rt
    // there too (the freestanding path drops it, but don't even compile it).
    let skip_briev_rt = briev_compiler::conformance::is_bare(std::path::Path::new(file_path))
        || has_bootstrap_entry(&items);
    if skip_briev_rt && resolver.accelerated_module.is_some() {
        return Err("accelerated imports require a hosted Linux executable; remove the bootstrap entry or the import".into());
    }
    let mut native_inputs = Vec::new();
    let mut extra_objects = if capture_abv.is_some() {
        Vec::new()
    } else {
        collect_extra_objects(
            &items,
            &resolver,
            skip_briev_rt,
            opts.safe_mode,
            &mut native_inputs,
        )?
    };

    // ── Frgn dispatch resolution ──────────────────────────────────────
    // 2026-07-22: Resolve each frgn declaration's dispatch strategy before
    // codegen. The backend receives the resolved strategies and does not
    // re-implement dispatch logic.
    let glue_targets =
        briev_compiler::glue::config::load_glue_config(opts.glue_config.as_deref().map(Path::new))?;
    let mut resolved_frgns: std::collections::HashMap<
        String,
        briev_compiler::analysis::frgn_dispatch::ResolvedFrgn,
    > = std::collections::HashMap::new();
    for item in &items {
        let briev_compiler::ast::TopLevel::ForeignBinding(fb) = item else {
            continue;
        };
        let ext = fb.from.extension().unwrap_or_default();
        let dispatch = briev_compiler::analysis::frgn_dispatch::resolve_single_frgn(
            fb,
            &ext,
            &glue_targets,
            opts.backend,
            Some(&universe),
        )?;
        // 2026-10-06 (web bridge ABI fix): key by the FOREIGN symbol — the
        // backend's `emit_frgn_call` looks up `resolved_frgns.get(&sig.name)`
        // where `sig.name` is the foreign name, and the declaration/shim use it
        // too. Keying by the Briev name missed every aliased frgn
        // (`frgn log(...) : console_log`).
        resolved_frgns.insert(fb.foreign_name.clone(), dispatch);
    }

    // 2026-07-26: Collect protocol library names from resolved frgns
    // for passing as -l<lib> flags to clang during linking.
    let mut protocol_libs: Vec<String> = resolved_frgns
        .values()
        .filter_map(|rf| {
            if let briev_compiler::analysis::frgn_dispatch::ResolvedFrgn::Inline {
                protocol_lib: Some(lib),
                ..
            } = rf
            {
                Some(lib.clone())
            } else {
                None
            }
        })
        .collect();

    // ── Layout optimization (frgn/export boundary) ─────────────────────
    // 2026-07-22: Propose adopting foreign type layouts to minimize
    // protocol transform costs. Only applies to bridge-path frgns.
    // This is additive — removing this pass does not affect correctness.
    let layout_changes = briev_compiler::analysis::layout_optimizer::optimize_layouts(
        &items,
        &universe,
        &resolved_frgns,
        &glue_targets,
    )?;
    for change in &layout_changes {
        briev_compiler::analysis::layout_optimizer::apply_layout_change(&mut items, change)?;
    }
    if !layout_changes.is_empty() {
        eprintln!(
            "layout optimizer: {} change(s) applied",
            layout_changes.len()
        );
    }

    // ── Diff mode / dry-run ─────────────────────────────────────────────
    // 2026-07-23: If --diff was specified, show what macros changed and exit
    // before codegen/writing. No output file is produced.
    if let Some(ref pre_macro) = pre_macro_items {
        let diff = briev_compiler::macros::diff::compute_diff(pre_macro, &items);
        if diff.is_empty() {
            println!("(no changes)");
        } else {
            println!("\n=== Macro Changes ({} change(s)) ===", diff.len());
            briev_compiler::macros::diff::print_diff(&diff);
            println!("=== End Macro Changes ===");
        }
        return Ok(());
    }

    // ── Derivation assertion verification (Phase B.0) ──────────────────
    // 2026-07-28: For every definition/txn that has BOTH a body and a
    // derivation block, evaluate each example through the interpreter and
    // compare to expected output. A mismatch is a fatal build error.
    {
        let mut interp = briev_compiler::interpreter::Interpreter::new();
        interp.load_program(&items);
        if let Err(errors) =
            briev_compiler::derive::verify_derivation_assertions(&items, &mut interp)
        {
            for e in &errors {
                eprintln!("error: derivation assertion: {}", e);
            }
            return Err("derivation assertion failed".to_string());
        }
    }

    // ── View compilation (webstack) ────────────────────────────────────
    // 2026-08-11 (Phase 1 view wiring): compile the view late enough that the
    // program is type-checked (SRBV is meaningful) but BEFORE codegen, so the
    // view-referenced fields protect their %State slots from dead-field
    // elimination. Output block below reuses the cached result.
    // 2026-08-11 (2b2 slice 2a): expand component instances first — each
    // `<Name />` mount gains its own instance-qualified state slots and txn
    // variants; the per-mount fragments drive the view compiler.
    let mut component_specs: std::collections::HashMap<
        String,
        Vec<briev_compiler::analysis::component_instances::MountSpec>,
    > = std::collections::HashMap::new();
    let mut component_initializers: std::collections::HashMap<String, briev_compiler::ast::Expr> =
        std::collections::HashMap::new();
    let mut instance_specs: std::collections::HashMap<
        String,
        briev_compiler::analysis::component_instances::MountSpec,
    > = std::collections::HashMap::new();
    let mut top_level_variants: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    let mut init_roots: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut markdown_context: Option<(briev_compiler::rbv::markdown::MarkdownContext, PathBuf)> =
        None;
    if opts.backend == BackendKind::Webstack {
        let markdown_output = determine_out_path(file_path, opts.out_dir.as_deref())?;
        let output_dir = Path::new(&markdown_output)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let mut context = briev_compiler::rbv::markdown::MarkdownContext::new();
        protect_markdown_views(
            &mut preprocessed,
            &mut items,
            file_path,
            &original_source,
            &mut context,
        )?;
        markdown_context = Some((context, output_dir));
        let view_html = effective_view_html(opts, &preprocessed, &items).unwrap_or_default();
        match briev_compiler::analysis::component_instances::expand_component_instances(
            &mut items,
            &view_html,
            Path::new(file_path),
        ) {
            Ok(plan) => {
                component_specs = plan.mounts;
                component_initializers = plan.initializers;
                instance_specs = plan.instance_specs;
                top_level_variants = plan.top_level_variants;
                init_roots = plan.init_roots;
            }
            Err(msg) => return Err(msg),
        }
    }
    let compiled_view: CompiledView = if opts.backend == BackendKind::Webstack {
        compile_view(
            file_path,
            &items,
            opts,
            &preprocessed,
            &ViewMountSpecs {
                pools: component_specs.clone(),
                instances: instance_specs.clone(),
                top_level_variants,
            },
        )?
    } else {
        CompiledView {
            bindings: Vec::new(),
            modified_html: None,
            collection_iterables: std::collections::HashSet::new(),
            collection_string_iterables: std::collections::HashSet::new(),
            collection_struct_iterables: std::collections::HashMap::new(),
            warnings: Vec::new(),
        }
    };
    let view_warnings = compiled_view.warnings.clone();
    let view_bindings = compiled_view.bindings.clone();
    let mut markdown_dependencies = Vec::new();
    let rendered_view_html = match (
        markdown_context.as_ref(),
        compiled_view.modified_html.as_ref(),
    ) {
        (Some((context, output_dir)), Some(html)) => {
            let rendered = context.render_pending(html, output_dir)?;
            markdown_dependencies = rendered.dependencies;
            Some(rendered.html)
        }
        _ => None,
    };
    if let Some(report) = build_report.as_deref_mut() {
        report.markdown_dependencies = markdown_dependencies;
    }
    let modified_view_html = rendered_view_html.or_else(|| compiled_view.modified_html.clone());
    let collection_iterables = compiled_view.collection_iterables.clone();
    let collection_string_iterables = compiled_view.collection_string_iterables.clone();
    let collection_struct_iterables = compiled_view.collection_struct_iterables.clone();
    let view_signals = view_root_signals(&view_bindings);
    mark_phase("glue/layout", &mut phase_start);
    // Every build-time AST mutation (including layout optimization and web
    // component expansion) has now happened. Build the checked semantic HIR
    // once for this final revision and hand that exact program to analysis.
    // A debug analysis re-lowers and rejects a mismatched handoff.
    let checked_hir = checked_emission_program(file_path, &items, &universe)?;
    pm.run_milestone(StageKind::Checked)?;
    mark_phase("checked_hir", &mut phase_start);

    // ── Code generation ───────────────────────────────────────────────
    // 2026-07-23: Check if any glue target requests native module init.
    let enable_module_init = glue_targets.values().any(|t| t.module_init);

    // 2026-08-10: real state layout captured from the webstack codegen path,
    // consumed by the GlueWebGenerator below (falls back to the hardcoded
    // stub when no webstack codegen ran, e.g. --emit-ir-only).
    let mut web_layout: Option<briev_compiler::glue::web_generator::StateLayout> = None;
    // 2026-08-11 (Phase 2a2): b-bind routes resolved during codegen from the
    // transition graph; surfaced here so unresolvable routes are hard errors.
    let mut bind_routes: Option<
        std::collections::HashMap<
            String,
            Result<briev_compiler::glue::web_generator::BindRoute, String>,
        >,
    > = None;

    let (codegen_output, ext) = codegen(
        &items,
        &mut universe,
        checked_hir,
        AbvCodegen {
            capture: capture_abv.as_deref_mut(),
            imported: resolver.accelerated_module.is_some(),
        },
        opts,
        allocation_facts.alloc_strategies,
        allocation_facts.needs_arena,
        allocation_facts.thread_plan,
        resolved_frgns,
        enable_module_init,
        &mut web_layout,
        &view_signals,
        &view_bindings,
        &collection_iterables,
        &mut bind_routes,
        &resolver.modules,
        &component_initializers,
        &init_roots,
    )?;
    pm.run_milestone(StageKind::Realized)?;
    mark_phase("codegen", &mut phase_start);
    let _write_verify_phase = PhaseEnd {
        enabled: phase_timings,
        start: phase_start,
    };
    if let Some(capture) = capture_abv {
        if capture.is_some() {
            pm.run_milestone(StageKind::Produced)?;
        }
        return Ok(());
    }

    // 2026-10-06 (BUGS.md:5698): a user-declared `txn` that liveness drops is
    // never called and never fired — without this the program compiles to an
    // empty binary and exits 0 silently. Diagnose, do not change semantics
    // (a plain `txn` is the callable form; only `node` is reactive). Liveness
    // is rebuilt here rather than threaded through `codegen` to avoid growing
    // that already-long parameter list.
    // 2026-10-07 (view-surface liveness): the rebuild must see the SAME
    // external roots codegen seeded (trigger txns + b-bind sole-writer
    // routes from the now-resolved `bind_routes`), or a view-bound txn
    // warns "never called or fired" while actually live.
    {
        let empty_routes = std::collections::HashMap::new();
        let routes = bind_routes.as_ref().unwrap_or(&empty_routes);
        let extra_roots = view_external_roots(&view_bindings, routes);
        let liveness = briev_compiler::analysis::defn_liveness::DefnLiveness::build_with_roots(
            &items,
            &extra_roots,
        );
        let warnings = if opts.backend == BackendKind::Electronics {
            use briev_compiler::analysis::defn_liveness as liveness_fn;
            liveness_fn::unfired_txn_warnings_without_bodyless_contracts(
                &items, &user_txns, &liveness,
            )
        } else {
            briev_compiler::analysis::defn_liveness::unfired_txn_warnings(
                &items, &user_txns, &liveness,
            )
        };
        for w in warnings {
            eprintln!("warning: {w}");
        }
    }

    // Codegen-stage IR snapshot: the real backend text.
    emit_ir_snapshot(
        file_path,
        BeastStage::Codegen,
        BeastPosition::After,
        &codegen_output,
        opts,
    )?;

    // ── Generated stage: IR text manipulation ──────────────────────────
    let mut output = codegen_output;
    pm.run_ir(StageKind::Generated, &mut output)?;
    // Apply final text edits before writing the artifact seen by downstream tools.
    pm.run_ir(StageKind::Optimized, &mut output)?;

    // ── Write output ──────────────────────────────────────────────────
    let out_path = determine_out_path(file_path, opts.out_dir.as_deref())?;
    let out_path = out_path.replace(".ll", ext);

    write_text_output(opts.backend, &out_path, &output)?;

    // ── Optimized stage: final IR validation ──────────────────────────
    emit_ir_snapshot(
        file_path,
        BeastStage::Optimize,
        BeastPosition::After,
        &output,
        opts,
    )?;

    // 2026-09-21: Compile `bad fn` bodies through the bad backend and
    // collect their .o files for linking. Each bad fn body is a standalone
    // .bad program compiled per-target; the LLVM IR references the symbols
    // via `declare`.
    let bad_triple = opts
        .triple_override
        .clone()
        .or_else(|| {
            load_target_config(opts)
                .lookup(&get_extension(&opts.file_path))
                .and_then(|e| e.target_triple.clone())
        })
        .unwrap_or_else(|| "x86_64-unknown-linux-gnu".to_string());
    let bad_fn_objects = compile_bad_fn_objects(
        &items,
        &bad_triple,
        &resolver.bad_imports,
        std::path::Path::new(file_path)
            .parent()
            .map(|p| p.to_path_buf()),
    )?;
    // 2026-09-22 (bootstrap-bad plan): bad fn .o files must link in the
    // FREESTANDING path too (a `bootstrap bad` entry lives there) — they
    // are kept separate from the frgn extra_objects (briev_rt etc.), which
    // the bare path correctly drops.
    extra_objects.extend(bad_fn_objects.clone());
    // The bootstrap entry symbol, if a `bootstrap bad` is declared — the
    // linker needs it as the process entry (no owned _start exists).
    let bootstrap_entry = opts.entry_override.clone().or_else(|| {
        items.iter().find_map(|i| match i {
            briev_compiler::ast::TopLevel::BadFn(bf) if bf.bootstrap => Some(bf.name.clone()),
            _ => None,
        })
    });

    // 2026-11-17 (issue #5): `brievc check --validate` stops here. The
    // frontend (parse_and_check), the normalizer, and the codegen have all
    // run; the emitted `.ll` is on disk at `out_path`. Validate it with
    // `opt -passes=verify` and return — no bad-fn objects, no clang link.
    // This is the seam the default `check` never reaches (it returns at
    // parse_and_check), which is why a frontend-legal program with invalid
    // IR could pass `check` but fail `build`.
    // 2026-11-18 (plan compiler-diagnostics-ir-verification): `--llvm` writes the
    // module and used to return 0 even when LLVM could not parse it. That is how
    // two codegen bugs in one session stayed invisible: the compile step reported
    // success on a module the toolchain rejects, and every downstream gate then
    // measured a program that cannot exist. Verify here too.
    if opts.verify_ir && emitting_llvm_ir(opts, ext) {
        verify_emitted_ir(&out_path)?;
    }

    if opts.validate_ir {
        verify_emitted_ir(&out_path)?;
        println!("OK (emitted IR verified)");
        return Ok(());
    }

    if !opts.emit_ir_only {
        let binary_base = out_path.strip_suffix(ext).unwrap_or(&out_path);
        // 2026-08-03: --library — package a static .a (+ PIC .so) instead of
        // a linked executable. The archive bundles the bridge .o and the
        // briev_rt runtime so a host links `-l<name>` standalone.
        if opts.library_mode && opts.backend == BackendKind::Llvm {
            // Merge CLI-provided extra_objects with ones collected from frgn
            // declarations (frgn .c/.cpp sources are auto-compiled to .o).
            let mut all_objects = opts.extra_objects.clone();
            all_objects.extend(extra_objects);
            append_reactor_trace_runtime(opts, &mut all_objects)?;
            all_objects.sort();
            all_objects.dedup();
            compile_ll_to_library(&out_path, binary_base, &all_objects)?;
            pm.publish_staged_artifacts()?;
            pm.run_milestone(StageKind::Produced)?;
            return Ok(());
        }
        let binary_path = if opts.shared {
            format!("{}.so", binary_base)
        } else {
            binary_base.to_string()
        };
        if opts.backend == BackendKind::Llvm || opts.backend == BackendKind::Gpu {
            // Merge CLI-provided extra_objects with ones collected from frgn
            // declarations (frgn .c/.cpp sources are auto-compiled to .o).
            // 2026-07-26: Deduplicate — multiple frgns may reference the same
            // .c source (e.g., briev_rt.c), producing identical cached .o paths.
            let mut all_objects = opts.extra_objects.clone();
            all_objects.extend(extra_objects);
            append_reactor_trace_runtime(opts, &mut all_objects)?;
            // 2026-09-21 (Family K): the accel orchestration is the Rust
            // staticlib (src/accel_rt.rs, built by build.rs alongside the
            // driver archive); --gc-sections drops it when the program has
            // no accel kernels.
            all_objects.sort();
            all_objects.dedup();
            collect_accel_link_inputs(
                Path::new(&out_path),
                &resolver,
                opts.no_link,
                &mut all_objects,
                &mut protocol_libs,
            )?;
            // 2026-09-22 (universal-bootstrapper plan): --no-link with
            // --raw-bin skips the link entirely — the flat image is
            // objcopy'd from the bootstrap bad .o directly (an MBR-style
            // .code16/.org 510 body cannot link in a 64-bit ELF).
            if !opts.no_link {
                let mut deps = crate::test_cache::Inputs::requested(opts, &resolver, native_inputs);
                compile_ll_to_binary(
                    &out_path,
                    &binary_path,
                    &mut deps,
                    LinkInputs {
                        extra_objects: &all_objects,
                        protocol_libs: &protocol_libs,
                        shared: opts.shared,
                        bad_objects: &bad_fn_objects,
                        bootstrap_entry: bootstrap_entry.as_deref(),
                        safe_mode: opts.safe_mode,
                        march_override: opts.march_override.as_deref(),
                    },
                )?;
                crate::test_cache::write_requested(deps, opts);
            }
        }
        // 2026-10-06 (install story, folio): `brievc run x.bv` executes the
        // linked binary. The .abv/SPIR-V path handles `--run` in-process above;
        // this is the native LLVM lane.
        if opts.run && opts.backend == BackendKind::Llvm && !opts.no_link {
            let status = std::process::Command::new(&binary_path)
                .status()
                .map_err(|e| format!("cannot run '{}': {e}", binary_path))?;
            if !status.success() {
                return Err(format!("program '{}' exited with {status}", binary_path));
            }
        }
        // 2026-09-22 (bootstrap-bad plan): --raw-bin extracts the flat
        // loadable image (objcopy -O binary) — the boot-sector / firmware
        // blob a bootloader would load from the linked ELF. With
        // --no-link, the source is the bootstrap bad .o (not a linked
        // binary).
        if opts.raw_bin && opts.backend == BackendKind::Llvm {
            let bin_img = format!("{binary_base}.bin");
            // llvm-objcopy is target-agnostic (handles thumb/riscv/aarch64
            // ELF); plain objcopy handles the host x86_64.
            let oc = if std::process::Command::new("llvm-objcopy")
                .arg("--version")
                .output()
                .ok()
                .map(|o| o.status.success())
                .unwrap_or(false)
            {
                "llvm-objcopy"
            } else {
                "objcopy"
            };
            // --no-link: flatten the bootstrap bad .o (the only code a
            // flat boot sector can carry). Else flatten the linked ELF.
            let src =
                if opts.no_link {
                    bad_fn_objects.first().ok_or_else(|| {
                    "no-link raw-bin needs a bootstrap bad .o - add a `bootstrap bad` to the \
                     program".to_string()
                })?
                .as_os_str()
                } else {
                    std::ffi::OsStr::new(&binary_path)
                };
            let status = std::process::Command::new(oc)
                .arg("-O")
                .arg("binary")
                .arg(src)
                .arg(&bin_img)
                .status()
                .map_err(|e| format!("cannot run `{oc}`: {e} - is binutils installed?"))?;
            if !status.success() {
                return Err(format!(
                    "objcopy failed to extract the flat image from `{}`",
                    src.to_string_lossy()
                ));
            }
            println!("wrote {bin_img}");
        }
        // 2026-07-26: Phase 5 — Compile LLVM IR to WASM binary for webstack backend.
        // Uses llc to compile the .ll (emitted with wasm32 target triple) to .wasm.
        // Skips C runtime linking — WASM modules are self-contained pure logic.
        if opts.backend == BackendKind::Webstack {
            let wasm_path = format!("{}.wasm", binary_base);
            // 2026-08-11 (Phase 2a3 fix): wasm-ld exports NOTHING by default
            // (`--no-entry` + no `--export`) — the generated module exported
            // only `memory`. The shim calls `exports.state_layout()` and
            // `exports["<txn>"]()` on flush/trigger/bind, all of which were
            // undefined → the page never initialized. Export every
            // transaction/definition (the reactive entry points) + the
            // state_layout table the shim reads at init.
            let mut exports: Vec<String> = items
                .iter()
                .filter_map(|item| match item {
                    // 2026-08-11 (Phase 2a3): a callable txn emits `@<name>`; a
                    // reactive txn emits `@txn_<name>`. Export both forms —
                    // wasm-ld ignores names without a matching symbol, and the
                    // shim's `_txn()` resolver tries both.
                    briev_compiler::ast::TopLevel::Transaction(t) => {
                        Some(vec![t.name.clone(), format!("txn_{}", t.name)])
                    }
                    briev_compiler::ast::TopLevel::Definition(d) => {
                        Some(vec![d.name.clone(), format!("txn_{}", d.name)])
                    }
                    _ => None,
                })
                .flatten()
                .collect();
            exports.push("state_layout".to_string());
            // 2026-08-12 (Iterable protocol, slice 4): the b-each snapshot
            // materializers — `__view_items_<field>()` per collection iterable.
            for field in &collection_iterables {
                exports.push(format!("__view_items_{}", field));
            }
            // 2026-08-12 (Iterable protocol, slice 4): the state-pointer + boot
            // + render-frame exports — the shim passes __briev_state_ptr() to
            // every txn export and ticks render_frame each frame.
            exports.push("__briev_state_ptr".to_string());
            exports.push("__web_boot".to_string());
            exports.push("render_frame".to_string());
            exports.sort_unstable();
            exports.dedup();
            compile_wasm(&out_path, &wasm_path, &exports)?;

            // 2026-07-26: Phase 6b — Write app.css from <style> block content.
            // 2026-10-06 (web bundling): bundle mode inlines the CSS into the
            // single HTML; only --split writes a sibling .css.
            let style_css = opts.style_css.as_ref().or(preprocessed.style_css.as_ref());
            if opts.split {
                if let Some(css) = style_css {
                    let css_path = format!("{}.css", binary_base);
                    std::fs::write(&css_path, css)
                        .map_err(|e| format!("cannot write '{}': {}", css_path, e))?;
                    println!("wrote {}", css_path);
                }
            }

            // 2026-08-11 (Phase 1 view wiring): the view was compiled BEFORE
            // codegen — bindings + ID-injected HTML cached in view_bindings /
            // modified_view_html / view_warnings (see the webstack arm above).
            // The injected IDs are load-bearing: the dom-shim's
            // getElementById(el) calls resolve against the MODIFIED html,
            // never the raw markup.

            for w in &view_warnings {
                eprintln!("warning: {}", w);
            }

            // 2026-08-11 (Phase 2a2, SPEC 21.4): every `b-bind:value` must
            // resolve to exactly one writer transaction (the write-contract
            // proof). Unresolvable routes are hard errors, never inert inputs.
            {
                let routes = bind_routes.as_ref();
                for binding in &view_bindings {
                    if let briev_compiler::view_compiler::Directive::Bind { target } =
                        &binding.directive
                    {
                        let (root, _) = briev_compiler::view_compiler::root_signal(target);
                        let resolution = routes
                            .and_then(|r| r.get(root))
                            .cloned()
                            .unwrap_or_else(|| {
                                Err(format!(
                                    "no transaction writes {} — b-bind:value needs a proven write contract (SPEC 21.4)",
                                    briev_compiler::pipeline::bind_route_label(
                                        root,
                                        &resolver.modules,
                                    )
                                ))
                            });
                        if let Err(reason) = resolution {
                            return Err(format!(
                                "{}: b-bind:value=\"{}\": {}",
                                file_path, target, reason
                            ));
                        }
                    }
                }
            }

            // 2026-10-07 (host-boundary decision record, D7): the web host
            // module(s). A `frgn ... from "<path>.js"` names a host file — the
            // FILE IS the host module: its source is inlined into the shim at
            // module scope, and the import stub calls the function by name. No
            // protocol hashword, no GLUE language target.
            let frgn_decls: Vec<briev_compiler::ast::ForeignBinding> = items
                .iter()
                .filter_map(|item| {
                    if let briev_compiler::ast::TopLevel::ForeignBinding(fb) = item {
                        if matches!(&fb.from,
                            briev_compiler::ast::FromSpec::Literal(p)
                            if p.extension().and_then(|e| e.to_str()) == Some("js"))
                        {
                            Some(fb.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                })
                .collect();
            let host_module_src = read_web_host_modules(&frgn_decls)?;
            // 2026-10-06 (web bundling): the shim source is captured here so
            // the default bundle can inline it.
            let mut web_shim_src: Option<String> = None;
            if !frgn_decls.is_empty() || !view_bindings.is_empty() {
                // 2026-08-10: use the real layout captured from the webstack
                // codegen path when available; fall back to the historical
                // hardcoded stub (empty fields) for paths that skipped codegen.
                let state_layout = web_layout.clone().unwrap_or_else(|| {
                    briev_compiler::glue::web_generator::StateLayout {
                        app_name: binary_base.to_string(),
                        generation_offset: 0,
                        flush_buffer_offset: 64,
                        max_flush_entries: 16,
                        fields: vec![],
                    }
                });
                // 2026-08-11 (Phase 2a2): unwrap the resolved b-bind routes for
                // the generator — the Ok entries are the wired inputs; Err
                // entries were already rejected above as hard errors.
                let resolved_routes: std::collections::HashMap<_, _> = bind_routes
                    .iter()
                    .flat_map(|r| r.iter())
                    .filter_map(|(field, res)| res.clone().ok().map(|route| (field.clone(), route)))
                    .collect();
                let transaction_param_kinds =
                    briev_compiler::pipeline::resolve_view_callable_params(&items, &universe);
                let web_gen = briev_compiler::glue::web_generator::GlueWebGenerator::new(
                    Vec::new(), // wasm bytes not needed for stub generation
                    view_bindings.clone(),
                    state_layout,
                    HashMap::new(),
                    frgn_decls,
                )
                .with_bind_routes(resolved_routes)
                .with_collection_iterables(collection_iterables.clone())
                .with_collection_string_iterables(collection_string_iterables.clone())
                .with_collection_struct_iterables(collection_struct_iterables.clone())
                .with_transaction_param_kinds(transaction_param_kinds)
                // 2026-10-07 (host-boundary decision record, D7): the browser
                // host module's source (from the `frgn ... from "<path>.js"`
                // file) is inlined into the shim at module scope.
                .with_host_module_src(host_module_src);
                match web_gen.generate() {
                    Ok(output) => {
                        // 2026-10-06 (web bundling): keep the shim source for
                        // the bundle; only --split writes the sibling assets.
                        web_shim_src = Some(output.dom_shim.clone());
                        if opts.split {
                            let mjs_path = format!("{}.mjs", binary_base);
                            std::fs::write(&mjs_path, &output.dom_shim)
                                .map_err(|e| format!("cannot write '{}': {}", mjs_path, e))?;
                            println!("wrote {}", mjs_path);
                            let dts_path = format!("{}.d.ts", binary_base);
                            std::fs::write(&dts_path, &output.dts)
                                .map_err(|e| format!("cannot write '{}': {}", dts_path, e))?;
                            println!("wrote {}", dts_path);
                            // 2026-10-08 (file-based routing, Part 1c): the per-file
                            // page.json manifest, written beside the --split assets
                            // when the page has a declared key. Provenance only —
                            // the stdlib nav generator (Part 2) consumes it to wire
                            // cross-page links; the compiler never interprets the
                            // key as a route.
                            if let Some(page_key) = &opts.web_page_key {
                                let manifest_path = format!("{}.page.json", binary_base);
                                let manifest =
                                    briev_compiler::glue::web_generator::render_page_manifest(
                                        page_key,
                                        binary_base,
                                    );
                                std::fs::write(&manifest_path, manifest).map_err(|e| {
                                    format!("cannot write '{}': {}", manifest_path, e)
                                })?;
                                println!("wrote {}", manifest_path);
                            }
                        }
                    }
                    Err(e) => {
                        return Err(format!("GlueWebGenerator failed: {}", e));
                    }
                }
            }

            // 2026-07-26: Phase 6b — Write index.html from the compiled view.
            // 2026-10-06 (Phase 3, .rbv servable): the page references its
            // SIBLING artifacts by BASENAME — the emitter writes
            // `<stem>.css/.mjs/.wasm` beside the html, and the fetch is
            // relative so any static server (or file://) resolves them.
            // (Was: hardcoded `app.css` / `dom-shim.mjs` and an
            // absolute-path `fetch` — all 404'd.)
            //
            // 2026-10-06 (web bundling): only --split writes this sibling-page
            // html; the default bundle is written after the shim is generated.
            if opts.split {
                if let Some(html) = modified_view_html.as_ref() {
                    let index_path = format!("{}.html", binary_base);
                    let index_content =
                        briev_compiler::glue::web_generator::render_index_html_with_head(
                            html,
                            binary_base,
                            style_css.is_some(),
                            web_shim_src.is_some(),
                            (opts.web_page_key.as_deref(), preprocessed.head.as_ref()),
                        );
                    std::fs::write(&index_path, &index_content)
                        .map_err(|e| format!("cannot write '{}': {}", index_path, e))?;
                    println!("wrote {}", index_path);

                    // 2026-07-26: Item 3 — SSR pass. If --ssr is set, replace
                    // the standard app.html with an SSR-enabled version that
                    // embeds initial state as JSON and pre-renders the view.
                    if opts.ssr && web_shim_src.is_some() {
                        let ssr_out = briev_compiler::ssr::render_ssr_with_head(
                            html,
                            &items,
                            style_css.map(|s| s.as_str()),
                            binary_base,
                            preprocessed.head.as_ref(),
                        );
                        std::fs::write(&index_path, &ssr_out.full_html)
                            .map_err(|e| format!("cannot write SSRed '{}': {}", index_path, e))?;
                        println!("ssr {}", index_path);
                    }
                }
            }

            // 2026-10-06 (web bundling): the default output is ONE
            // self-contained HTML — inline CSS, inline shim, inline wasm — so a
            // .rbv compiles to a single file with no external references.
            if !opts.split {
                if let Some(html) = modified_view_html.as_ref() {
                    let wasm_bytes = std::fs::read(&wasm_path)
                        .map_err(|e| format!("cannot read '{}': {}", wasm_path, e))?;
                    let shim_src = web_shim_src.clone().unwrap_or_default();
                    let bundle = briev_compiler::glue::web_generator::render_bundle_html_with_head(
                        &briev_compiler::glue::web_generator::BundleRender {
                            view_html: html.to_string(),
                            stem: binary_base.to_string(),
                            css: style_css.as_deref().map(|s| s.to_string()),
                            shim_src,
                            wasm_bytes,
                            page_key: opts.web_page_key.clone(),
                        },
                        preprocessed.head.as_ref(),
                    );
                    let bundle_path = format!("{}.html", binary_base);
                    std::fs::write(&bundle_path, bundle)
                        .map_err(|e| format!("cannot write '{}': {}", bundle_path, e))?;
                    println!("wrote {}", bundle_path);
                    // The intermediates are redundant in bundle mode.
                    let _ = std::fs::remove_file(&wasm_path);
                    let _ = std::fs::remove_file(&out_path);
                }
            }
        }

        // ── Linked stage: binary processing ───────────────────────────
        let bin_path = std::path::Path::new(&binary_path);
        pm.run_bin(bin_path)?;
    } else if emitting_llvm_ir(opts, ext) && pm.staged_artifacts.is_empty() {
        // 2026-12-22: a requested smoke IR build needs the same input
        // evidence as a native test. A copy cannot replay persistent writes.
        let deps = crate::test_cache::Inputs::requested(opts, &resolver, native_inputs);
        crate::test_cache::write_requested(deps, opts);
    }

    // ── Artifact publication (S2, 2026-12-01 stage-validation plan) ──
    // The build succeeded — every `FileWrite$(…, persist=true)` artifact
    // staged during the AST stages is flushed to disk now. A build that
    // failed at any earlier point returns before this point, so no partial
    // artifacts are ever left on disk.
    pm.publish_staged_artifacts()?;
    pm.run_milestone(StageKind::Produced)?;

    // ── VFS dump / flush ────────────────────────────────────────────
    // 2026-07-23: If --dump-vfs was specified, print virtual filesystem contents.
    if opts.dump_vfs && !pm.vfs.is_empty() {
        println!("\n=== Virtual Filesystem Contents ===");
        let mut sorted: Vec<&String> = pm.vfs.keys().collect();
        sorted.sort();
        for path in &sorted {
            let content = &pm.vfs[*path];
            println!("  {} ({} bytes)", path, content.len());
            if let Some(first_line) = content.lines().next() {
                let preview = if first_line.len() > 80 {
                    &first_line[..77]
                } else {
                    first_line
                };
                println!("    -> {}", preview);
            }
        }
        println!("=== End VFS ===");
    }

    // ── Expansion traces dump ─────────────────────────────────────────
    // 2026-07-23: If --dump-traces was specified, print macro expansion traces.
    if opts.dump_traces && !pm.expansion_traces.is_empty() {
        println!("\n=== Macro Expansion Traces ===");
        let mut sorted: Vec<(usize, String)> = pm
            .expansion_traces
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        sorted.sort_by_key(|(k, _)| *k);
        for (idx, desc) in &sorted {
            println!("  [{}] {}", idx, desc);
        }
        println!("=== End Expansion Traces ===");
    }

    Ok(())
}

// ── Late-stage validation helpers ────────────────────────────────────────
// 2026-12-15: late plugin stages can edit typed bodies. Each helper below is
// shared by the normal pipeline point and by post-edit revalidation so the
// same rule and diagnostic cannot drift between the two callers.

// 2026-08-04: unreachable code after a terminating term must be diagnosed on
// the typed AST, before the backend sees semantics the interpreter unwinds.
fn validate_termination(items: &[TopLevel]) -> Result<(), String> {
    briev_compiler::analysis::advisories::Advisories::new(items).validate_termination()
}

// 2026-08-22 (SPEC §3.2): the .s strict profile promotes representation
// fallbacks to hard errors and writes the trust-boundary report on success.
fn validate_strict_profile(
    file_path: &str,
    items: &[TopLevel],
    strict_profile: bool,
    write_report: bool,
) -> Result<(), String> {
    if !strict_profile {
        return Ok(());
    }
    let mc = briev_compiler::macros::memcheck::run_memcheck(items);
    briev_compiler::analysis::strict::enforce(items, &mc)?;
    if !write_report {
        return Ok(());
    }
    let report = briev_compiler::analysis::strict::render_report(items, &mc);
    let report_path = std::path::Path::new(file_path).with_extension("report.txt");
    std::fs::write(&report_path, &report).map_err(|e| {
        format!(
            "cannot write the `.s` verification report to {}: {}",
            report_path.display(),
            e
        )
    })?;
    eprintln!("[.s] verification report: {}", report_path.display());
    Ok(())
}

// Task/object linearity, spawn-pool bounds and the LLVM task ABI are global
// acceptance gates. Keep them in one helper so a late edit cannot skip them.
fn validate_task_ownership_gates(
    items: &[TopLevel],
    universe: &TypeUniverse,
    opts: &BuildOptions,
) -> Result<(), String> {
    let task_errors = briev_compiler::analysis::task_linear::analyze(items);
    if !task_errors.is_empty() {
        return Err(format!("task handle errors:\n{}", task_errors.join("\n")));
    }
    let obj_errors = briev_compiler::analysis::obj_linear::analyze(items);
    if !obj_errors.is_empty() {
        return Err(format!("linear object errors:\n{}", obj_errors.join("\n")));
    }
    let (_, _, spawn_errors, _) = briev_compiler::analysis::spawn_pool::analyze(items);
    if !spawn_errors.is_empty() {
        return Err(format!("spawn pool errors:\n{}", spawn_errors.join("\n")));
    }
    if !matches!(opts.backend, BackendKind::Llvm | BackendKind::Webstack) {
        return Ok(());
    }
    let abi_errors =
        briev_compiler::analysis::task_segments::collect_task_abi_errors(items, universe);
    if abi_errors.is_empty() {
        return Ok(());
    }
    Err(format!("task ABI errors:\n{}", abi_errors.join("\n")))
}

// These rewrites encode typed source semantics before backend dispatch; a late
// edit that introduces `+` on strings or a boundary cast must go through them.
fn apply_typed_rewrites(items: &mut [TopLevel], universe: &TypeUniverse) {
    // 2026-08-03: `+` is string concat for String/Blob operands — rewrite
    // BinaryOp(Add) → Concat on the typed AST so the backend dispatches the
    // concat emitter (String operands are boxed to i64 before the binary op).
    briev_compiler::analysis::string_concat::rewrite_plus_concat(items, universe);
    // 2026-08-03: same-category representation casts (`CStr as String`) become
    // the graph-resolved binding calls (cstr_to_briev / str_to_c) — Briev's
    // boxing loses the boundary type at codegen, so the marshalling decision
    // (the casting graph's minimal path) is made on the typed AST.
    briev_compiler::analysis::boundary_marshalling::rewrite_boundary_marshalling(items, universe);
}

// Rule #21 (no implicit concurrency), causal liveness, and the static
// hold-law gate all inspect typed bodies. A late body edit invalidates them.
fn validate_reactive_laws(
    items: &[TopLevel],
    opts: &BuildOptions,
    explain: bool,
) -> Result<(), String> {
    let causal = briev_compiler::analysis::causality::run(items);
    if explain && opts.explain_causality {
        for line in briev_compiler::analysis::causality::explain(&causal) {
            eprintln!("causality: {line}");
        }
    }
    if !causal.refusals.is_empty() {
        return Err(format!(
            "reactive liveness:\n  {}",
            causal.refusals.join("\n  ")
        ));
    }
    let gate_errors = briev_compiler::analysis::concurrency_gate::run_concurrency_gate(items);
    if !gate_errors.is_empty() {
        return Err(format!("concurrency gate:\n  {}", gate_errors.join("\n  ")));
    }
    let when_errors = briev_compiler::analysis::hold_law::run_hold_law_check(items);
    if when_errors.is_empty() {
        return Ok(());
    }
    Err(format!("hold-law gate:\n  {}", when_errors.join("\n  ")))
}

// Protocol declarations must bind every cast edge, prove their contract,
// and preserve round-trip and cross-op equivalence.
fn validate_protocol_binding_edges(
    pd: &briev_compiler::ast::top::ProtocolDef,
) -> Result<(), String> {
    for edge in &pd.cast_edges {
        if edge.binding.is_some() {
            continue;
        }
        return Err(format!(
            "protocol '{}': {} must have a binding (e.g., CastTo(#target) = fn(#L))",
            pd.name,
            match edge.direction {
                briev_compiler::ast::top::CastDirection::CastTo => "CastTo",
                briev_compiler::ast::top::CastDirection::CastFrom => "CastFrom",
            }
        ));
    }
    Ok(())
}

fn validate_protocol_contract(pd: &briev_compiler::ast::top::ProtocolDef) -> Result<(), String> {
    let Some(contract) = &pd.contract else {
        return Ok(());
    };
    let params = vec![("Self".to_string(), briev_compiler::ast::Type::int())];
    briev_compiler::proof_engine::prove_contract(
        &contract.pre_condition,
        &contract.post_condition,
        &params,
        contract.explicit,
    )
    .map_err(|errs| format!("protocol contract violation in '{}': {:?}", pd.name, errs))
}

// 2026-07-23: every protocol cast edge has a binding, every declared contract
// is proved, and the graph preserves round-trips and cross-op equivalence.
fn validate_protocol_definitions(items: &[TopLevel]) -> Result<(), String> {
    for item in items {
        let TopLevel::ProtocolDef(pd) = item else {
            continue;
        };
        validate_protocol_binding_edges(pd)?;
        validate_protocol_contract(pd)?;
        briev_compiler::analysis::protocol_graph::verify_protocol_roundtrip(pd, items)?;
        briev_compiler::analysis::protocol_graph::verify_crossop_equivalence(pd, items)?;
    }
    Ok(())
}

// 2026-07-25: every frgn?/frgn!/frgn?! call must sit behind fn?.
fn validate_frgn_call_guards(items: &[TopLevel]) -> Result<(), String> {
    briev_compiler::analysis::frgn_guard::check_frgn_guards(items)
        .map_err(|e| format!("frgn guard error:\n{e}"))
}

// 2026-07-31: functionally-always-true contracts constrain nothing and are
// rejected at proof time; the parser stays permissive and the proof gates.
fn validate_contract_tautologies(items: &[TopLevel]) -> Result<(), String> {
    for item in items {
        let (name, contract) = match item {
            TopLevel::Transaction(t) => (t.name.as_str(), &t.contract),
            TopLevel::Definition(d) => (d.name.as_str(), &d.contract),
            _ => continue,
        };
        let Some(err) = briev_compiler::proof_engine::detect_tautology(
            &contract.pre_condition,
            &contract.post_condition,
            contract.explicit,
        ) else {
            continue;
        };
        return Err(format!("tautological contract on '{name}': {err:?}"));
    }
    Ok(())
}

// 2026-11-11: body -> post verification is opt-in and off by default; the
// strict profile enables it. 2026-11-12: disclose the compiler freshness so a
// stale binary cannot masquerade as an older prover. 2026-11-17: attribute
// each verdict to the root file or an import, by name captured before merges.
struct BodyVerifyOrigins<'a> {
    own: &'a HashSet<String>,
    imported: &'a HashSet<String>,
}

fn verify_body_contracts(
    opts: &BuildOptions,
    items: &[TopLevel],
    universe: &TypeUniverse,
    origins: BodyVerifyOrigins<'_>,
    announce: bool,
) -> Result<(), String> {
    let proof_bits = match opts.backend {
        BackendKind::Llvm => {
            configure_llvm_target(opts, LlvmBackend::new().with_int_bits(opts.int_bits))
                .ctx
                .int_bits
        }
        _ => 0,
    };
    let report = briev_compiler::analysis::verify_bodies::verify_checked_bodies_in_universe(
        items, universe, proof_bits,
    )?;
    let origin_table = briev_compiler::analysis::verify_bodies::OriginTable::new(
        origins.own.clone(),
        origins.imported.clone(),
    );
    if announce {
        match crate::run_freshness_check() {
            Ok(()) => eprintln!(
                "info: --verify-bodies: brievc {} (fresh build)",
                env!("CARGO_PKG_VERSION")
            ),
            Err(stale) => eprintln!("warning: --verify-bodies: {stale}"),
        }
        for line in &report.unproven {
            eprintln!("warning: --verify-bodies could not prove: {line}");
        }
        for line in &report.skipped {
            eprintln!("info: --verify-bodies skipped: {line}");
        }
        let (own_proven, _) = origin_table.count(&report.proven);
        let (own_skipped, _) = origin_table.count(&report.skipped);
        eprintln!(
            "info: --verify-bodies: {} proven ({} own), {} skipped ({} own)",
            report.proven.len(),
            own_proven,
            report.skipped.len(),
            own_skipped
        );
    }
    if let Some(path) = &opts.verify_report {
        let json = serde_json::to_string_pretty(&report.to_json_with_origins(&origin_table))
            .map_err(|e| format!("cannot serialise the verify report: {e}"))?;
        std::fs::write(path, json)
            .map_err(|e| format!("cannot write verify report '{path}': {e}"))?;
    }
    if report.violated.is_empty() {
        return Ok(());
    }
    Err(format!("--verify-bodies:\n{}", report.violated.join("\n")))
}

// 2026-08-01: watchdog trigger/handler checks and on-fire callbacks run with
// the protocol round-trip proof, and must see any late AST edit.
fn validate_watchdogs_and_roundtrips(
    items: &[TopLevel],
    universe: &TypeUniverse,
) -> Result<(), String> {
    briev_compiler::analysis::watchdog::validate_dual(items)?;
    briev_compiler::protocol_verify::verify_roundtrips(items, universe)
}

struct AllocationThreadFacts {
    alloc_strategies: HashMap<usize, briev_compiler::backend::llvm::AllocStrategy>,
    needs_arena: HashSet<String>,
    thread_plan: briev_compiler::analysis::thread_plan::ThreadPlan,
}

// 2026-07-27: arena need is derived from the same allocation walk. 2026-11-15:
// thread pins are checked through callees' resource effects, after arena need
// exists, so there is exactly one definition of both facts.
fn analyze_allocation_and_threads(
    items: &mut [TopLevel],
    opts: &BuildOptions,
) -> Result<AllocationThreadFacts, String> {
    let (alloc_strategies, needs_arena) =
        briev_compiler::analysis::allocation::analyze_allocations(items);
    let gate = briev_compiler::analysis::thread_plan::run_thread_gate_with(items, || {
        briev_compiler::analysis::resource_effects::analyze_resource_effects(items, &needs_arena)
    });
    if !gate.errors.is_empty() {
        if opts.explain_thread {
            eprintln!("thread: worker gate rejected the program");
            explain_thread_placement(items, &gate.plan);
        }
        return Err(format!("thread gate:\n  {}", gate.errors.join("\n  ")));
    }
    for warning in &gate.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(AllocationThreadFacts {
        alloc_strategies,
        needs_arena,
        thread_plan: gate.plan,
    })
}

/// Report the gate's effective placement and the guard schedule it proved.
fn explain_thread_placement(
    items: &[TopLevel],
    plan: &briev_compiler::analysis::thread_plan::ThreadPlan,
) {
    for node in briev_compiler::analysis::thread_plan::reactive_worker_nodes(items) {
        let worker = plan.effective_worker_of(&node.name);
        let guard = &node.contract.pre_condition;
        let mode = if plan.ordered_guards.contains_key(&node.name) {
            "sampled before worker release"
        } else {
            "no pre-release sample"
        };
        eprintln!(
            "thread: node '{}' worker {worker}, guard [{guard}] ({mode})",
            node.name
        );
    }
}

/// Describe the frontend decision. The target still decides whether it can
/// emit a region, and how to lower an eligible recursive iteration.
fn reject_unresolved_ownership_errors(
    plan: &briev_compiler::analysis::reclamation::ReclamationPlan,
) -> Result<(), String> {
    if plan.ownership_errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ownership errors:\n{}",
        plan.ownership_errors.join("\n")
    ))
}

fn explain_reclamation(plan: &briev_compiler::analysis::reclamation::ReclamationPlan) {
    eprintln!("reclaim: frontend ownership analysis");
    for name in &plan.known {
        let verdict = reclamation_verdict(plan, name);
        match plan.reasons.get(name) {
            Some(reason) => eprintln!("reclaim: callable '{name}': {verdict} ({reason})"),
            None => eprintln!("reclaim: callable '{name}': {verdict}"),
        }
    }
}

fn reclamation_verdict(
    plan: &briev_compiler::analysis::reclamation::ReclamationPlan,
    name: &str,
) -> &'static str {
    if plan.barriers.contains(name) {
        return "caller region cannot own allocations across this call";
    }
    if plan.iteration_regions.contains(name) {
        return "eligible for a region per lowered tail-loop iteration";
    }
    if plan.transfer_returns.contains(name) {
        return "eligible for a local region that transfers the returned allocation";
    }
    if plan.regions.contains(name) {
        return "eligible for a local region";
    }
    "no separate region derived"
}

// 2026-12-10 (W3'): `Free#` is the disclosed escape from derived ownership.
// Freeing an allocation that escapes is a use-after-free, never a warning.
fn validate_escape_frees(items: &mut [TopLevel]) -> Result<(), String> {
    let escape_frees = briev_compiler::analysis::allocation::free_of_escaping_allocs(items);
    if escape_frees.is_empty() {
        return Ok(());
    }
    let mut detail = String::new();
    for hit in &escape_frees {
        detail.push_str(&format!(
            "\n  {}: `{}` {}",
            hit.function,
            hit.value,
            hit.escape.describe()
        ));
    }
    Err(format!(
        "use-after-free: {} allocation(s) are freed after they escape{detail}\n\
         \n\
         why: the program returns or stores the value, so the `Free#` hands the \
         caller a pointer into freed memory\n\
         fix: remove the `Free#` — the returned/stored value owns that \
         allocation. If the value really is scratch, copy out of it first \
         and free that copy instead.",
        escape_frees.len()
    ))
}

// 2026-07-31: provenance gaps are hard errors (defense in depth behind
// PtrConst): storing &local in state would outlive the stack frame.
fn validate_dangling_pointers(items: &[TopLevel]) -> Result<(), String> {
    use briev_compiler::analysis::provenance::{check_dangling_ptrs, collect_local_names};
    for item in items {
        let TopLevel::Transaction(txn) = item else {
            continue;
        };
        let local_names = collect_local_names(&txn.body, &txn.parameters);
        let warnings = check_dangling_ptrs(&txn.body, &local_names);
        if warnings.is_empty() {
            continue;
        }
        return Err(format!(
            "dangling pointer error in '{}':\n{}",
            txn.name,
            warnings.join("\n")
        ));
    }
    Ok(())
}

// A late edit can introduce backend operations or change type declarations.
// Reapply the same target normalization used for the initial revision.
fn normalize_for_backend(
    items: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
    backend: BackendKind,
    int_bits: u64,
) -> Result<(), String> {
    match backend {
        BackendKind::Llvm | BackendKind::Gpu => {
            briev_compiler::backend::llvm::normalizer::normalize(items, universe, int_bits)?;
        }
        BackendKind::Circt => {
            briev_compiler::backend::circt::normalizer::normalize(items, universe, int_bits)?;
        }
        BackendKind::Electronics => {
            // Electronics backend has no normalization pass — AST is consumed directly.
        }
        BackendKind::Webstack => {
            // Webstack is always wasm32 (32-bit pointers)
            briev_compiler::backend::webstack::normalizer::normalize(items, universe, 32)?;
        }
        BackendKind::Spirv | BackendKind::Ptx => {
            // The PTX tier reuses the SPIR-V normalizer + accel analysis:
            // same frontend-driven kernel selection, different emitter.
            briev_compiler::backend::spirv::normalizer::prepare(items, universe, int_bits)?;
        }
        BackendKind::Vm => {
            // 2026-08-10: VM is untyped but the universe must be populated
            // uniformly — minimal shared registration, nothing backend-specific.
            briev_compiler::backend::vm::normalizer::normalize(items, universe, int_bits)?;
        }
        BackendKind::Bad => {
            // 2026-09-21 (bad-dialect plan): .bad never enters the .bv
            // pipeline — pure assembly, own parser/backend. Compiled via
            // `brievc bad <file.bad>`; this arm exists only to keep the
            // BackendKind match exhaustive.
        }
    }
    Ok(())
}

struct LateValidationContext<'a> {
    file_path: &'a str,
    source: &'a str,
    opts: &'a BuildOptions,
    strict_profile: bool,
    write_strict_report: bool,
    elaborated_software_hold: bool,
    isr_mechanism: Option<&'a str>,
    own_decl_names: &'a HashSet<String>,
    imported_decl_names: &'a HashSet<String>,
}

fn late_stage_error(stage: StageKind, file_path: &str, error: String) -> String {
    format!("after {stage:?} plugin edits in {file_path}:\n{error}")
}

fn revalidate_after_late_stage(
    ctx: &LateValidationContext<'_>,
    stage: StageKind,
    items: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
) -> Result<(), String> {
    revalidate_late_stage_checks(ctx, stage, items, universe)
        .map_err(|error| late_stage_error(stage, ctx.file_path, error))
}

fn revalidate_late_stage_checks(
    ctx: &LateValidationContext<'_>,
    stage: StageKind,
    items: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
) -> Result<(), String> {
    briev_compiler::pipeline::validate_late_hold_edits(
        items,
        ctx.file_path,
        ctx.elaborated_software_hold,
    )?;
    briev_compiler::pipeline::resolve_array_extents(items);
    briev_compiler::pipeline::validate_array_extents(items)?;
    let mut refreshed = TypeUniverse::new();
    briev_compiler::backend::register_types::register_typedefs(
        items,
        &mut refreshed,
        ctx.opts.int_bits,
    )?;
    briev_compiler::pipeline::check_types_before_guard_lowering(
        items,
        &refreshed,
        ctx.isr_mechanism,
        ctx.file_path.ends_with(".ebv"),
    )?;
    briev_compiler::hardware_validator::HardwareValidator::enforce_silicon(
        ctx.file_path,
        items,
        ctx.source,
    )?;
    validate_termination(items)?;
    validate_strict_profile(
        ctx.file_path,
        items,
        ctx.strict_profile,
        ctx.write_strict_report,
    )?;
    validate_task_ownership_gates(items, &refreshed, ctx.opts)?;
    apply_typed_rewrites(items, &refreshed);
    validate_reactive_laws(items, ctx.opts, false)?;
    normalize_for_backend(items, &mut refreshed, ctx.opts.backend, ctx.opts.int_bits)?;
    *universe = refreshed;
    if !matches!(
        stage,
        StageKind::Verified | StageKind::Allocated | StageKind::Provenanced
    ) {
        return Ok(());
    }
    validate_protocol_definitions(items)?;
    validate_frgn_call_guards(items)?;
    validate_contract_tautologies(items)?;
    if ctx.opts.verify_bodies || ctx.strict_profile {
        verify_body_contracts(
            ctx.opts,
            items,
            universe,
            BodyVerifyOrigins {
                own: ctx.own_decl_names,
                imported: ctx.imported_decl_names,
            },
            false,
        )?;
    }
    validate_watchdogs_and_roundtrips(items, universe)?;
    if matches!(stage, StageKind::Allocated | StageKind::Provenanced) {
        briev_compiler::analysis::narrow_slice::narrow_slices(items);
        validate_escape_frees(items)?;
    }
    Ok(())
}

/// Code generation: dispatch to the selected backend, run Post/Back
/// plugin IR stages, and return (output_text, extension).
/// 2026-07-15: Phase 2 — Extracted from compile_source for flat flow.
/// 2026-09-30 (KernelPlan Phase 2, item (B)): carry PTX companion kernels
/// 2026-10-01 (bad-ptx-family plan M4, `2026-10-01-bad-ptx-family.md`):
/// the bridge — a `bad<ptx> fn` whose name equals an accel node's name
/// overrides that node's CUDA-lane image with the authored unit
/// (`generate_bad_kernel`: the lane ABI wraps the body, ptxas makes the
/// cubin, PTX-text is the fallback). The derived SPIR-V image keeps
/// serving the Vulkan lane — the same dual-image contract the tensor
/// path established. Loud on: non-single/non-Ptr parameter (the ABI is
/// one state pointer), duplicate units for one node, unknown node name
/// (the name IS the key — typos must not silently drop a unit), and
/// split partial/combine sets (overriding one kernel of a two-launch
/// contract would corrupt the node's CUDA semantics).
fn apply_bad_ptx_overrides(
    items: &[briev_compiler::ast::TopLevel],
    kernels: &mut Vec<briev_compiler::backend::spirv::runner::RunnerKernel>,
    base_dir: Option<std::path::PathBuf>,
) -> Result<(), String> {
    use briev_compiler::ast::top::TopLevel;
    let mut units: Vec<&briev_compiler::ast::top::BadFn> = items
        .iter()
        .filter_map(|i| match i {
            TopLevel::BadFn(bf) if bf.target.as_deref() == Some("ptx") => Some(bf),
            _ => None,
        })
        .collect();
    if units.is_empty() {
        return Ok(());
    }
    units.sort_by(|a, b| a.name.cmp(&b.name));
    // Duplicate bridge keys are ambiguous (which unit wins?) — loud.
    for pair in units.windows(2) {
        if pair[0].name == pair[1].name {
            return Err(format!(
                "bad<ptx> fn `{}`: two kernel units share one node name - remove one",
                pair[0].name
            ));
        }
    }
    for bf in units {
        validate_bad_ptx_unit(bf, kernels)?;
        let k = kernels
            .iter_mut()
            .find(|k| k.name == bf.name)
            .ok_or_else(|| {
                format!(
                    "bad<ptx> fn `{}`: no eligible accel node with this name - the fn name \
                     is the bridge key and must match a node",
                    bf.name
                )
            })?;
        let unit = briev_compiler::backend::bad::generate_bad_kernel(
            briev_compiler::backend::bad::BadKernelReq {
                body: &bf.body,
                param: &bf.params[0].0,
                base_dir: base_dir.clone(),
            },
        )
        .map_err(|error| format!("bad<ptx> unit '{}': {error}", bf.name))?;
        dump_bad_ptx_unit(&bf.name, &unit.ptx_text);
        announce_bad_ptx_unit(&bf.name, &unit);
        apply_unit_geometry(k, &unit);
    }
    Ok(())
}

/// `BRIEV_DUMP_BAD_PTX` — write the unit's full PTX text for inspection
/// (the ptxas-rejection debugging path).
fn dump_bad_ptx_unit(name: &str, text: &str) {
    if std::env::var_os("BRIEV_DUMP_BAD_PTX").is_some() {
        let p = std::path::PathBuf::from(format!("/tmp/bad_unit_{name}.ptx"));
        let _ = std::fs::write(&p, text);
        println!("[bad<ptx>] wrote {}", p.display());
    }
}

fn announce_bad_ptx_unit(name: &str, unit: &briev_compiler::backend::bad::BadKernel) {
    let kind = if unit.blob.starts_with(b"\x7fELF") {
        "cubin"
    } else {
        "ptx text"
    };
    println!(
        "[bad<ptx>] node '{name}' CUDA image overridden by the kernel unit ({} {}, \
         block_threads {:?}, shared {:?})",
        unit.blob.len(),
        kind,
        unit.block_threads,
        unit.shared_bytes
    );
}

fn apply_unit_geometry(
    k: &mut briev_compiler::backend::spirv::runner::RunnerKernel,
    unit: &briev_compiler::backend::bad::BadKernel,
) {
    k.ptx = unit.blob.clone();
    k.cuda_scalar_reads = None;
    if let Some(bt) = unit.block_threads {
        k.block_threads = bt;
    }
    if let Some(sb) = unit.shared_bytes {
        k.shared_bytes = sb;
    }
}

/// Attach the CUDA projection to a portable runner, preserving Vulkan images.
fn attach_cuda_images(
    items: &[briev_compiler::ast::TopLevel],
    universe: &TypeUniverse,
    opts: &BuildOptions,
    analysis: &briev_compiler::backend::AnalysisResults,
    kernels: &mut Vec<briev_compiler::backend::spirv::runner::RunnerKernel>,
) -> Result<(), String> {
    // 2026-09-17 (CyberLlama plan M2.0): dual-image kernels — merge
    // the PTX tier's blobs into the SPIR-V kernels by node name so
    // ONE runner serves both device lanes (the runtime's per-driver
    // blob selection: cuda consumes desc.ptx, vulkan desc.spirv).
    // Best-effort: shapes without a PTX lowering keep their Vulkan
    // image only (per-kernel CPU fallback on the CUDA lane).
    match briev_compiler::backend::ptx::build_ptx_kernels(
        items,
        universe,
        opts.int_bits,
        &analysis.accel,
        &analysis.gpu_schedule,
    ) {
        Ok((ptx_kernels, ptx_warnings)) => {
            // 2026-09-30 (D28/D29): declared-size alignment warnings
            // surface with the other advisory diagnostics.
            ptx_warnings.iter().for_each(|w| eprintln!("warning: {w}"));
            for k in kernels.iter_mut() {
                if let Some(p) = ptx_kernels.iter().find(|p| p.name == k.name) {
                    k.ptx = p.spirv.clone();
                    k.cuda_scalar_reads = p.cuda_scalar_reads.clone();
                    // 2026-09-18 (P1 lane-coverage fix): propagate
                    // the lane-reduction dispatch flag from the PTX
                    // emitter to the merged runner kernel.
                    if p.block_per_workitem {
                        k.block_per_workitem = true;
                    }
                    // 2026-09-19 (M1 warp-sliced reductions, plan
                    // general-machinery): the desc's block_threads
                    // is what the CUDA lane launches with, and the
                    // CUDA image is the PTX blob — take the PTX
                    // emitter's geometry (warp-sliced kernels: 128
                    // threads = 4 warp slices; the Vulkan lane
                    // parses LocalSize and ignores this field).
                    k.block_threads = p.block_threads;
                    // 2026-09-30 (GEMM 4096³ CUDA IMA fix, BUGS.md):
                    // the PTX tensor GRID CONTRACT is part of the
                    // image — `shared_bytes` (the dynamic stage
                    // arrays) and `ptx_tensor` (the CTA-tile decode
                    // variant) must travel with the blob. Without
                    // them the CUDA lane launched the PTX image with
                    // the SPIR-V grid and zero dynamic shared memory
                    // (half the CTAs, OOB smem writes → IMA). The
                    // runner dispatches per lane via
                    // `briev_accel_cuda_lane()`; Vulkan ignores both
                    // fields (LocalSize comes from the SPIR-V).
                    // Undo: remove together with the lane split in
                    // `dispatch_geometry_stmt`.
                    k.shared_bytes = p.shared_bytes;
                    k.ptx_tensor = p.ptx_tensor;
                }
            }
            // 2026-09-30 (Phase 2, item (B)): PTX companion kernels
            // (e.g. a split combine) have no SPIR-V twin — carry
            // them as CudaOnly projections.
            append_ptx_companions(kernels, ptx_kernels);
        }
        Err(e) => {
            println!("note: PTX images unavailable for this program ({e}); CUDA lane skipped");
        }
    }
    // 2026-10-01 (bad-ptx-family plan M4): `bad<ptx> fn` kernel
    // units override the matched node's CUDA-lane image (the fn
    // name is the bridge key); the derived SPIR-V emission keeps
    // serving the Vulkan lane. Default-inert with no units.
    apply_bad_ptx_overrides(
        items,
        kernels,
        std::path::Path::new(&opts.file_path)
            .parent()
            .map(|p| p.to_path_buf()),
    )?;
    discard_incomplete_cuda_lane(kernels);
    Ok(())
}

fn discard_incomplete_cuda_lane(
    kernels: &mut Vec<briev_compiler::backend::spirv::runner::RunnerKernel>,
) {
    use briev_compiler::backend::spirv::runner::KernelDomain;
    let cuda_owners: std::collections::HashSet<_> = kernels
        .iter()
        .filter(|k| !k.ptx.is_empty())
        .map(|k| k.owner.as_str())
        .collect();
    if cuda_owners.is_empty() {
        return;
    }
    let missing = kernels
        .iter()
        .find(|k| k.domain != KernelDomain::CudaOnly && !cuda_owners.contains(k.owner.as_str()));
    let Some(missing) = missing else { return };
    eprintln!(
        "note: CUDA package omitted because node '{}' has no CUDA image; use the Vulkan image or provide a CUDA lowering for that node",
        missing.owner
    );
    kernels.retain(|k| k.domain != KernelDomain::CudaOnly);
    for k in kernels {
        k.ptx.clear();
        k.cuda_scalar_reads = None;
        k.ptx_tensor = false;
        k.domain = KernelDomain::Shared;
    }
}

/// Emit a CUDA-only package. Its runner carries device bytes in the CUDA
/// descriptor lane, including the same authored overrides as a dual package.
fn emit_ptx_package(
    items: &[briev_compiler::ast::TopLevel],
    universe: &TypeUniverse,
    opts: &BuildOptions,
    analysis: &briev_compiler::backend::AnalysisResults,
) -> Result<(), String> {
    let (mut kernels, ptx_warnings) = briev_compiler::backend::ptx::build_ptx_kernels(
        items,
        universe,
        opts.int_bits,
        &analysis.accel,
        &analysis.gpu_schedule,
    )?;
    // 2026-09-30 (D28/D29): declared-size alignment warnings.
    ptx_warnings.iter().for_each(|w| eprintln!("warning: {w}"));
    apply_bad_ptx_overrides(
        items,
        &mut kernels,
        Path::new(&opts.file_path).parent().map(Path::to_path_buf),
    )?;
    if kernels.is_empty() {
        return Err("the PTX target has no eligible GPU kernels; add a device node or select another backend".into());
    }
    for k in &mut kernels {
        if k.ptx.is_empty() {
            k.ptx = std::mem::take(&mut k.spirv);
        } else {
            k.spirv.clear();
        }
    }
    let out = determine_out_path(&opts.file_path, opts.out_dir.as_deref())?;
    let out_path = out.replace(".ll", ".ptx");
    create_runner_output_dir(Path::new(&out_path))?;
    if kernels.len() == 1 {
        std::fs::write(&out_path, &kernels[0].ptx)
            .map_err(|e| format!("cannot write '{}': {}", out_path, e))?;
        println!("wrote {}", out_path);
    } else {
        let stem = std::path::Path::new(&out_path)
            .with_extension("")
            .to_string_lossy()
            .to_string();
        for k in &kernels {
            let p = format!("{}_{}.ptx", stem, k.name);
            std::fs::write(&p, &k.ptx).map_err(|e| format!("cannot write '{}': {}", p, e))?;
            println!("wrote {}", p);
        }
    }
    let runner = briev_compiler::backend::spirv::runner::emit_runner(
        items,
        universe,
        opts.int_bits,
        &kernels,
        Some(&analysis.gpu_schedule),
    )?;
    let runner_path = out_path.replace(".ptx", "_runner.c");
    std::fs::write(&runner_path, &runner)
        .map_err(|e| format!("cannot write '{}': {}", runner_path, e))?;
    stage_accel_runner_runtime(Path::new(&runner_path))?;
    println!("wrote {}", runner_path);
    if opts.run {
        run_accel_runner(Path::new(&runner_path))?;
    }
    Ok(())
}

/// One unit's pre-merge checks: the ABI (one `Ptr` state pointer) and
/// the split-set refusal (overriding one kernel of a two-launch
/// contract would corrupt the node's CUDA semantics).
fn validate_bad_ptx_unit(
    bf: &briev_compiler::ast::top::BadFn,
    kernels: &[briev_compiler::backend::spirv::runner::RunnerKernel],
) -> Result<(), String> {
    if bf.params.len() != 1 {
        return Err(format!(
            "bad<ptx> fn `{}`: a kernel unit takes exactly one `Ptr` parameter (the \
             state pointer the runner passes per launch), got {}",
            bf.name,
            bf.params.len()
        ));
    }
    if !matches!(bf.params[0].1, briev_compiler::ast::Type::Ptr(_)) {
        return Err(format!(
            "bad<ptx> fn `{}`: the parameter must be `Ptr<...>` (the state pointer), \
             got `{}`",
            bf.name, bf.params[0].1
        ));
    }
    let split_set = kernels.iter().any(|k| {
        k.name.strip_prefix(bf.name.as_str()) == Some("__partial")
            || k.name.strip_prefix(bf.name.as_str()) == Some("__combine")
    });
    if split_set {
        return Err(format!(
            "bad<ptx> fn `{}`: the node CUDA image is a split partial/combine set — \
             overriding one kernel of the two-launch contract would corrupt the node - \
             author the split units themselves or drop the override",
            bf.name
        ));
    }
    Ok(())
}

/// (those with no SPIR-V twin — e.g. a split combine) as `CudaOnly`
/// projections so the runner's per-lane dispatch launches them. No ship
/// kernel is `CudaOnly` today, so the emitted runner is unchanged.
fn append_ptx_companions(
    kernels: &mut Vec<briev_compiler::backend::spirv::runner::RunnerKernel>,
    ptx_kernels: Vec<briev_compiler::backend::spirv::runner::RunnerKernel>,
) {
    use briev_compiler::backend::spirv::runner::KernelDomain;
    // Nodes that have a CudaOnly PTX projection no longer share their grid
    // contract with the SPIR-V image → that image becomes Vulkan-only.
    let cuda_owners: std::collections::HashSet<String> = ptx_kernels
        .iter()
        .filter(|p| p.domain == KernelDomain::CudaOnly)
        .map(|p| p.owner.clone())
        .collect();
    for k in kernels.iter_mut() {
        if k.domain == KernelDomain::Shared && cuda_owners.contains(&k.owner) {
            k.domain = KernelDomain::VulkanOnly;
        }
    }
    let existing: std::collections::HashSet<String> =
        kernels.iter().map(|k| k.name.clone()).collect();
    for p in ptx_kernels {
        if p.domain != KernelDomain::CudaOnly || existing.contains(&p.name) {
            continue;
        }
        let mut pc = p;
        pc.ptx = pc.spirv.clone();
        pc.spirv = Vec::new();
        kernels.push(pc);
    }
}

/// Apply the target configuration once for code generation and proof-domain
/// selection, so a triple/layout override cannot retain a 64-bit proof model.
fn configure_llvm_target(opts: &BuildOptions, mut b: LlvmBackend) -> LlvmBackend {
    let ext = get_extension(&opts.file_path);
    let target_config = load_target_config(opts);
    if let Some(entry) = target_config.lookup(&ext) {
        if let Some(ref triple) = entry.target_triple {
            b = b.with_target_triple(triple);
        }
        if let Some(ref dl) = entry.data_layout {
            b = b.with_data_layout(dl);
        }
        // 2026-09-13 (rv64 capability kernel): linker script from target profile.
        if entry.linker_script.is_some() {
            b = b.with_linker_script(entry.linker_script.clone());
        }
    }
    // 2026-09-13 (rv64 capability kernel): CLI overrides for triple
    // and linker script take precedence over dbvl settings.
    if let Some(ref triple) = opts.triple_override {
        b = b.with_target_triple(triple);
    }
    if opts.linker_script_override.is_some() {
        b = b.with_linker_script(opts.linker_script_override.clone());
    }
    b
}

struct AbvCodegen<'a> {
    capture: Option<&'a mut Option<RunnerArtifact>>,
    imported: bool,
}

impl AbvCodegen<'_> {
    fn preserve_observable_ports(
        &self,
        schedule: &mut briev_compiler::analysis::gpu_schedule::GpuSchedule,
    ) {
        // An import can be read after its last GPU consumer completes.
        if self.capture.is_some() {
            schedule.reuse_opportunities.clear();
        }
    }
}

fn check_backend_errors(errors: &[String]) -> Result<(), String> {
    if errors.is_empty() {
        return Ok(());
    }
    for e in errors {
        eprintln!("{}", e);
    }
    Err("compile failed: hard backend error(s) — see diagnostics above".to_string())
}

// 2026-12-22: isolate shared HIR analysis from target emission inside the
// existing codegen interval. Remove these checkpoints together if the
// driver replaces phase timings with a structured trace.
fn report_codegen_timings(marks: [Option<std::time::Instant>; 5]) {
    let [Some(start), Some(analysis), Some(validation), Some(backend), Some(end)] = marks else {
        return;
    };
    eprintln!(
        "codegen_timings setup={}us analysis={}us validation={}us backend={}us",
        (analysis - start).as_micros(),
        (validation - analysis).as_micros(),
        (backend - validation).as_micros(),
        (end - backend).as_micros(),
    );
}

fn codegen(
    items: &[briev_compiler::ast::TopLevel],
    universe: &mut TypeUniverse,
    checked_hir: briev_compiler::hir::HirProgram,
    abv: AbvCodegen<'_>,
    opts: &BuildOptions,
    alloc_strategies: std::collections::HashMap<
        usize,
        briev_compiler::backend::llvm::AllocStrategy,
    >,
    needs_arena: std::collections::HashSet<String>,
    // 2026-11-16 (per-worker arena plan, Part D.1): the gate-validated
    // `on thread <N>` plan. Produced by compile_source (which owns the
    // interprocedural effect summary) and installed on the analysis results
    // here so the backend reads one authoritative plan.
    thread_plan: briev_compiler::analysis::thread_plan::ThreadPlan,
    resolved_frgns: std::collections::HashMap<
        String,
        briev_compiler::analysis::frgn_dispatch::ResolvedFrgn,
    >,
    enable_module_init: bool,
    web_layout: &mut Option<briev_compiler::glue::web_generator::StateLayout>,
    view_signals: &std::collections::HashSet<String>,
    view_bindings: &[briev_compiler::view_compiler::Binding],
    collection_iterables: &std::collections::HashSet<String>,
    bind_routes: &mut Option<
        std::collections::HashMap<
            String,
            Result<briev_compiler::glue::web_generator::BindRoute, String>,
        >,
    >,
    bind_route_modules: &[briev_compiler::import_resolver::ModuleRecord],
    component_initializers: &std::collections::HashMap<String, briev_compiler::ast::Expr>,
    // 2026-10-07 (member-txn-on-plain-obj-var): call names inside a consumed
    // instance `let`'s initializer — the `let` is removed from `items` before
    // liveness indexes it, so its callees must be re-rooted here.
    init_roots: &std::collections::HashSet<String>,
) -> Result<(String, &'static str), String> {
    let timed =
        std::env::var_os("BRIEV_PHASE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1"));
    let mark = || timed.then(std::time::Instant::now);
    let start = mark();
    // 2026-07-20: Extract operator definitions from AST for backend dispatch.
    let mut operator_defs: std::collections::HashMap<
        String,
        Vec<briev_compiler::ast::top::OperatorDef>,
    > = std::collections::HashMap::new();
    let mut cast_from_bit_overrides: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    for item in items.iter() {
        if let briev_compiler::ast::TopLevel::TypeDef(td) = item {
            let mut all_ops = td.body.operators.clone();
            // 2026-08-15 (coll plan §3.4): a `coll` type gets the default
            // construction/mutation op bindings synthesized — `op InitEmpty`/
            // `op Init` (literal + `let` construction), `op InsertAt` (`<-`
            // push), `op ExtractFrom`/`op CopyFrom` (pop/read). The member
            // bodies are synthesized into obj_members by the LLVM backend
            // (coll_scaffold); here we wire the bindings the dispatch paths
            // consult. Only added when the type doesn't declare its own
            // binding for the same op (a user override wins).
            let mut coll_bindings: Vec<briev_compiler::ast::top::OperatorBinding> = Vec::new();
            if td.coll {
                for (op, impl_name, arg_form) in [
                    ("InitEmpty", "init_empty", "Lh"),
                    ("Init", "init", "Lh,Rh"),
                    ("InsertAt", "push", "Lh,Rh"),
                    ("ExtractFrom", "pop", "Rh"),
                    ("CopyFrom", "get", "Rh"),
                ] {
                    let already = td.body.op_bindings.iter().any(|b| b.name == op);
                    if already {
                        continue;
                    }
                    let args: Vec<briev_compiler::ast::Expr> = arg_form
                        .split(',')
                        .map(|h| briev_compiler::ast::Expr::Identifier(format!("#{}", h)))
                        .collect();
                    coll_bindings.push(briev_compiler::ast::top::OperatorBinding {
                        name: op.to_string(),
                        protocol_variant: None,
                        pre: None,
                        suf: None,
                        reg: None,
                        expr: briev_compiler::ast::Expr::Call(impl_name.to_string(), args, None),
                        trusted_axiom: false,
                        span: None,
                    });
                }
            }
            let bindings_iter = td.body.op_bindings.iter().chain(coll_bindings.iter());
            // 2026-07-30: Convert op_bindings (new-style) to OperatorDef format.
            // CastFrom(Bit) goes to the casting graph (sole user-extensible cast edge).
            // CastTo(Bit) is banned (hardcoded representation guarantee).
            // Other CastTo/CastFrom remain in operator_defs as type-level lane overrides.
            for b in bindings_iter {
                let pv = b.protocol_variant.as_deref().unwrap_or("");
                let is_bit_target = pv == "Bit";

                if b.name == "CastTo" && is_bit_target {
                    return Err(format!(
                        "CastTo(Bit) is hardcoded on type '{}' — \
                         use x as Bit or Cast#(x, target) for bitcasts. \
                         CastTo(Bit) is a compiler-guaranteed mechanical operation \
                         (bitcast/extractvalue/ptrtoint) and cannot be overridden.",
                        td.name
                    ));
                }

                if b.name == "CastFrom" && is_bit_target {
                    // Register in casting graph as the sole user-extensible cast edge
                    if let briev_compiler::ast::Expr::Call(fn_name, _, _) = &b.expr {
                        cast_from_bit_overrides.insert(td.name.clone(), fn_name.clone());
                    }
                    continue; // skip operator_defs — handled by casting graph
                }

                // 2026-07-31 (A6/A7): every op-binding reaches operator_defs —
                // CastTo/CastFrom (type-level lane overrides) AND the
                // collection op bindings (InsertAt / ExtractFrom / Init). The
                // '<-' dispatch and `op Init` construction look these up.
                let params = match &b.protocol_variant {
                    Some(pv) if pv.starts_with('#') => {
                        vec![briev_compiler::ast::Type::Custom(pv.clone())]
                    }
                    Some(pv) => vec![briev_compiler::ast::Type::Custom(pv.clone())],
                    None => vec![],
                };
                let impl_args = if let briev_compiler::ast::Expr::Call(fn_name, _, _) = &b.expr {
                    Some(briev_compiler::ast::PropertyValue::Identifier(
                        fn_name.clone(),
                    ))
                } else {
                    None
                };
                all_ops.push(briev_compiler::ast::top::OperatorDef {
                    op: b.name.clone(),
                    params,
                    pre: b.pre.clone(),
                    suf: b.suf.clone(),
                    impl_args,
                    impl_name: b.name.clone(),
                    trusted_axiom: false,
                    span: b.span.clone(),
                });
            }
            if !all_ops.is_empty() {
                operator_defs.insert(td.name.clone(), all_ops);
            }
        }
    }

    // ── Shared frontend analysis (Plan 0.1, 2026-08-23) ────────────────
    // Computed ONCE here so every backend consumes identical frontend
    // decisions (frontend-driven-dispatch pillar) instead of re-deriving
    // them per backend. The tuning triple replicates each backend's own
    // triple resolution (LLVM/Gpu default x86_64-unknown-linux-gnu from
    // CompilerContext::new(); Webstack forces wasm32-unknown-wasi; a
    // config/targets.dbvl entry overrides either) so the vector-phi gate
    // matches what the backend would have derived itself.
    // To undo: delete this block, restore per-backend analyze_program calls
    // (LLVM: llvm/mod.rs generate(); CIRCT: circt/mod.rs generate()).
    let default_triple = match opts.backend {
        BackendKind::Webstack => "wasm32-unknown-wasi",
        _ => "x86_64-unknown-linux-gnu",
    };
    let tuning_triple = opts
        .triple_override
        .clone()
        .or_else(|| {
            load_target_config(opts)
                .lookup(&get_extension(&opts.file_path))
                .and_then(|e| e.target_triple.clone())
        })
        .unwrap_or_else(|| default_triple.to_string());
    // 2026-09-14 (machine-entry plan): the effective ISR mechanism — CLI
    // override, else the target profile's row (the inference source for
    // mechanism-less `node @ vector` declarations).
    let effective_isr_mechanism = opts.isr_mechanism.clone().or_else(|| {
        briev_compiler::config_tuning::target_settings_for(&tuning_triple).isr_mechanism
    });
    // 2026-11-08 (attr plan): the accel policy is a compiler mode. `.abv`
    // files default to try-all (the extension IS the GPU intent); an explicit
    // `--accel` always wins.
    let effective_accel_mode = opts
        .accel_mode
        .or_else(|| abv_accel_default(&opts.file_path));
    if !thread_plan.ordered_guards.is_empty()
        && (opts.backend != BackendKind::Llvm
            || opts.shared
            || opts.library_mode
            || !tuning_triple.contains("linux")
            || briev_compiler::conformance::is_bare(std::path::Path::new(&opts.file_path))
            || has_bootstrap_entry(items)
            || matches!(
                effective_accel_mode,
                Some(
                    briev_compiler::analysis::accel::AccelMode::TryAll
                        | briev_compiler::analysis::accel::AccelMode::TryAllForce
                )
            ))
    {
        return Err("ordered worker guards require a hosted native Linux executable with CPU worker bodies. Build for that target or put the dependent nodes on one worker".into());
    }
    let analysis_start = mark();
    let mut analysis = briev_compiler::backend::analyze_program_with_hir(
        items,
        checked_hir,
        briev_compiler::backend::AnalysisParams {
            optimize: false,
            min_width: briev_compiler::config_tuning::target_settings_for(&tuning_triple)
                .vector_min_width,
            type_universe: Some(&*universe),
            accel_mode: effective_accel_mode,
            fact_context: briev_compiler::hir::FactContext {
                target: Some(tuning_triple.clone()),
                config: None,
                abi: None,
            },
        },
    );
    let validation_start = mark();
    reject_unresolved_ownership_errors(&analysis.reclamation)?;
    if opts.explain_reclaim {
        explain_reclamation(&analysis.reclamation);
    }
    if opts.explain_accel {
        explain_accelerator_eligibility(&opts.file_path, &analysis.accel);
    }
    if abv.imported && !analysis.accel.is_empty() {
        return Err(
            "the native reactor and an imported accelerated module would share the GPU runtime; move the native offload into the imported module".into(),
        );
    }
    // 2026-11-16 (per-worker arena plan, Part D.1): install the gate-validated
    // plan. `analyze_program` runs the same collection without the effect
    // summary (the refusal is compile_source's job), so the authoritative plan
    // must win over its plan-only pass.
    analysis.thread_plan = thread_plan;

    // ── Accel delivery gate (2026-11-17, survey finding) ────────────────
    // An `accel` keyword is a declaration that this work belongs on the
    // device. Until now a body the analyser declined was compiled for the CPU
    // with no diagnostic at all (seven corpus programs sat in that state, six
    // of them the Intel G0 gate fixtures, whose gate masked it with
    // `--accel=force`). Never silent: warn, or fail under
    // `--deny-accel-cpu-fallback`.
    {
        let undelivered =
            briev_compiler::analysis::accel::undelivered_device_bodies(items, &analysis.accel);
        if !undelivered.is_empty() {
            if opts.deny_accel_cpu_fallback {
                // The caller prefixes the whole block once; later messages
                // carry their own prefix so a multi-body program stays legible.
                return Err(undelivered
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        if i == 0 {
                            m.clone()
                        } else {
                            format!("error: {m}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n"));
            }
            for msg in &undelivered {
                eprintln!("warning: {msg}");
            }
        }
    }

    // ── Capability validation (Plan 0.2, 2026-08-23) ───────────────────
    // Backends with a partial surface declare it (backend::*::CAPABILITIES);
    // programs reaching beyond are rejected here with what/why/fix instead
    // of silently dropping constructs mid-codegen (the old CIRCT `None`
    // fallbacks / VM trap-on-drop behavior). LLVM has the full surface and
    // skips this gate.
    if matches!(
        opts.backend,
        BackendKind::Llvm
            | BackendKind::Circt
            | BackendKind::Electronics
            | BackendKind::Spirv
            | BackendKind::Vm
            | BackendKind::Ptx
    ) {
        let caps = match opts.backend {
            // 2026-08-22 (Phase 7c): LLVM joins the gate — its surface is
            // full EXCEPT the staged port/cell execution.
            BackendKind::Llvm => briev_compiler::backend::llvm::CAPABILITIES,
            BackendKind::Circt => briev_compiler::backend::circt::CirctBackend::CAPABILITIES,
            // 2026-09-11 (Part C): Electronics — the strictest surface in the
            // family: closed component universe, static netlist, no runtime.
            BackendKind::Electronics => briev_compiler::backend::electronics::CAPABILITIES,
            BackendKind::Spirv | BackendKind::Ptx => briev_compiler::backend::spirv::CAPABILITIES,
            _ => briev_compiler::backend::vm::CAPABILITIES,
        };
        // 2026-08-31 (plan abv-gpu-by-default): the SPIR-V gate is
        // KERNEL-SCOPED — the .spv contains only the eligible accel bodies'
        // proven kernel_stmts (plus state/metadata surface), so exactly
        // those validate against the kernel capability table. The module's
        // remaining items — stdlib defns the prelude injects, host-only
        // transactions — never reach the backend and must not fail its
        // surface gate. Other backends lower whole programs: full scope.
        // 2026-09-08: PTX shares this — same frontend kernel selection.
        let cap_errors = if opts.backend == BackendKind::Spirv || opts.backend == BackendKind::Ptx {
            let kernel_items: Vec<briev_compiler::ast::TopLevel> = items
                .iter()
                .filter_map(|item| match item {
                    briev_compiler::ast::TopLevel::StateDecl(_)
                    | briev_compiler::ast::TopLevel::ModuleMetadata(_) => Some(item.clone()),
                    briev_compiler::ast::TopLevel::Transaction(t) => {
                        let entry = analysis.accel.get(&t.name)?;
                        if !entry.shape.eligible {
                            return None;
                        }
                        let mut kernel_txn = t.clone();
                        kernel_txn.body = entry.shape.kernel_stmts.clone();
                        Some(briev_compiler::ast::TopLevel::Transaction(kernel_txn))
                    }
                    _ => None,
                })
                .collect();
            briev_compiler::backend::spirv::normalizer::validate_selected(items, &kernel_items)?;
            briev_compiler::backend::capabilities::validate_program(&kernel_items, &caps)
        } else {
            briev_compiler::backend::capabilities::validate_program(items, &caps)
        };
        if !cap_errors.is_empty() {
            return Err(cap_errors.join("\n"));
        }
    }

    let backend_start = mark();
    let output;
    let ext: &str = match opts.backend {
        BackendKind::Llvm => {
            let mut b = LlvmBackend::new()
                .with_int_bits(opts.int_bits)
                .with_alloc_strategies(alloc_strategies)
                .with_needs_arena(needs_arena.clone())
                .with_shared_lib(opts.shared)
                .with_library_mode(opts.library_mode)
                .with_force_emit_all(opts.keep_all_defns)
                .with_reactor_trace(
                    opts.reactor_trace,
                    opts.reactor_stall_ms,
                    opts.reactor_stall_abort,
                )
                .with_stack_threshold(opts.stack_threshold)
                .with_accel_cpu_fallback(opts.accel_cpu_fallback)
                .with_optimize_budget(opts.optimize_budget)
                .with_type_universe(universe.clone())
                .with_operator_defs(operator_defs)
                .with_cast_from_bit_overrides(cast_from_bit_overrides)
                .with_resolved_frgns(resolved_frgns.clone())
                .with_trg_unresolved_action(opts.trg_unresolved_action)
                .with_module_init(enable_module_init)
                // 2026-08-23 (Plan 0.1): pipeline-computed analysis, shared
                // across backends — see the block above the dispatch.
                .with_analysis(analysis);
            // Apply target config if available
            // 2026-08-04 (Phase 4): a bare target (.b.bv) activates the
            // restricted embedded mode (check_embedded_restrictions, term! ->
            // wfi) — the freestanding bare-metal path.
            if briev_compiler::conformance::is_bare(std::path::Path::new(&opts.file_path)) {
                b = b.with_embedded_mode(true);
            }
            // 2026-09-06 (ISR plan): the profile's ISR mechanism — the
            // configured default for mechanism-less `isr` declarations.
            if let Some(ref mech) = effective_isr_mechanism {
                b = b.with_isr_mechanism(Some(mech.clone()));
            }
            b = configure_llvm_target(opts, b);
            // Register proto declarations on the casting graph
            if let Some(ref mut graph) = b.ctx.casting_graph {
                for item in items.iter() {
                    if let briev_compiler::ast::TopLevel::ProtocolDef(pd) = item {
                        graph.register_protocol_def(pd);
                    }
                }
                // 2026-08-03 (P1.5): prove cross-type inverse pairs
                // (b.CastFrom(base)(a.CastTo(base)(x)) == x) so the delta
                // collapse in find_path can make them zero-cost.
                graph.register_inverse_pairs_from(items);
            }
            output = b.generate(items, None);
            // 2026-08-01: surface the backend's warnings (redundant-keep hints,
            // GPU-info, target-triple notes) — they were test-only.
            for w in b.warnings() {
                eprintln!("{}", w);
            }
            // 2026-12-09 (W2, SPEC §3.2): hard compile errors (the taxonomy's
            // error arm) — a `free x;` that cannot be honored. These fail the
            // compile. Other hard backend errors include unsupported register
            // names.
            check_backend_errors(b.errors())?;
            // 2026-08-10: capture the real state layout (field names + handles)
            // so the JS shim can map view bindings to state fields.
            let stem = std::path::Path::new(&opts.file_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "app".to_string());
            *web_layout = Some(b.web_state_layout(&stem));
            ".ll"
        }
        BackendKind::Webstack => {
            // 2026-07-26: Phase 4 — Webstack uses LlvmBackend(wasm32) + with_webstack().
            // The old TS emitter path is deprecated. Phase 6 will also invoke
            // GlueWebGenerator to produce the JS shim from view bindings.
            // Phase 5: Extension is .ll — compile_wasm will produce .wasm from it.
            // 2026-10-07 (view-surface liveness, BUGS.md view-handler drop):
            // the DOM shim is an EXTERNAL caller — `_txn(name)` resolves
            // trigger-bound txns and b-bind routes against the wasm export
            // table. A view-bound txn that defn-liveness drops compiles to a
            // dead button (missing export → click throws). Seed those roots
            // BEFORE the analysis moves into the backend: trigger names come
            // from the compiled view (threaded through codegen), routes from
            // the same transition-graph write sets `resolve_bind_routes`
            // uses later for the shim (deterministic — the early run and the
            // post-generate run return the identical map).
            let route_map = resolve_bind_routes(
                &Some(analysis.transition_graph.clone()),
                items,
                universe,
                bind_route_modules,
            );
            let web_roots = view_external_roots(view_bindings, &route_map);
            // 2026-10-07 (member-txn-on-plain-obj-var): a consumed instance
            // `let` (e.g. `let router: Router = Router { path: current_path() }`)
            // is removed from `items` by `expand_component_instances` before
            // liveness indexes it — its initializer's callees (`current_path`)
            // must be re-rooted or the emitted init call trips the soundness net.
            let mut all_roots = web_roots;
            all_roots.extend(init_roots.iter().cloned());
            analysis.defn_liveness =
                briev_compiler::analysis::defn_liveness::DefnLiveness::build_with_roots(
                    items, &all_roots,
                );
            let mut b = LlvmBackend::new()
                .with_webstack(true)
                .with_int_bits(32)
                .with_target_triple("wasm32-unknown-wasi")
                .with_type_universe(universe.clone())
                .with_alloc_strategies(alloc_strategies)
                .with_needs_arena(needs_arena)
                .with_stack_threshold(opts.stack_threshold)
                .with_accel_cpu_fallback(opts.accel_cpu_fallback)
                .with_optimize_budget(opts.optimize_budget)
                .with_operator_defs(operator_defs)
                .with_cast_from_bit_overrides(cast_from_bit_overrides)
                .with_resolved_frgns(resolved_frgns.clone())
                .with_trg_unresolved_action(opts.trg_unresolved_action)
                .with_module_init(enable_module_init)
                .with_component_initializers(component_initializers.clone())
                // 2026-08-23 (Plan 0.1): pipeline-computed analysis, shared
                // across backends — see the block above the dispatch.
                .with_analysis(analysis);
            // 2026-08-11 (view wiring): view-bound fields are observability —
            // the DOM consumes them, so dead-field elimination must keep them.
            b.ctx.browser_frames = !view_bindings.is_empty();
            b.ctx.view_bound_fields = view_signals.clone();
            b.ctx.collection_iterables = collection_iterables.clone();
            // Apply target config if available
            let ext = get_extension(&opts.file_path);
            // 2026-08-04 (Phase 4): a bare target (.b.bv) activates the
            // restricted embedded mode (check_embedded_restrictions, term! ->
            // wfi) — the freestanding bare-metal path.
            if briev_compiler::conformance::is_bare(std::path::Path::new(&opts.file_path)) {
                b = b.with_embedded_mode(true);
            }
            // 2026-09-06 (ISR plan): the profile's ISR mechanism — the
            // configured default for mechanism-less `isr` declarations.
            if let Some(ref mech) = effective_isr_mechanism {
                b = b.with_isr_mechanism(Some(mech.clone()));
            }
            let target_config = load_target_config(opts);
            if let Some(entry) = target_config.lookup(&ext) {
                if let Some(ref triple) = entry.target_triple {
                    b = b.with_target_triple(triple);
                }
                if let Some(ref dl) = entry.data_layout {
                    b = b.with_data_layout(dl);
                }
            }
            output = b.generate(items, None);
            // 2026-08-01: surface the backend's warnings (redundant-keep hints,
            // GPU-info, target-triple notes) — they were test-only.
            for w in b.warnings() {
                eprintln!("{}", w);
            }
            // 2026-12-09 (W2, SPEC §3.2): hard compile errors (the taxonomy's
            // error arm) — a `free x;` that cannot be honored. These fail the
            // compile. Other hard backend errors include unsupported register
            // names.
            check_backend_errors(b.errors())?;
            // 2026-08-10: capture the real state layout (field names + handles)
            // so the JS shim can map view bindings to state fields.
            let stem = std::path::Path::new(&opts.file_path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "app".to_string());
            *web_layout = Some(b.web_state_layout(&stem));
            // 2026-08-11 (Phase 2a2): resolve `b-bind:value` input routes from
            // the transition-graph write sets (the SAME source the flush batch
            // covers) — a field's route is the UNIQUE transaction that writes
            // it. Compile_source surfaces unresolvable routes (zero / ambiguous
            // writers, wrong arity) as hard errors.
            *bind_routes = Some(resolve_bind_routes(
                &b.ctx.transition_graph,
                items,
                universe,
                bind_route_modules,
            ));
            ".ll"
        }
        BackendKind::Circt => {
            let mut b = briev_compiler::backend::circt::CirctBackend::new()
                // 2026-08-23 (Plan 3.1): normalized universe for rule-19
                // type lowering (protocol categories, never names).
                .with_universe(universe.clone());
            // 2026-08-23 (Plan 0.1): consume the shared dependency graph from
            // the pipeline analysis instead of re-deriving it.
            output =
                b.generate_with_dep_graph_universe(items, &analysis.dependency_graph, universe);
            // 2026-08-23 (Plan 3.3): recorded unsupported constructs are hard
            // errors — hardware targets never silently drop logic.
            let errs = b.errors.borrow().clone();
            if !errs.is_empty() {
                return Err(errs.join("\n"));
            }
            // 2026-08-25 (seq-firmem plan): memory macros ship with reference
            // implementation companions next to the .mlir — SeqToSV lowers
            // firmem to an EXTERNALLY-generated module, and the harness links
            // these at verilator/Vivado time.
            for (fname, content) in b.memory_companions() {
                let base = opts
                    .file_path
                    .strip_suffix(".bv")
                    .unwrap_or(&opts.file_path);
                let path = format!("{}.{}", base, fname);
                std::fs::write(&path, &content)
                    .map_err(|e| format!("cannot write '{}': {}", path, e))?;
                eprintln!("wrote memory companion: {}", path);
            }
            // 2026-08-27 (cbv-HW plan Slice A): ship foreign HDL sources next
            // to the .mlir like firmem companions; missing source errors.
            copy_extern_companions(items, &opts.file_path)?;
            // THE aggregated disambiguation note (one per compile; explicit
            // pins silence their arrays).
            if let Some(note) = b.take_disambiguation_note() {
                eprintln!("{}", note);
            }
            ".mlir"
        }
        BackendKind::Electronics => {
            // 2026-09-11 (Part C, Electronics skeleton): the frontend-derived
            // netlist (analysis.electronics) is emitted as a KiCad 7
            // schematic. Dangling pins fail the compile — no partial boards.
            // 2026-09-28 (E3, D5): the emitter splits a large board into a
            // master sheet + one child per bank (BANK_SIZE components). A
            // small board is a single sheet (byte-identical to the old
            // `generate`). The master is `output`; children are written as
            // companions (the BOM/pcb pattern below).
            let stem = std::path::Path::new(&opts.file_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("board")
                .to_string();
            let files =
                briev_compiler::backend::electronics::ElectronicsBackend::generate_hierarchical(
                    &analysis.electronics,
                    &stem,
                )
                .map_err(|errs| errs.join("\n"))?;
            // First pair is the master (the `.kicad_sch`); the rest are
            // children written as companion files in the out dir.
            let (master_name, master_content) = files
                .first()
                .cloned()
                .ok_or("hierarchical emission returned no master sheet")?;
            let _ = master_name;
            output = master_content;
            let out_dir = std::path::Path::new(&determine_out_path(
                &opts.file_path,
                opts.out_dir.as_deref(),
            )?)
            .parent()
            .map(|d| d.to_string_lossy().to_string())
            .unwrap_or_else(|| ".".to_string());
            for (child_name, child_content) in files.iter().skip(1) {
                let child_path = format!("{}/{}", out_dir, child_name);
                std::fs::write(&child_path, child_content)
                    .map_err(|e| format!("cannot write '{}': {}", child_path, e))?;
                println!("wrote {}", child_path);
            }
            // 2026-09-25 (E5): the assembly BOM rides with the schematic —
            // populated parts only, deterministic order.
            let bom = briev_compiler::backend::electronics::ElectronicsBackend::generate_bom(
                &analysis.electronics,
            );
            let bom_path = determine_out_path(&opts.file_path, opts.out_dir.as_deref())?
                .replace(".ll", ".csv");
            if let Some(parent) = std::path::Path::new(&bom_path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        format!("cannot create output dir '{}': {}", parent.display(), e)
                    })?;
                }
            }
            std::fs::write(&bom_path, &bom)
                .map_err(|e| format!("cannot write '{}': {}", bom_path, e))?;
            println!("wrote {}", bom_path);
            // 2026-09-23 (fab plan): a `fab` section asks for a board — the
            // .kicad_pcb is written as a companion to the schematic.
            match briev_compiler::backend::electronics::ElectronicsBackend::generate_board(
                &analysis.electronics,
                items,
            ) {
                Ok(Some(board)) => {
                    let pcb_path = determine_out_path(&opts.file_path, opts.out_dir.as_deref())?
                        .replace(".ll", ".kicad_pcb");
                    if let Some(parent) = std::path::Path::new(&pcb_path).parent() {
                        if !parent.as_os_str().is_empty() {
                            std::fs::create_dir_all(parent).map_err(|e| {
                                format!("cannot create output dir '{}': {}", parent.display(), e)
                            })?;
                        }
                    }
                    std::fs::write(&pcb_path, &board)
                        .map_err(|e| format!("cannot write '{}': {}", pcb_path, e))?;
                    println!("wrote {}", pcb_path);
                }
                Ok(None) => {}
                Err(errs) => return Err(errs.join("\n")),
            }
            ".kicad_sch"
        }
        BackendKind::Gpu => {
            let mut b = LlvmBackend::new()
                .with_int_bits(opts.int_bits)
                .with_alloc_strategies(alloc_strategies)
                .with_shared_lib(opts.shared)
                .with_library_mode(opts.library_mode)
                .with_force_emit_all(opts.keep_all_defns)
                .with_reactor_trace(
                    opts.reactor_trace,
                    opts.reactor_stall_ms,
                    opts.reactor_stall_abort,
                )
                .with_stack_threshold(opts.stack_threshold)
                .with_accel_cpu_fallback(opts.accel_cpu_fallback)
                .with_optimize_budget(opts.optimize_budget)
                .with_type_universe(universe.clone())
                .with_resolved_frgns(resolved_frgns)
                .with_trg_unresolved_action(opts.trg_unresolved_action)
                // 2026-08-23 (Plan 0.1): pipeline-computed analysis, shared
                // across backends — see the block above the dispatch.
                .with_analysis(analysis);
            // Apply target config (same logic as Llvm)
            let ext = get_extension(&opts.file_path);
            // 2026-08-04 (Phase 4): a bare target (.b.bv) activates the
            // restricted embedded mode (check_embedded_restrictions, term! ->
            // wfi) — the freestanding bare-metal path.
            if briev_compiler::conformance::is_bare(std::path::Path::new(&opts.file_path)) {
                b = b.with_embedded_mode(true);
            }
            // 2026-09-06 (ISR plan): the profile's ISR mechanism — the
            // configured default for mechanism-less `isr` declarations.
            if let Some(ref mech) = effective_isr_mechanism {
                b = b.with_isr_mechanism(Some(mech.clone()));
            }
            let target_config = load_target_config(opts);
            if let Some(entry) = target_config.lookup(&ext) {
                if let Some(ref triple) = entry.target_triple {
                    b = b.with_target_triple(triple);
                }
                if let Some(ref dl) = entry.data_layout {
                    b = b.with_data_layout(dl);
                }
            }
            // Register proto declarations on the casting graph
            if let Some(ref mut graph) = b.ctx.casting_graph {
                for item in items.iter() {
                    if let briev_compiler::ast::TopLevel::ProtocolDef(pd) = item {
                        graph.register_protocol_def(pd);
                    }
                }
                // 2026-08-03 (P1.5): prove cross-type inverse pairs
                // (b.CastFrom(base)(a.CastTo(base)(x)) == x) so the delta
                // collapse in find_path can make them zero-cost.
                graph.register_inverse_pairs_from(items);
            }
            output = b.generate(items, None);
            // 2026-08-01: surface the backend's warnings (redundant-keep hints,
            // GPU-info, target-triple notes) — they were test-only.
            for w in b.warnings() {
                eprintln!("{}", w);
            }
            // 2026-12-09 (W2, SPEC §3.2): hard compile errors (the taxonomy's
            // error arm) — a `free x;` that cannot be honored. These fail the
            // compile. Other hard backend errors include unsupported register
            // names.
            check_backend_errors(b.errors())?;
            ".ll"
        }
        BackendKind::Spirv => {
            // 2026-07-15: SPIR-V backend compiles kernels to binary
            // 2026-08-23 (§2.2): frontend-driven kernel selection via the shared
            // accel analysis. "main" = wildcard entry (all eligible kernels);
            // a specific txn name validates presence once §9.7 dispatch
            // metadata lands.
            // 2026-08-26 (§2.4): the normalized universe feeds scalar type
            // resolution in the kernel emitter.
            // 2026-09-02: ONE .spv PER KERNEL (the abv-gpu-by-default
            // doctrine; runner::build_kernels is the single source of
            // blobs). The old path emitted every eligible kernel named
            // "main" into ONE module — a SPIR-V spec violation (entry
            // points must be unique per (name, execution mode)); multi-
            // kernel .abv files never produced a valid artifact. A single-
            // kernel program's file is byte-identical to the old artifact
            // (same emit_kernel inputs). Entries stay "main": the device
            // drivers hardcode pName "main" — the runner path and the file
            // artifacts must never disagree.
            // 2026-09-30 (KernelPlan Phase 1 observability): when
            // BRIEV_DUMP_PLANS is set, print the target-independent plan for
            // every eligible accel node (frontend facts + shape selection).
            if std::env::var_os("BRIEV_DUMP_PLANS").is_some() {
                let kp_consts = briev_compiler::backend::ptx::module_expr_consts(items);
                eprint!(
                    "{}",
                    briev_compiler::analysis::kernel_plan::dump_program_plans(
                        items,
                        &analysis.accel,
                        &kp_consts,
                        &briev_compiler::analysis::gpu_strategy::GpuHardware::SM86,
                    )
                );
            }
            abv.preserve_observable_ports(&mut analysis.gpu_schedule);
            let reuse_map =
                if briev_compiler::config_tuning::ir_lowering().gpu_schedule_buffer_reuse {
                    analysis.gpu_schedule.reuse_map()
                } else {
                    std::collections::HashMap::new()
                };
            let mut kernels = briev_compiler::backend::spirv::runner::build_kernels(
                items,
                universe,
                opts.int_bits,
                &analysis,
                Some(&reuse_map),
            )?;
            if opts.vulkan_only {
                for kernel in &mut kernels {
                    kernel.opencl_spirv.clear();
                }
            } else {
                attach_cuda_images(items, universe, opts, &analysis, &mut kernels)?;
            }
            let runner = briev_compiler::backend::spirv::runner::emit_runner_with_analysis(
                items,
                universe,
                opts.int_bits,
                &kernels,
                &analysis,
            )?;
            if let Some(target) = abv.capture {
                *target = Some(runner);
                return Ok((String::new(), ".spv"));
            }
            let out = determine_out_path(&opts.file_path, opts.out_dir.as_deref())?;
            let out_path = Path::new(&out).with_extension("spv");
            create_runner_output_dir(&out_path)?;
            if kernels.len() == 1 {
                std::fs::write(&out_path, &kernels[0].spirv)
                    .map_err(|e| format!("cannot write '{}': {}", out_path.display(), e))?;
                println!("wrote {}", out_path.display());
            } else {
                let stem = out_path.with_extension("").to_string_lossy().to_string();
                for k in &kernels {
                    let p = format!("{}_{}.spv", stem, k.name);
                    std::fs::write(&p, &k.spirv)
                        .map_err(|e| format!("cannot write '{}': {}", p, e))?;
                    println!("wrote {}", p);
                }
            }
            // 2026-11-29 (ABV runner parity): both routes use the emitted
            // reactor. The retired CLI loop launched disabled kernels and
            // derived geometry separately. See the guarded-dispatch fixture.
            let runner_stem = out_path.with_extension("");
            let runner_path = runner_stem.with_file_name(format!(
                "{}_runner.c",
                runner_stem
                    .file_name()
                    .ok_or("missing runner name")?
                    .to_string_lossy()
            ));
            std::fs::write(&runner_path, runner.source)
                .map_err(|e| format!("cannot write '{}': {e}", runner_path.display()))?;
            stage_accel_runner_runtime(&runner_path)?;
            println!("wrote {}", runner_path.display());
            if opts.run {
                run_accel_runner(&runner_path)?;
                return Ok((String::new(), ".spv"));
            }
            output = String::new();
            ".spv"
        }
        BackendKind::Ptx => {
            emit_ptx_package(items, universe, opts, &analysis)?;
            output = String::new();
            ".ptx"
        }
        BackendKind::Bad => {
            // 2026-09-21 (bad-dialect plan): .bad never reaches here — the
            // `brievc bad <file.bad>` entry short-circuits before the .bv
            // pipeline (pure assembly, own parser/backend). This arm keeps
            // the dispatch exhaustive; reaching it is a routing bug.
            return Err(
                "bad: route .bad programs through `brievc bad <file.bad>` - they do not \
                 enter the .bv pipeline"
                    .to_string(),
            );
        }
        BackendKind::Vm => {
            // 2026-07-25: VM backend emits .lair bytecode
            let mut b = briev_compiler::backend::vm::VmBackend::new();
            let lair_data = b.generate(items, universe);
            // 2026-08-23 (Plan 0.2): constructs outside the VM surface that
            // slipped past validation became traps — surface them as the
            // compile errors they are instead of shipping silent wrongness.
            if !b.errors.is_empty() {
                return Err(b.errors.join("\n"));
            }
            let out = determine_out_path(&opts.file_path, opts.out_dir.as_deref())?;
            let out_path = out.replace(".ll", ".lair");
            std::fs::write(&out_path, &lair_data)
                .map_err(|e| format!("cannot write '{}': {}", out_path, e))?;
            println!("wrote {}", out_path);
            output = String::new();
            ".lair"
        }
    };

    report_codegen_timings([
        start,
        analysis_start,
        validation_start,
        backend_start,
        mark(),
    ]);
    Ok((output, ext))
}

/// IR-stage snapshot: the REAL backend IR text, written as `.ir`.
fn emit_ir_snapshot(
    file_path: &str,
    stage: BeastStage,
    position: BeastPosition,
    ir: &str,
    opts: &BuildOptions,
) -> Result<(), String> {
    if !beast_requested(opts, stage, position) {
        return Ok(());
    }
    let stage_name = match stage {
        BeastStage::Codegen => "codegen",
        BeastStage::Optimize => "opt",
        other => {
            return Err(format!(
                "internal: IR snapshot requested for AST stage {other:?}"
            ));
        }
    };
    let path = format!(
        "{}.{}.{:03}.ir",
        snapshot_base(file_path),
        stage_name,
        position.priority()
    );
    std::fs::write(&path, ir).map_err(|e| format!("cannot write '{}': {}", path, e))?;
    eprintln!("wrote ir snapshot: {}", path);
    Ok(())
}

fn checked_emission_program(
    file_path: &str,
    items: &[TopLevel],
    universe: &TypeUniverse,
) -> Result<briev_compiler::hir::HirProgram, String> {
    let checked_hir =
        briev_compiler::hir::lower_checked_typed(items, universe).map_err(|error| {
            format!(
                "cannot build the checked semantic HIR for '{}': {error}",
                file_path
            )
        })?;

    briev_compiler::hir::cast_census::report_if_requested_with_universe(&checked_hir, universe);
    Ok(checked_hir)
}

/// Use one HIR revision for both opt-in consumers of the Typed program.
fn emit_typed_hir_diagnostics(
    file_path: &str,
    items: &[briev_compiler::ast::TopLevel],
    structural: Option<&briev_compiler::hir::HirProgram>,
    opts: &BuildOptions,
) -> Result<(), String> {
    let audit = std::env::var_os("BRIEV_HIR_AUDIT").is_some();
    if !audit && !opts.emit_hir {
        return Ok(());
    }
    let fallback;
    let program = if let Some(program) = structural {
        program
    } else {
        fallback = briev_compiler::hir::lower_program(items);
        &fallback
    };
    if audit {
        audit_typed_hir(program);
    }
    emit_hir_snapshot_for_program(file_path, "typed", program, opts)
}

fn audit_hir_fact_layer(view: &briev_compiler::hir::FactView<'_>) {
    use briev_compiler::hir::{
        ConsumerId, ConsumerRegistry, FactDomain, FactStatus, HirCallableKind,
    };
    let mut registry = ConsumerRegistry::new(view.revision());
    let consumer = ConsumerId::new("hir-audit");
    registry.register(consumer.clone(), &[FactDomain::Effects, FactDomain::Loop]);
    for callable in &view.program().callables {
        if let FactStatus::Proven(record) = view.effects_for_callable(callable.id) {
            briev_compiler::proof_census::consume_hir_fact(
                view,
                &mut registry,
                &consumer,
                &record.id,
                briev_compiler::proof_census::SiteKind::Other,
                "hir.effects",
                "hir_fact_audit",
                &callable.id.0.to_string(),
            );
        }
        if matches!(callable.kind, HirCallableKind::Transaction) && callable.is_reactive {
            if let FactStatus::Proven(record) = view.loop_fact(callable.id) {
                briev_compiler::proof_census::consume_hir_fact(
                    view,
                    &mut registry,
                    &consumer,
                    &record.id,
                    briev_compiler::proof_census::SiteKind::LoopStructure,
                    "hir.loop",
                    "hir_fact_audit",
                    &callable.id.0.to_string(),
                );
            }
        }
    }
}

fn audit_typed_hir(program: &briev_compiler::hir::HirProgram) {
    let issues = briev_compiler::hir::lower::frontend_issues(program);
    if !issues.is_empty() {
        eprintln!(
            "HIR_AUDIT unresolved: {}",
            issues
                .iter()
                .map(|issue| format!("{} x{}", issue.tag, issue.count))
                .collect::<Vec<_>>()
                .join(", ")
        );
        return;
    }
    let view = briev_compiler::hir::FactView::new(program);
    if std::env::var_os("BRIEV_HIR_FACT_AUDIT").is_some() {
        audit_hir_fact_layer(&view);
    }
    let program = view.program();
    let facts = view.facts();
    let counts = briev_compiler::hir::unsupported_counts(program);
    eprintln!(
        "HIR_AUDIT ok callables={} types={} values={} sinks={} unsupported={} (protocols={} boundary={})",
        program.callables.len(),
        program.type_defs.len(),
        facts.values.values.len(),
        facts.sinks.sinks.len(),
        counts.total(),
        counts.protocols,
        counts.boundary_facts
    );
}

/// 2026-11-10: canonical HIR text at the Typed and Provenanced stages
/// (`--emit-hir`). Debug/tooling artifact; never parsed back.
fn emit_hir_snapshot(
    file_path: &str,
    label: &str,
    items: &[briev_compiler::ast::TopLevel],
    opts: &BuildOptions,
) -> Result<(), String> {
    if !opts.emit_hir {
        return Ok(());
    }
    let program = briev_compiler::hir::lower_program(items);
    emit_hir_snapshot_for_program(file_path, label, &program, opts)
}

fn emit_hir_snapshot_for_program(
    file_path: &str,
    label: &str,
    program: &briev_compiler::hir::HirProgram,
    opts: &BuildOptions,
) -> Result<(), String> {
    if !opts.emit_hir {
        return Ok(());
    }
    let text = briev_compiler::hir::render_program(program);
    let path = format!("{}.{}.hir", snapshot_base(file_path), label);
    std::fs::write(&path, &text).map_err(|e| format!("cannot write '{}': {}", path, e))?;
    eprintln!("wrote hir snapshot: {}", path);
    Ok(())
}

/// Compile a source file up to the $(Typed) stage.
/// Returns items and universe at the Typed stage, ready for beastpack serialization.
/// Used by `brievc bounty` — additive new function, no existing paths modified.

fn create_runner_output_dir(path: &Path) -> Result<(), String> {
    let parent = runner_directory(path);
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot create output dir '{}': {e}", parent.display()))
}

fn runner_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Report the kernel proof separately from the native offload cost policy.
fn explain_accelerator_eligibility(
    file: &str,
    entries: &std::collections::HashMap<String, briev_compiler::analysis::accel::AccelEntry>,
) {
    let mut entries: Vec<_> = entries.iter().collect();
    entries.sort_unstable_by_key(|(name, _)| *name);
    if entries.is_empty() {
        eprintln!("accel: {file}: no kernel candidates");
    }
    for (name, entry) in entries {
        let verdict = if entry.shape.eligible {
            "eligible"
        } else {
            "ineligible"
        };
        eprintln!("accel: {file}: node '{name}' is {verdict} for GPU lowering");
        for reason in &entry.shape.reasons {
            eprintln!("  {reason}");
        }
    }
}

fn accel_runtime_path(name: &str) -> PathBuf {
    let root = briev_compiler::resource_root();
    let installed = root.join("lib/runtime").join(name);
    if installed.is_file() {
        installed
    } else {
        root.join("target/compiler-in-briv").join(name)
    }
}

fn accel_archive_paths() -> Result<[PathBuf; 2], String> {
    let paths = ["libbriev_accel_rt.a", "libbriev_gpu_rt.a"].map(accel_runtime_path);
    if let Some(path) = paths.iter().find(|path| !path.is_file()) {
        return Err(format!(
            "missing GPU runtime '{}'; rebuild or install the compiler with GPU support",
            path.display()
        ));
    }
    Ok(paths)
}

fn collect_accel_link_inputs(
    out: &Path,
    resolver: &briev_compiler::import_resolver::ImportResolver,
    no_link: bool,
    objects: &mut Vec<PathBuf>,
    protocol_libs: &mut Vec<String>,
) -> Result<(), String> {
    if no_link {
        return Ok(());
    }
    if let Some((_, runner)) = &resolver.accelerated_module {
        // The generated object must precede the runtime archives it references.
        objects.push(compile_abv_object(out, runner)?);
        objects.extend(accel_archive_paths()?);
        protocol_libs.push("pthread".into());
        return Ok(());
    }
    let checkout = briev_compiler::resource_root().join("target/compiler-in-briv");
    let archives = ["libbriev_accel_rt.a", "libbriev_gpu_rt.a"].map(|name| checkout.join(name));
    if archives.iter().all(|path| path.is_file()) {
        objects.extend(archives);
        objects.sort();
        objects.dedup();
    } else {
        eprintln!("[briev] accel runtime archives not built — CPU lane only");
    }
    Ok(())
}

fn compile_abv_object(out: &Path, runner: &RunnerArtifact) -> Result<PathBuf, String> {
    let source = out.with_extension("abv-import.c");
    let object = out.with_extension("abv-import.o");
    std::fs::write(&source, briev_compiler::abv_import::bridge_source(runner)?)
        .map_err(|e| format!("cannot write '{}': {e}", source.display()))?;
    let header = accel_runtime_path("briev_accel_rt.h");
    let include = header
        .parent()
        .ok_or("GPU runtime header needs a directory")?;
    let status = Command::new("clang")
        .args(["-O2", "-fPIC", "-pthread", "-I"])
        .arg(include)
        .arg("-c")
        .arg(&source)
        .arg("-o")
        .arg(&object)
        .status()
        .map_err(|e| format!("cannot compile accelerated import with clang: {e}"))?;
    if !status.success() {
        return Err(format!(
            "clang failed to compile accelerated import '{}'",
            source.display()
        ));
    }
    Ok(object)
}

fn stage_accel_runner_runtime(runner: &Path) -> Result<(), String> {
    let directory = runner_directory(runner);
    for name in [
        "briev_accel_rt.h",
        "libbriev_accel_rt.a",
        "libbriev_gpu_rt.a",
    ] {
        let source = accel_runtime_path(name);
        let dest = directory.join(name);
        if std::fs::canonicalize(&source)
            .ok()
            .zip(std::fs::canonicalize(&dest).ok())
            .is_some_and(|(src, dst)| src == dst)
        {
            continue;
        }
        std::fs::copy(&source, &dest)
            .map_err(|e| format!("cannot stage GPU runtime '{}': {e}", source.display()))?;
    }
    Ok(())
}

pub(crate) fn link_accel_runner(runner: &Path) -> Result<PathBuf, String> {
    let runner = std::fs::canonicalize(runner)
        .map_err(|e| format!("cannot locate GPU runner '{}': {e}", runner.display()))?;
    let directory = runner_directory(&runner);
    let binary = runner.with_extension("");
    let linked = Command::new("cc")
        .args(["-O2", "-DBRIEV_RUN_SUMMARY", "-I"])
        .arg(directory)
        .arg(&runner)
        .arg(directory.join("libbriev_accel_rt.a"))
        .arg(directory.join("libbriev_gpu_rt.a"))
        .args(["-ldl", "-lpthread", "-lm", "-o"])
        .arg(&binary)
        .status()
        .map_err(|e| format!("cannot start cc for GPU runner: {e}"))?;
    if !linked.success() {
        return Err(format!("GPU runner link failed ({linked})"));
    }
    std::fs::canonicalize(&binary).map_err(|e| {
        format!(
            "cannot locate GPU runner executable '{}': {e}",
            binary.display()
        )
    })
}

fn run_accel_runner(runner: &Path) -> Result<(), String> {
    let binary = link_accel_runner(runner)?;
    let status = Command::new(&binary)
        .status()
        .map_err(|e| format!("cannot start GPU runner '{}': {e}", binary.display()))?;
    if !status.success() {
        return Err(format!("GPU runner failed ({status})"));
    }
    Ok(())
}

/// Determine the output `.ll` file path from the input path and optional output directory.
fn determine_out_path(file_path: &str, out_dir: Option<&str>) -> Result<String, String> {
    let p = Path::new(file_path);
    let base = p
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("cannot determine output path from '{}'", file_path))?;

    let parent = out_dir
        .map(Path::new)
        .unwrap_or_else(|| runner_directory(p));
    Ok(parent
        .join(format!("{base}.ll"))
        .to_string_lossy()
        .into_owned())
}

/// 2026-09-22: whether any top-level item is an authored machine entry —
/// a `bootstrap node` (Transaction with the bootstrap modifier) or a
/// `bootstrap bad` (BadFn with the bootstrap flag).
fn has_bootstrap_entry(items: &[briev_compiler::ast::TopLevel]) -> bool {
    use briev_compiler::ast::top::TopLevel;
    items.iter().any(|i| match i {
        TopLevel::BadFn(bf) => bf.bootstrap,
        TopLevel::Transaction(t) => t.modifiers.iter().any(|m| m.name == "bootstrap"),
        _ => false,
    })
}

/// 2026-09-21: Compile `bad fn` bodies through the bad backend.
/// Each BadFn's body is a standalone .bad program compiled for the
/// target triple; the resulting .o files are linked into the binary.
/// Build param_env for one `bad fn`: each .bv param name →
/// Bound::Token(register), integer params through abi_args, float params
/// through abi_args_fp. A bootstrap entry is a machine entry, not an ABI
/// function — no params bind (it owns sp/vector-table/handoff itself). A
/// NON-bootstrap bad fn is CALLED FROM .bv code, where the LLVM call
/// passes the implicit %state pointer as the FIRST ABI arg — so the real
/// params start at register index 1 (a1/x1), not 0.
fn bad_param_env(
    bf: &briev_compiler::ast::top::BadFn,
    abi_args: &[String],
    abi_args_fp: &[String],
) -> std::collections::HashMap<String, briev_compiler::backend::bad::lower::Bound> {
    use briev_compiler::backend::bad::lower::Bound;
    let mut param_env = std::collections::HashMap::new();
    let mut r_idx = if bf.bootstrap { 0usize } else { 1usize };
    let mut f_idx = 0usize;
    for (pname, pty) in &bf.params {
        let type_name = pty.to_string();
        let is_float = type_name.starts_with("Float")
            || type_name.starts_with("F32")
            || type_name.starts_with("F64")
            || type_name == "Double";
        let reg = if is_float {
            let r = abi_args_fp
                .get(f_idx)
                .cloned()
                .unwrap_or_else(|| format!("f{f_idx}"));
            f_idx += 1;
            r
        } else {
            let r = abi_args
                .get(r_idx)
                .cloned()
                .unwrap_or_else(|| format!("r{r_idx}"));
            r_idx += 1;
            r
        };
        param_env.insert(pname.clone(), Bound::Token(reg));
    }
    param_env
}

fn compile_bad_fn_objects(
    items: &[briev_compiler::ast::TopLevel],
    target_triple: &str,
    bad_imports: &[std::path::PathBuf],
    base_dir: Option<std::path::PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    use briev_compiler::ast::top::TopLevel;
    let mut objects = Vec::new();
    let mut setup = None;

    for item in items {
        let bf = match item {
            TopLevel::BadFn(bf) => bf,
            _ => continue,
        };
        // 2026-10-01 (bad-ptx-family plan M2/M4): a `bad<ptx> fn` is a
        // GPU kernel unit, not a host object — the accel bridge compiles
        // it for the ptx family and merges it by node name. Compiling it
        // here would emit a dead host function with the same symbol.
        if bf.target.is_some() {
            continue;
        }
        let (family, cache_dir, abi_args, abi_args_fp) = setup.get_or_insert_with(|| {
            let family = target_triple.split('-').next().unwrap_or(target_triple);
            let cache_dir = get_ffi_cache_dir();
            // Register parameter bindings per target family.
            let (_, regs) = briev_compiler::backend::bad::registries();
            let abi_args = regs.abi_args(family);
            let abi_args_fp = regs.abi_args_fp(family);
            (family, cache_dir, abi_args, abi_args_fp)
        });
        // Build param_env: each .bv param name → Bound::Token(register).
        // See bad_param_env for the ABI index rules (bootstrap = no
        // params; .bv-called fns start at register index 1 — the LLVM
        // call passes the implicit %state pointer as the first ABI arg).
        let param_env = bad_param_env(bf, abi_args, abi_args_fp);
        // Parse + lower the .bad body.
        // 2026-09-22 (per-arch stdlib boot entries): prepend the .bv-top-level
        // `.bad` imports so the body's `call uart_init` resolves the imported
        // named raw blocks; base_dir lets relative import paths resolve.
        let mut body = String::new();
        for import in bad_imports {
            body.push_str(&format!("import \"{}\"\n", import.display()));
        }
        body.push_str(&bf.body);
        let asm =
            briev_compiler::backend::bad::generate_bad_fn(briev_compiler::backend::bad::BadFnReq {
                body: &body,
                target_triple,
                param_env,
                bootstrap: bf.bootstrap,
                name: &bf.name,
                base_dir: base_dir.clone(),
            })
            .map_err(|e| format!("bad fn `{}`: {}", bf.name, e))?;
        // Assemble to .o.
        // 2026-09-22: the cache key includes a content hash — two
        // programs with the same bootstrap entry name must not collide
        // (Reset_Handler from boot_mps2 vs bootloader are different code).
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            bf.body.hash(&mut h);
            format!("{:016x}", h.finish())
        };
        let o_path = cache_dir.join(format!("{}_{}_{}.o", bf.name, family, &hash[..8]));
        briev_compiler::backend::bad::assemble(&asm, target_triple, &o_path)
            .map_err(|e| format!("bad fn `{}` assemble: {}", bf.name, e))?;
        objects.push(o_path);
    }
    Ok(objects)
}

/// 2026-07-16: P4 — Collect extra object files from ForeignBinding FromSpec paths.
/// Each frgn declaration with a .c/.so/.a/etc. path triggers compilation or direct
/// inclusion. The resolver is used to resolve compiler-relative <name> paths.
fn collect_extra_objects(
    items: &[briev_compiler::ast::TopLevel],
    resolver: &briev_compiler::import_resolver::ImportResolver,
    skip_briev_rt: bool,
    safe_mode: bool,
    native_inputs: &mut Vec<PathBuf>,
) -> Result<Vec<PathBuf>, String> {
    let cache_dir = get_ffi_cache_dir();
    let mut objects = Vec::new();
    for item in items {
        let fb = match item {
            briev_compiler::ast::TopLevel::ForeignBinding(fb) => fb,
            _ => continue,
        };
        let ext = fb.from.extension();
        // 2026-08-04 (Phase 4, .ebv heap reframe): for .ebv freestanding
        // targets, skip briev_rt.c — the .ebv stdlib provides the symbols
        // (int_to_str, etc.) as Briev defns over the static bump arena.
        if skip_briev_rt && ext.as_deref() == Some("c") {
            let from_str = fb.from.as_str();
            if from_str.contains("briev_rt") || from_str.contains("lib/runtime") {
                continue;
            }
        }
        // 2026-07-26: Check registry directory first for <name> lookups,
        // then fall back to stdlib path, then use the name as a direct path.
        let resolved_path = || -> PathBuf {
            let from_str = fb.from.as_str();
            // Check registry for CompilerRegistry entries (<name>)
            if let briev_compiler::ast::top::FromSpec::CompilerRegistry(_) = &fb.from {
                if let Some(reg_path) = briev_compiler::registry::find_registry_entry(&from_str) {
                    return reg_path;
                }
            }
            resolver
                .resolve_stdlib_relative_path(&from_str)
                .unwrap_or_else(|| PathBuf::from(from_str))
        };
        match ext.as_deref() {
            Some("c") | Some("cpp") | Some("cc") | Some("cxx") | Some("m") => {
                let src = resolved_path();
                let obj = compile_source_to_object(&src, &cache_dir, safe_mode)?;
                native_inputs.push(src);
                objects.push(obj);
            }
            Some("so") | Some("dylib") | Some("a") | Some("o") => {
                let path = resolved_path();
                native_inputs.push(path.clone());
                objects.push(path);
            }
            _ => {}
        }
    }
    Ok(objects)
}

/// 2026-07-16: P4 — Get or create the FFI object cache directory.
fn get_ffi_cache_dir() -> PathBuf {
    let base = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("briev-compiler")
        .join("ffi");
    std::fs::create_dir_all(&base).ok();
    base
}

/// #278: compile the opt-in reactor trace runtime only for exercised builds.
/// Keeping it a separate object means default builds link exactly the same
/// inputs and never pull the helper code into the binary.
fn append_reactor_trace_runtime(
    opts: &BuildOptions,
    objects: &mut Vec<PathBuf>,
) -> Result<(), String> {
    if !opts.reactor_trace_active() {
        return Ok(());
    }
    let source = briev_compiler::resource_root().join("lib/runtime/briev_reactor_trace.c");
    let object = compile_source_to_object(&source, &get_ffi_cache_dir(), opts.safe_mode)?;
    objects.push(object);
    Ok(())
}

/// 2026-07-16: P4 — Compile a C/C++ source to a .o object file.
/// Content-hash cached at ~/.cache/briev-compiler/ffi/<hash>.o.
fn compile_source_to_object(
    source_path: &Path,
    cache_dir: &Path,
    safe_mode: bool,
) -> Result<PathBuf, String> {
    let content = std::fs::read(source_path)
        .map_err(|e| format!("cannot read '{}': {}", source_path.display(), e))?;
    // 2026-07-26: Include compiler flags in the cache key so flag changes
    // (e.g. -flto) produce fresh cache entries instead of reusing stale ones.
    // 2026-11-15 (issue #9): safe_mode is part of the key too — -O0 objects
    // must not be cached under the -O3 hash.
    let mut hasher = blake3::Hasher::new();
    hasher.update(&content);
    if safe_mode {
        hasher.update(b":safe:O0");
    } else {
        hasher.update(b":flto:fPIC");
    }
    let hash = hasher.finalize();
    let cache_path = cache_dir.join(format!("{}.o", hash.to_hex()));
    if cache_path.exists() {
        return Ok(cache_path);
    }
    let ext = source_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let lang_flag = match ext {
        "c" | "m" => "c",
        "cpp" | "cc" | "cxx" => "c++",
        _ => {
            return Err(format!(
                "unknown source extension '{}' for '{}'",
                ext,
                source_path.display()
            ));
        }
    };
    // 2026-11-15 (issue #9): --safe selects conservative flags for the
    // frgn C compilation — -O0, no -flto, no -ffast-math, -march=x86-64
    // (the generic x86-64 baseline; 'generic' is not a valid target CPU).
    let flags: Vec<&str> = if safe_mode {
        vec![
            "-O0",
            "-march=x86-64",
            "-fPIC",
            "-x",
            lang_flag,
            "-c",
            source_path.to_str().unwrap(),
            "-o",
            cache_path.to_str().unwrap(),
        ]
    } else {
        vec![
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fPIC",
            "-x",
            lang_flag,
            "-c",
            source_path.to_str().unwrap(),
            "-o",
            cache_path.to_str().unwrap(),
        ]
    };
    let status = Command::new("clang")
        .args(&flags)
        .status()
        .map_err(|e| format!("failed to invoke clang (is it installed?): {}", e))?;
    if !status.success() {
        return Err(format!(
            "clang failed to compile '{}'",
            source_path.display()
        ));
    }
    Ok(cache_path)
}

/// Compile a `.ll` file to a binary using clang.
///
/// 2026-07-26: Added `protocol_libs` parameter — library names from
/// `from #System` frgns are passed as `-l<lib>` flags to clang.
/// Inputs to `compile_ll_to_binary` beyond the two paths — bundled so
/// the fn stays within the 6-param analysis bound (2026-09-22: the
/// bad-fn/bootstrap additions grew the list to 7).
struct LinkInputs<'a> {
    extra_objects: &'a [PathBuf],
    protocol_libs: &'a [String],
    shared: bool,
    bad_objects: &'a [PathBuf],
    bootstrap_entry: Option<&'a str>,
    /// 2026-11-15 (issue #9): conservative compile profile (--safe).
    safe_mode: bool,
    /// 2026-11-18 (W1-B): explicit `--march=<cpu>` override. Takes precedence
    /// over the per-target march in config/targets.dbvl.
    march_override: Option<&'a str>,
}

/// 2026-10-27: reject invalid emitted IR before clang/llc. This turns
/// compiler lowering bugs (missing sret slots, width mismatches, undefined SSA)
/// into Briev diagnostics instead of clang errors or runtime traps.
fn verify_emitted_ir(ll_path: &str) -> Result<(), String> {
    // 2026-11-18: the verdict is rendered by `ir_verify` so every path (build,
    // `--llvm`, `check --validate`) says the same thing: what LLVM objected to,
    // the offending instruction, and that the defect is the compiler's — not a
    // raw `opt` dump naming a register the author never wrote.
    let ir = std::fs::read_to_string(ll_path)
        .map_err(|e| format!("cannot read '{}': {}", ll_path, e))?;
    match briev_compiler::ir_verify::verify_llvm_ir(&ir, ll_path, ll_path) {
        briev_compiler::ir_verify::IrVerify::Ok { ran } => {
            if !ran {
                eprintln!(
                    "note: no LLVM verifier (opt/clang) on PATH — skipped the emitted-IR check"
                );
            }
            Ok(())
        }
        briev_compiler::ir_verify::IrVerify::Invalid(msg) => Err(msg),
    }
}

fn compile_ll_to_binary(
    ll_path: &str,
    binary_path: &str,
    deps: &mut Option<crate::test_cache::Inputs>,
    inputs: LinkInputs<'_>,
) -> Result<(), String> {
    let LinkInputs {
        extra_objects,
        protocol_libs,
        shared,
        bad_objects,
        bootstrap_entry,
        safe_mode,
        march_override,
    } = inputs;
    verify_emitted_ir(ll_path)?;
    let ll_text = std::fs::read_to_string(ll_path)
        .map_err(|e| format!("cannot read '{}': {}", ll_path, e))?;
    // Extract target triple from the IR (first line: target triple = "..."`)
    let triple = ll_text
        .lines()
        .find(|l| l.starts_with("target triple"))
        .and_then(|l| {
            let start = l.find('"')?.checked_add(1)?;
            let end = l.rfind('"')?;
            Some(l[start..end].to_string())
        })
        .unwrap_or_else(|| "x86_64-unknown-linux-gnu".to_string());
    let mut cmd = Command::new("clang");
    // 2026-09-13 (rv64 capability kernel): cross-compilation support.
    // For non-native triples, pass --target=<triple> so clang selects the
    // correct assembler/linker and sysroot. For freestanding triples (non-linux),
    // pass -ffreestanding (implies -nobuiltininc, freestanding libc semantics).
    if !triple.contains("linux") || triple.contains("unknown") {
        cmd.arg(format!("--target={}", triple));
    }
    // 2026-07-26: briev_rt.c is no longer hardcoded here — frgn declarations in
    // stdlib (e.g., `frgn __print_int from "lib/runtime/briev_rt.c"`) are compiled
    // by collect_extra_objects and passed via extra_objects. This removes the
    // duplicate symbol error that occurred when briev_rt.c was compiled twice.
    // 2026-11-15 (issue #9): --safe selects a conservative profile —
    // -O0, no -flto, no -ffast-math, -march=generic. For triaging
    // large-IR instability without optimizer interference.
    if shared {
        if safe_mode {
            cmd.args(["-O0", "-shared", "-fPIC", ll_path]);
        } else {
            cmd.args(["-O3", "-flto", "-shared", "-fPIC", ll_path]);
        }
    } else if safe_mode {
        // 2026-11-15: -march=x86-64 is the GENERIC x86-64 baseline (no
        // native CPU features) — the conservative counterpart to
        // -march=native. 'generic' is not a valid clang target CPU.
        cmd.arg("-O0");
        cmd.args(["-march=x86-64", ll_path]);
    } else {
        cmd.arg("-O3");
        cmd.arg("-flto");
        // 2026-11-18 (W1-B, native-flake root cause): the `-march` CPU target
        // is a deployment-target property, not a build-host property. The
        // ISA a binary runs on is declared per-target in config/targets.dbvl
        // (`TargetSettings.march`), never inherited from the machine that
        // built it. Precedence: (1) `--march=<cpu>` CLI flag, (2) per-target
        // config, (3) conservative default (`x86-64-v3` for x86_64-linux —
        // SSE4.2+AVX, widely available, no AVX-512/AMX which is the feature
        // set that intermittently SIGILLs on GitHub runners under
        // `-march=native`). Cross-compilation targets get no `-march` (the
        // `--target` triple selects the assembler/linker; `-march` is an
        // x86/aarch64 concept, invalid for riscv64/wasm/spirv).
        let is_native = triple.starts_with("x86_64") || triple.contains("linux");
        if is_native {
            // 2026-11-18 (W1-B): default is `x86-64-v3` — the deterministic
            // feature-set baseline (SSE4.2 + AVX + AVX2 + FMA; no AVX-512/
            // AMX). clang/LLVM accepts feature-set levels as `-march` values
            // (x86-64-v2/v3/v4 are valid — see clang's own 'valid target
            // CPU values' list). A deployment-target declaration, not a
            // build-host property: every x86_64 binary runs on v3
            // regardless of which runner built it. The AVX-512/AMX feature
            // set that intermittently SIGILLs under `-march=native` is not
            // in v3, so the native-flake root cause is removed.
            let config_march = briev_compiler::config_tuning::target_settings_for(&triple)
                .march
                .clone();
            let march = march_override
                .or(config_march.as_deref())
                .unwrap_or("x86-64-v3");
            cmd.arg(format!("-march={}", march));
        }
        // 2026-12-16 (#285): let the IR carry each callable's FP licence.
        // Clang's link-wide fast-math flag can install crtfastmath, which
        // flushes subnormals even in callables with bare FP instructions.
        cmd.arg(ll_path);
    }
    // 2026-09-10 (Family F): a program whose IR carries the backend-owned
    // `_start` (module asm) and references no runtime objects is FREESTANDING
    // — link -nostdlib (no crt1, no libc) and skip the runtime objects. The
    // owned _start captures argc/argv/environ itself and exits via syscall.
    // 2026-09-22 (bootstrap-bad plan): a `bootstrap bad` entry is equally
    // freestanding — the authored machine entry replaces the owned _start
    // and needs no crt1/libc either (bad_objects links it in bare-metal).
    let freestanding = if shared {
        false
    } else {
        // The owned _start marker is the contract: the IR references no
        // briev_rt.c/libc symbols (the backend gate proved it), so the
        // runtime objects — including briev_rt.o, which the env.bv frgns
        // pull unconditionally — are droppable.
        (ll_text.contains("define void @_start() naked") || !bad_objects.is_empty())
            && protocol_libs.is_empty()
    };
    if freestanding {
        apply_freestanding(&mut cmd, &triple, &ll_text, bad_objects, bootstrap_entry)?;
    } else {
        // 2026-09-23 (frgn-elimination round 2): briev_rt.c is pulled by
        // frgn `from` declarations — the env frgns were its last non-tamer
        // referencers. The C-backed Data→String door (briev_bits_to_str) and
        // the bitop lanes (briev_str_band/bor/bxor/bnot) still live there
        // and are emitted via hardcoded declares, so a program that uses
        // them must link the runtime even with no frgn pulling it.
        let runtime_c = briev_compiler::resource_root().join("lib/runtime/briev_rt.c");
        let needs_runtime = [
            "@briev_bits_to_str(",
            "@briev_str_band(",
            "@briev_str_bor(",
            "@briev_str_bxor(",
            "@briev_str_bnot(",
            "@briev_free_briev_str(",
        ]
        .iter()
        .any(|sym| ll_text.contains(sym));
        let has_runtime = extra_objects
            .iter()
            .any(|o| o.to_string_lossy().contains("briev_rt"));
        if needs_runtime && !has_runtime {
            let cache_dir = get_ffi_cache_dir();
            let obj = compile_source_to_object(&runtime_c, &cache_dir, safe_mode)?;
            cmd.arg(obj.as_os_str());
        }
        for obj in extra_objects {
            cmd.arg(obj.as_os_str());
        }
    }
    // 2026-07-26: Link protocol-based libraries (from #System).
    // The clang driver adds these as -l<name> flags to the linker.
    for lib in protocol_libs {
        cmd.arg(format!("-l{}", lib));
    }
    cmd.arg("-o").arg(binary_path);
    if !freestanding {
        cmd.args(["-lm", "-ldl"]);
    }
    let status = crate::test_cache::link(cmd, protocol_libs, deps).map_err(|e| {
        format!(
            "failed to invoke clang: {} (is clang installed? use --llvm to emit IR only)",
            e
        )
    })?;

    if !status.success() {
        return Err(format!(
            "clang failed to compile '{}' to binary '{}'",
            ll_path, binary_path,
        ));
    }

    println!("wrote {}", binary_path);
    Ok(())
}

/// Freestanding link flags: -nostdlib family, cross lld selection,
/// linker-script passthrough, per-arch compiler-rt shims, bad objects,
/// and the bootstrap entry symbol (2026-09-13/09-14/09-22 rationale
/// comments preserved with each block).
fn apply_freestanding(
    cmd: &mut Command,
    triple: &str,
    ll_text: &str,
    bad_objects: &[PathBuf],
    bootstrap_entry: Option<&str>,
) -> Result<(), String> {
    cmd.args(["-nostdlib", "-no-pie", "-ffreestanding"]);
    // 2026-09-13: for non-linux targets, use lld (GNU ld may not support
    // the target arch — e.g. riscv64 emulation is missing from binutils ld)
    // and the medany code model — QEMU virt RAM sits at 0x80000000, which
    // overflows medlow's signed-32-bit %hi/%lo addressing (the Linux
    // kernel / OpenSBI need medany for the same reason).
    if !triple.contains("linux") {
        cmd.arg("-fuse-ld=lld");
        if triple.starts_with("riscv64") {
            cmd.arg("-mcmodel=medany");
        }
        // 2026-09-22 (aarch64 universal target): clang's aarch64 driver
        // falls through to the host gcc (collect2) which cannot link
        // aarch64 objects. Pin lld's machine emulation + static output
        // so the driver stays on lld.
        if triple.starts_with("aarch64") {
            cmd.arg("-Wl,-m,aarch64elf");
            cmd.arg("-static");
        }
    }
    // 2026-09-13 (rv64 capability kernel): linker script passthrough.
    // Read the linker script path from the IR (the backend emits a module
    // asm comment `; linker: <path>` when configured). If present, pass
    // -T <path> to the linker.
    if let Some(ld_path) = ll_text
        .lines()
        .find(|l| l.contains("; linker: "))
        .and_then(|l| {
            let start = l.find("; linker: ")?.checked_add(10)?;
            Some(l[start..].trim().to_string())
        })
    {
        cmd.arg(format!("-T{}", ld_path));
    }
    add_compiler_rt(cmd, triple);
    // 2026-09-22 (bootstrap-bad plan): bad fn / `bootstrap bad` objects
    // link in the freestanding path too — a bootstrap entry lives there.
    for obj in bad_objects {
        cmd.arg(obj.as_os_str());
    }
    // A `bootstrap bad` is the authored entry — the linker must enter at
    // its symbol (no owned _start exists).
    if let Some(entry) = bootstrap_entry {
        cmd.arg(format!("-Wl,-e,{entry}"));
    }
    Ok(())
}

/// Per-arch compiler-rt shims (unsigned division/modulo intrinsics LLVM
/// emits; ARM's division entries are .S under the AEABI convention).
fn add_compiler_rt(cmd: &mut Command, triple: &str) {
    let root = briev_compiler::resource_root();
    // 2026-09-13: riscv64 bare-metal needs compiler_rt_rv64.c (QEMU virt
    // medany addressing — see apply_freestanding).
    if triple.starts_with("riscv64") {
        let crt_path = root.join("lib/runtime/compiler_rt_rv64.c");
        if crt_path.exists() {
            cmd.arg(crt_path);
        }
    }
    // 2026-09-14 (rv64-finish plan Phase 5): ARM bare-metal — same
    // compiler-rt need, AEABI ABI names (no hardware divider on
    // Cortex-M3; LLVM emits __aeabi_ldivmod/__aeabi_memclr8). The
    // division entries are assembly (.S): LLVM calls them with the
    // AEABI register convention, which C cannot express.
    if triple.starts_with("thumb") || triple.starts_with("arm") {
        for shim in [
            "lib/runtime/compiler_rt_arm.c",
            "lib/runtime/compiler_rt_arm.S",
        ] {
            let crt_path = root.join(shim);
            if crt_path.exists() {
                cmd.arg(crt_path);
            }
        }
    }
}

/// Compile LLVM IR to a linkable static library (`ar rcs lib<name>.a`),
/// plus a PIC `.so` for c_abi hosts. 2026-08-03: the `--library` on-ramp —
/// exported defns become C-callable symbols, `__briev_init_state()` returns
/// a state handle.
///
/// The .a is gcc-linkable: it packages the bridge .o (real ELF from llc)
/// plus a NON-LTO briev_rt.o. frgn-derived objects are LTO bitcode (clang
/// -flto) and live in the .so; plain C hosts link the .a. Bridges with
/// custom C frgns use the .so / clang.
fn compile_ll_to_library(
    ll_path: &str,
    base: &str,
    _extra_objects: &[PathBuf],
) -> Result<(), String> {
    // Step 1: optimize the IR, then codegen. 2026-08-03: `llc -O3` alone did
    // NOT SROA the txn allocas in this LLVM (18.1.3) — the loop kept stack
    // slots (2.2× slower than native). Running the IR pipeline via
    // `opt -passes='default<O3>'` first produces the tight SSA loop, then
    // llc codegens it.
    let opt_path = format!("{}.opt.ll", base);
    let mut opt = Command::new("opt");
    opt.args(["-S", "-passes=default<O3>", "-o", &opt_path, ll_path]);
    let status = opt
        .status()
        .map_err(|e| format!("failed to invoke opt: {}", e))?;
    if !status.success() {
        let _ = std::fs::remove_file(&opt_path);
        return Err(format!("opt failed for '{}'", ll_path));
    }
    let o_path = format!("{}.o", base);
    let mut llc = Command::new("llc");
    llc.args([
        "-O2",
        "-filetype=obj",
        "-relocation-model=pic",
        "-o",
        &o_path,
        &opt_path,
    ]);
    let status = llc
        .status()
        .map_err(|e| format!("failed to invoke llc: {}", e))?;
    let _ = std::fs::remove_file(&opt_path);
    if !status.success() {
        return Err(format!("llc failed for '{}'", ll_path));
    }

    // Step 2: compile briev_rt.c WITHOUT -flto → a real object plain C hosts
    // can link (frgn-derived objects are LTO bitcode and cannot be read by
    // gcc). The .ll references the runtime transitively even when the bridge
    // declares no explicit frgn from briev_rt.c.
    let manifest = briev_compiler::resource_root();
    let rt_c = manifest.join("lib/runtime/briev_rt.c");
    let rt_o = format!("{}.briev_rt.o", base);
    let mut cc_rt = Command::new("cc");
    cc_rt.args(["-c", "-fPIC", "-o", &rt_o]);
    cc_rt.arg(&rt_c);
    let status = cc_rt
        .status()
        .map_err(|e| format!("failed to invoke cc: {}", e))?;
    if !status.success() {
        return Err(format!("cc failed for '{}'", rt_c.display()));
    }

    // Step 3: ar rcs lib<name>.a <base>.o briev_rt.o
    let base_path = std::path::Path::new(base);
    let a_name = match base_path.file_name().and_then(|s| s.to_str()) {
        Some(stem) => format!("lib{}.a", stem),
        None => format!("lib{}.a", base),
    };
    let a_path = base_path
        .parent()
        .map(|p| p.join(&a_name))
        .unwrap_or_else(|| std::path::PathBuf::from(&a_name));
    let mut ar = Command::new("ar");
    ar.arg("rcs").arg(&a_path);
    ar.arg(&o_path);
    ar.arg(&rt_o);
    let status = ar
        .status()
        .map_err(|e| format!("failed to invoke ar: {}", e))?;
    if !status.success() {
        return Err(format!("ar failed for '{}'", a_path.display()));
    }
    println!("wrote {}", a_path.display());

    // Step 4: PIC .so for c_abi hosts (python/node ctypes/ffi-napi).
    // Links the .ll (LTO) + frgn-derived runtime objects via clang — NOT
    // the llc .o (that would duplicate every symbol).
    let so_path = format!("{}.so", base);
    let mut clang = Command::new("clang");
    clang.args(["-O3", "-flto", "-shared", "-fPIC", ll_path]);
    clang.arg(&rt_o);
    clang.args(["-o", &so_path, "-lm"]);
    let status = clang
        .status()
        .map_err(|e| format!("failed to invoke clang: {}", e))?;
    if !status.success() {
        return Err(format!("clang failed to link '{}'", so_path));
    }
    println!("wrote {}", so_path);
    Ok(())
}

/// Compile LLVM IR (.ll) to WASM binary (.wasm) using llc.
/// 2026-07-26: Phase 5 — Called for BackendKind::Webstack after codegen.
/// The .ll file must have been emitted with wasm32 target triple.
/// Uses `llc -march=wasm32 -filetype=obj` to produce a .o, then
/// `wasm-ld` to link into .wasm. This avoids needing a wasm32 clang.
fn compile_wasm(ll_path: &str, wasm_path: &str, exports: &[String]) -> Result<(), String> {
    verify_emitted_ir(ll_path)?;
    // 2026-10-25: llc alone does not eliminate self-tail recursion. Ordinary
    // catalogue scans exhausted the WASM stack. Promote local slots and run
    // LLVM's proof-preserving tail-call pass before instruction selection.
    // Retire this stage only when the shared lowering guarantees bounded stack.
    let lowered_path = format!("{}.lowered.ll", wasm_path);
    let optimized = Command::new("opt")
        .args([
            "-S",
            "-passes=mem2reg,tailcallelim",
            ll_path,
            "-o",
            &lowered_path,
        ])
        .status()
        .map_err(|error| {
            format!("Could not run LLVM opt: {error}. Install llvm-tools or use --emit-ir-only.")
        })?;
    if !optimized.success() {
        let _ = std::fs::remove_file(&lowered_path);
        return Err(format!(
            "LLVM could not lower '{ll_path}' for WebAssembly. Check the emitted IR diagnostics."
        ));
    }
    // Step 1: compile .ll to .wasm object file
    let obj_path = format!("{}.o", wasm_path);
    let mut assemble = Command::new("llc");
    assemble.args([
        "-march=wasm32",
        "-filetype=obj",
        &lowered_path,
        "-o",
        &obj_path,
    ]);
    let status = assemble.status().map_err(|e| {
        format!(
            "failed to invoke llc: {} (install llvm-tools or use --emit-ir-only)",
            e
        )
    })?;
    if !status.success() {
        return Err(format!(
            "llc failed to compile '{}' to WASM object",
            ll_path
        ));
    }
    // Step 2: link .o to .wasm — export the reactive entry points the JS shim
    // calls (state_layout + every txn/definition). wasm-ld exports nothing by
    // default; without these the generated module is a dead object.
    let linker = resolve_wasm_linker()?;
    let mut link = Command::new(linker);
    link.args([
        "--no-entry",
        "--allow-undefined",
        "-o",
        wasm_path,
        &obj_path,
    ]);
    for name in exports {
        link.arg(format!("--export={}", name));
    }
    let status = link.status().map_err(|e| {
        format!(
            "failed to invoke wasm-ld: {} (install wasm-ld or use --emit-ir-only)",
            e
        )
    })?;
    if !status.success() {
        let _ = std::fs::remove_file(&obj_path);
        return Err(format!("wasm-ld failed to link '{}'", wasm_path));
    }
    // Clean up intermediate object
    let _ = std::fs::remove_file(&obj_path);
    let _ = std::fs::remove_file(&lowered_path);
    println!("wrote {}", wasm_path);
    Ok(())
}

/// Resolve the WebAssembly linker paired with the installed Clang toolchain.
/// LLVM packages commonly install only a versioned `wasm-ld-N` executable;
/// Clang reports the matching path without requiring the compiler to guess
/// the LLVM version or depend on an unversioned symlink.
fn resolve_wasm_linker() -> Result<String, String> {
    if Command::new("wasm-ld").arg("--version").output().is_ok() {
        return Ok("wasm-ld".to_string());
    }
    let output = Command::new("clang")
        .arg("-print-prog-name=wasm-ld")
        .output()
        .map_err(|e| format!("failed to locate wasm-ld through clang: {}", e))?;
    if !output.status.success() {
        return Err("clang could not resolve its wasm-ld linker".to_string());
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if path.is_empty() || path == "wasm-ld" || !std::path::Path::new(&path).is_file() {
        return Err(format!(
            "clang reported unavailable WebAssembly linker '{}'; install wasm-ld or use --emit-ir-only",
            path
        ));
    }
    Ok(path)
}

/// The effective view HTML: the `<view>` tag / `--html` value when present;
/// else the `render Root` container fragment (2026-08-12, 2b3 — component
/// fragments are mounted via tags, so the Root container is the view, not the
/// concatenation of every fragment); else the legacy concatenation of render
/// attachments.

/// Lex + parse + resolve imports + typecheck, returning items and universe.

/// Load TargetConfig, respecting --config-dir when set in opts.
/// 2026-07-16: P1 — Runtime config directory overrides compile-time baked.

/// Lex the source into tokens with source spans.
/// 2026-07-16: Fixed — use actual spans from logos instead of 0..0.

/// 2026-08-06 (Phase 3): Lex `source`, routing `.f`-profile sources through
/// the token-aware layout frontend first. `.f` sources delimit blocks with
/// indentation; the layout pass synthesizes braces/semicolons so the parser
/// produces the SAME AST as canonical brace syntax. The canonical path is
/// untouched (build-safe additive routing).

/// Parse tokens into an AST.

/// 2026-07-20: Validate type parameter bounds (K: String, V: Float).
/// Checks that types declaring bounded type params have at least one
/// operator referencing the bound hashword in their params.

/// Type-check the program against a TypeUniverse.

#[cfg(test)]
mod tests {
    #[test]
    fn emitted_ir_verifier_rejects_invalid_module() {
        let path = std::env::temp_dir().join(format!("briev-invalid-{}.ll", std::process::id()));
        std::fs::write(&path, "define i32 @bad() {\n  ret void\n}\n").unwrap();
        let result = super::verify_emitted_ir(path.to_str().unwrap());
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err(), "invalid IR must be rejected");
        let message = result.unwrap_err();
        // 2026-11-18: the verdict is now rendered by `ir_verify::render`, which
        // says "the compiler produced invalid IR for '<file>' / why: LLVM
        // rejected the module: …" and keeps the .ll as evidence. Pin that
        // contract instead of the word "verification": the point is that the
        // diagnostic names the emitted-IR check AND blames the compiler, so a
        // user never reads it as their own program's fault.
        assert!(
            message.contains("invalid IR"),
            "diagnostic must identify the emitted-IR check: {message}"
        );
        assert!(
            message.contains("LLVM rejected") && message.contains("compiler"),
            "diagnostic must name LLVM and attribute the defect to the compiler: {message}"
        );
    }

    /// 2026-08-27 (Slice A): an extern source that does not exist is a hard
    /// error naming both symbol and path.
    #[test]
    fn test_extern_missing_source_is_hard_error() {
        use briev_compiler::ast::top::*;
        use briev_compiler::ast::TopLevel;
        let cell = TopLevel::Cell(CellDef {
            name: "Ghost".into(),
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            fields: vec![],
            transactions: vec![],
            definitions: vec![],
            internal_triggers: vec![],
            is_persistent: false,
            metadata: Default::default(),
            span: None,
            doc: None,
            ports_in: vec![],
            ports_out: vec![],
            pins: vec![],
            reference: None,
            extern_source: Some("/tmp/opencode/definitely-missing-uart.v".into()),
        });
        let err = copy_extern_companions(&[cell], "/tmp/opencode/probe-none.bv")
            .expect_err("missing source must fail");
        assert!(err.contains("'Ghost'"), "{err}");
        assert!(err.contains("does not exist"), "{err}");
    }

    use super::*;
    use briev_compiler::pipeline::{preprocess_source_for_path, PreprocessedSource};

    /// 2026-08-31 (plan abv-gpu-by-default B3): `.abv` assumes GPU. The
    /// extension selects the try-all compiler mode without annotations; an
    /// explicit `--accel` wins; non-.abv sources keep the default.
    #[test]
    fn abv_defaults_to_try_all_mode() {
        use briev_compiler::analysis::accel::AccelMode;
        // The extension selects GPU try-all; a non-.abv source keeps the
        // compiler default (TryKeyword) and an explicit flag wins upstream.
        assert_eq!(abv_accel_default("k.abv"), Some(AccelMode::TryAll));
        assert_eq!(abv_accel_default("path/to/k.abv"), Some(AccelMode::TryAll));
        assert_eq!(abv_accel_default("k.bv"), None);
        assert_eq!(abv_accel_default("k"), None);
    }

    /// 2026-08-18 (check/build divergence): `brievc check` on a program that
    /// imports `std/collections.bv` and calls the HashMap's generic scans
    /// (`m.keys()` → `ks.Count#()`) previously over-reported type errors
    /// ("expected List<K> for arrow assignment, found K") while `build` was
    /// clean. Two causes, both fixed: the import resolver did not walk member
    /// OUTPUT types (so `import { HashMap }` dropped `List`, referenced only in
    /// `keys()`'s return) and the typechecker's name-based `List` special-case
    /// masked the gap; and the check path was a stale lean pipeline that
    /// skipped the build path's plugin/comptime stages. check_source now runs
    /// the unified pipeline and must be clean.
    #[test]
    fn check_on_imported_generic_scans_is_clean() {
        let src = r#"
import { HashMap } from "std/collections.bv";
let m: HashMap<Int, Int> = 4;
let done: Bool = false;
node go [done == false][done == true] {
    when done == false {
        m.insert((1, 10));
        let ks: List<Int> = m.keys();
        println!(ks.Count#());
        done = true;
    };
    term;
};
"#;
        // The import resolves relative to the file's directory — write the
        // program into the workspace (tests/tier1/) so `std/collections.bv`
        // resolves exactly as a real user file would.
        let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        let dir = std::path::Path::new(&manifest).join("tests/tier1");
        std::fs::create_dir_all(&dir).expect("create tests/tier1");
        let path = dir.join("check_divergence_tmp.bv");
        std::fs::write(&path, src).expect("write fixture");
        let result = check_source(path.to_str().unwrap(), src);
        let _ = std::fs::remove_file(&path);
        result.expect("briev check must be clean on imported generic scans");
    }

    #[test]
    fn test_preprocess_source_for_path_rbv_extracts_briev_and_view() {
        let source = "let x: Int = 0;\n<view><div>ok</div></view>\n<style>.a{color:red;}</style>\n";
        let parsed = preprocess_source_for_path("/tmp/sample.rbv", source)
            .expect("rbv parse should succeed");

        assert!(parsed.briev_source.contains("let x: Int = 0;"));
        assert_eq!(parsed.view_html.as_deref(), Some("<div>ok</div>"));
        assert_eq!(parsed.style_css.as_deref(), Some(".a{color:red;}"));
    }

    #[test]
    fn test_preprocess_source_for_path_non_rbv_passthrough() {
        let source = "let x: Int = 0;\n";
        let parsed = preprocess_source_for_path("/tmp/sample.bv", source)
            .expect("bv passthrough should succeed");

        assert_eq!(parsed.briev_source, source);
        assert!(parsed.view_html.is_none());
        assert!(parsed.style_css.is_none());
    }

    #[test]
    fn test_preprocess_source_for_path_rbv_no_markup_passthrough() {
        let source = "let x: Int = 0;\n";
        let parsed = preprocess_source_for_path("/tmp/sample.rbv", source)
            .expect("logic-only rbv should pass through");

        assert_eq!(parsed.briev_source, source);
        assert!(parsed.view_html.is_none());
        assert!(parsed.style_css.is_none());
    }

    /// 2026-08-11 (view wiring): a minimal webstack `BuildOptions` for the
    /// `compile_view` unit tests.
    ///
    /// Only the values that DIFFER from `BuildOptions::default()` are stated;
    /// everything else spreads. The previous hand-rolled literal listed 58 of
    /// the struct's fields and broke the binary's test target three separate
    /// times as fields landed (`verify_ir`, then `deny_accel_cpu_fallback` +
    /// `validate_ir`, then `march_override` — each an `error[E0063]` visible
    /// only to `cargo test --all-targets`, never to `cargo test --lib`). A
    /// spread cannot rot: a new field is defaulted instead of missing.
    ///
    /// The three overrides are deliberate: webstack views always target the
    /// wasm-ish 32-bit lane, and nothing here is compiled twice from a
    /// hand-written field list.
    fn webstack_opts(file_path: &str) -> BuildOptions {
        BuildOptions {
            file_path: file_path.to_string(),
            backend: BackendKind::Webstack,
            int_bits: 32,
            ..BuildOptions::default()
        }
    }

    fn preprocessed_with_view(view_html: &str) -> PreprocessedSource {
        PreprocessedSource {
            head: None,
            briev_source: "".to_string(),
            style_css: None,
            view_html: Some(view_html.to_string()),
        }
    }

    #[test]
    fn test_compile_view_injects_ids_and_extracts_bindings() {
        let opts = webstack_opts("/tmp/app.rbv");
        let items = vec![briev_compiler::ast::TopLevel::Statement(Box::new(
            briev_compiler::ast::Statement::Let {
                name: "count".to_string(),
                names: vec![],
                ty: Some(briev_compiler::ast::Type::int()),
                expr: Some(briev_compiler::ast::Expr::Decimal(0)),
                modifiers: vec![],
            },
        ))];
        let pre = preprocessed_with_view(
            r#"<div><span b-text="count">0</span><button b-trigger:click="bump">+</button></div>"#,
        );
        let cv = compile_view(
            "/tmp/app.rbv",
            &items,
            &opts,
            &pre,
            &ViewMountSpecs {
                pools: std::collections::HashMap::new(),
                instances: std::collections::HashMap::new(),
                top_level_variants: std::collections::HashMap::new(),
            },
        )
        .expect("view compiles");
        assert!(
            !cv.bindings.is_empty(),
            "b-text/b-trigger bindings extracted"
        );
        let html = cv.modified_html.expect("modified html present");
        assert!(
            html.contains("id=\"rbv-"),
            "element IDs injected for the dom-shim: {html}"
        );
        let has_text = cv.bindings.iter().any(|b| {
            matches!(
                &b.directive,
                briev_compiler::view_compiler::Directive::Text { signal } if signal == "count"
            )
        });
        assert!(has_text, "b-text binding for count present");
    }

    #[test]
    fn test_compile_view_rejects_b_if() {
        let opts = webstack_opts("/tmp/app.rbv");
        let pre = preprocessed_with_view(r#"<div b-if="x">bad</div>"#);
        let err = compile_view(
            "/tmp/app.rbv",
            &[],
            &opts,
            &pre,
            &ViewMountSpecs {
                pools: std::collections::HashMap::new(),
                instances: std::collections::HashMap::new(),
                top_level_variants: std::collections::HashMap::new(),
            },
        )
        .unwrap_err();
        assert!(
            err.contains("`b-if` is invalid"),
            "b-if rejected per SPEC 21.4: {err}"
        );
    }

    #[test]
    fn test_compile_view_strict_rejects_undefined_signal() {
        let opts = webstack_opts("/tmp/ui.s.rbv");
        let pre = preprocessed_with_view(r#"<span b-text="nope">x</span>"#);
        let err = compile_view(
            "/tmp/ui.s.rbv",
            &[],
            &opts,
            &pre,
            &ViewMountSpecs {
                pools: std::collections::HashMap::new(),
                instances: std::collections::HashMap::new(),
                top_level_variants: std::collections::HashMap::new(),
            },
        )
        .unwrap_err();
        assert!(
            err.contains("SRBV001") && err.contains("'nope'"),
            "strict profile rejects undefined signal: {err}"
        );
    }

    #[test]
    fn test_compile_view_non_strict_undefined_signal_passes() {
        // 2026-08-11: plain .rbv builds surface ViewCompiler diagnostics as
        // warnings — SRBV reference errors are a `.s` strict-profile feature.
        let opts = webstack_opts("/tmp/app.rbv");
        let pre = preprocessed_with_view(r#"<span b-text="nope">x</span>"#);
        let cv = compile_view(
            "/tmp/app.rbv",
            &[],
            &opts,
            &pre,
            &ViewMountSpecs {
                pools: std::collections::HashMap::new(),
                instances: std::collections::HashMap::new(),
                top_level_variants: std::collections::HashMap::new(),
            },
        )
        .expect("non-strict view compiles");
        assert!(
            cv.bindings.iter().any(|b| {
                matches!(
                    &b.directive,
                    briev_compiler::view_compiler::Directive::Text { signal } if signal == "nope"
                )
            }),
            "binding still extracted (dead in the shim until the field exists)"
        );
    }

    #[test]
    fn test_compile_view_falls_back_to_render_block_html() {
        // A .bv with `render Name { ... }` and no <view> block derives its
        // view from the render attachment.
        let opts = webstack_opts("/tmp/app.bv");
        let items = vec![briev_compiler::ast::TopLevel::RenderBlock(
            briev_compiler::ast::RenderBlock {
                struct_name: "Root".to_string(),
                view_html: r#"<span b-text="count">0</span>"#.to_string(),
                span: None,
                source_path: None,
            },
        )];
        let pre = PreprocessedSource {
            head: None,
            briev_source: "".to_string(),
            style_css: None,
            view_html: None,
        };
        let cv = compile_view(
            "/tmp/app.bv",
            &items,
            &opts,
            &pre,
            &ViewMountSpecs {
                pools: std::collections::HashMap::new(),
                instances: std::collections::HashMap::new(),
                top_level_variants: std::collections::HashMap::new(),
            },
        )
        .expect("render block compiles");
        let html = cv.modified_html.expect("html from render block");
        assert!(html.contains("b-text") || html.contains("rbv-"));
        assert!(!cv.bindings.is_empty());
    }

    #[test]
    fn test_view_root_signals_derefs_projection() {
        use briev_compiler::view_compiler::{Binding, Directive};
        let bindings = vec![
            Binding {
                element_id: "a".to_string(),
                directive: Directive::Text {
                    signal: "items::Size".to_string(),
                },
            },
            Binding {
                element_id: "b".to_string(),
                directive: Directive::Text {
                    signal: "count".to_string(),
                },
            },
            Binding {
                element_id: "c".to_string(),
                directive: Directive::Trigger {
                    event: "click".to_string(),
                    txn: "bump".to_string(),
                    params: vec![],
                    scope: briev_compiler::view_compiler::TriggerScope::Element,
                },
            },
        ];
        let signals = view_root_signals(&bindings);
        assert!(signals.contains("items"), "projection derefs to root field");
        assert!(signals.contains("count"));
        assert!(
            !signals.contains("bump"),
            "triggers reference txns, not fields"
        );
    }

    #[test]
    fn test_resolve_view_callable_params_are_signature_driven() {
        let items = vec![briev_compiler::ast::TopLevel::Transaction(
            briev_compiler::ast::Transaction {
                name: "pick".to_string(),
                is_reactive: false,
                is_async: false,
                type_params: vec![],
                parameters: vec![
                    ("id".to_string(), briev_compiler::ast::Type::string()),
                    ("enabled".to_string(), briev_compiler::ast::Type::bool_()),
                ],
                output_type: None,
                outputs: Vec::new(),
                contract: briev_compiler::ast::Contract::new(
                    briev_compiler::ast::Expr::Bool(true),
                    briev_compiler::ast::Expr::Bool(true),
                ),
                body: vec![],
                metadata: std::collections::HashMap::new(),
                derivation: None,
                modifiers: vec![],
                variadic_param: None,
                span: None,
                doc: None,
            },
        )];
        let universe = TypeUniverse::new();
        let params = briev_compiler::pipeline::resolve_view_callable_params(&items, &universe);
        assert_eq!(
            params.get("pick"),
            Some(&vec![
                briev_compiler::glue::web_generator::ParamKind::String,
                briev_compiler::glue::web_generator::ParamKind::Bool,
            ])
        );
    }

    #[test]
    fn test_view_root_signals_include_every_conjunct_field() {
        use briev_compiler::view_compiler::{Binding, Directive};
        let bindings = vec![
            Binding {
                element_id: "combined".to_string(),
                directive: Directive::Show {
                    expr: "flag && other".to_string(),
                },
            },
            Binding {
                element_id: "negated".to_string(),
                directive: Directive::Hide {
                    expr: "!guard".to_string(),
                },
            },
        ];
        let signals = view_root_signals(&bindings);
        assert!(signals.contains("flag"), "{signals:?}");
        assert!(signals.contains("other"), "{signals:?}");
        assert!(signals.contains("guard"), "{signals:?}");
    }

    fn bind_test_node(
        name: &str,
        field: &str,
    ) -> briev_compiler::analysis::transition_graph::ReactorNode {
        use std::collections::HashSet;
        briev_compiler::analysis::transition_graph::ReactorNode {
            name: name.to_string(),
            is_reactive: false,
            precondition: briev_compiler::ast::Expr::Bool(true),
            body: vec![],
            bounded_pre: None,
            increments: None,
            is_pure_body: true,
            write_set: HashSet::from([field.to_string()]),
            is_effectively_pure: false,
            lexicographic_vars: vec![],
        }
    }

    fn bind_test_transaction(name: &str) -> briev_compiler::ast::TopLevel {
        briev_compiler::ast::TopLevel::Transaction(briev_compiler::ast::Transaction {
            name: name.to_string(),
            is_reactive: false,
            is_async: false,
            type_params: vec![],
            parameters: vec![("next".to_string(), briev_compiler::ast::Type::int())],
            output_type: None,
            outputs: Vec::new(),
            contract: briev_compiler::ast::Contract::new(
                briev_compiler::ast::Expr::Bool(true),
                briev_compiler::ast::Expr::Bool(true),
            ),
            body: vec![],
            metadata: std::collections::HashMap::new(),
            derivation: None,
            modifiers: vec![],
            variadic_param: None,
            span: None,
            doc: None,
        })
    }

    fn bind_test_graph(
        nodes: Vec<briev_compiler::analysis::transition_graph::ReactorNode>,
    ) -> briev_compiler::analysis::transition_graph::ReactorTransitionGraph {
        use std::collections::HashSet;
        briev_compiler::analysis::transition_graph::ReactorTransitionGraph {
            nodes,
            has_triggers: false,
            live_fields: HashSet::new(),
            has_unguarded_ffi: HashSet::new(),
        }
    }

    #[test]
    fn test_resolve_bind_routes_unique_writer() {
        // 2026-08-11 (Phase 2a2): a field written by exactly one transaction
        // resolves to that transaction with the param marshalling category.
        use briev_compiler::analysis::transition_graph::ReactorNode;
        use briev_compiler::glue::web_generator::{BindRoute, ParamKind};
        use std::collections::HashSet;

        let node = |name: &str, fields: &[&str]| ReactorNode {
            name: name.to_string(),
            is_reactive: false,
            precondition: briev_compiler::ast::Expr::Bool(true),
            body: vec![],
            bounded_pre: None,
            increments: None,
            is_pure_body: true,
            write_set: fields.iter().map(|s| s.to_string()).collect(),
            is_effectively_pure: false,
            lexicographic_vars: vec![],
        };
        let graph = briev_compiler::analysis::transition_graph::ReactorTransitionGraph {
            nodes: vec![node("set_name", &["name"])],
            has_triggers: false,
            live_fields: HashSet::new(),
            has_unguarded_ffi: HashSet::new(),
        };
        let items = vec![briev_compiler::ast::TopLevel::Transaction(
            briev_compiler::ast::Transaction {
                name: "set_name".to_string(),
                is_reactive: false,
                is_async: false,
                type_params: vec![],
                parameters: vec![(
                    "n".to_string(),
                    briev_compiler::ast::Type::Custom("String".to_string()),
                )],
                output_type: None,
                outputs: Vec::new(),
                contract: briev_compiler::ast::Contract::new(
                    briev_compiler::ast::Expr::Bool(true),
                    briev_compiler::ast::Expr::Bool(true),
                ),
                body: vec![],
                metadata: std::collections::HashMap::new(),
                derivation: None,
                modifiers: vec![],
                variadic_param: None,
                span: None,
                doc: None,
            },
        )];
        let mut universe = TypeUniverse::new();
        let routes = resolve_bind_routes(&Some(graph), &items, &mut universe, &[]);
        let route = routes
            .get("name")
            .expect("name resolves")
            .as_ref()
            .expect("no error");
        assert_eq!(route.txn, "set_name");
        assert_eq!(route.param_kind, ParamKind::String);
    }

    /// C5 component scope: each expanded mount owns its qualified binding
    /// (`Counter.0.count`, `Counter.1.count`). Equal source names in different
    /// mounts must not collapse into one route or conflict.
    #[test]
    fn component_mount_bind_scopes_are_independent() {
        use briev_compiler::glue::web_generator::ParamKind;

        let graph = bind_test_graph(vec![
            bind_test_node("set_count_0", "Counter.0.count"),
            bind_test_node("set_count_1", "Counter.1.count"),
        ]);
        let items = vec![
            bind_test_transaction("set_count_0"),
            bind_test_transaction("set_count_1"),
        ];
        let mut universe = TypeUniverse::new();
        let routes = resolve_bind_routes(&Some(graph), &items, &mut universe, &[]);

        let first = routes
            .get("Counter.0.count")
            .expect("mount 0 route")
            .as_ref()
            .expect("mount 0 has one writer");
        let second = routes
            .get("Counter.1.count")
            .expect("mount 1 route")
            .as_ref()
            .expect("mount 1 has one writer");
        assert_eq!(first.txn, "set_count_0");
        assert_eq!(second.txn, "set_count_1");
        assert_eq!(first.param_kind, ParamKind::Number);
        assert_eq!(second.param_kind, ParamKind::Number);
        assert!(
            !routes.contains_key("count"),
            "the bare source name is not a scope key"
        );
    }

    /// Two user transactions writing the same qualified component binding are
    /// still ambiguous; mount isolation does not weaken the one-writer rule.
    #[test]
    fn same_component_mount_rejects_two_writers() {
        let graph = bind_test_graph(vec![
            bind_test_node("set_a_0", "Counter.0.count"),
            bind_test_node("set_b_0", "Counter.0.count"),
        ]);
        let items = vec![
            bind_test_transaction("set_a_0"),
            bind_test_transaction("set_b_0"),
        ];
        let mut universe = TypeUniverse::new();
        let routes = resolve_bind_routes(&Some(graph), &items, &mut universe, &[]);
        let err = routes
            .get("Counter.0.count")
            .expect("qualified binding has a resolution")
            .as_ref()
            .expect_err("two writers in one component scope must fail");
        assert!(err.contains("ambiguous"), "{err}");
        assert!(err.contains("Counter.0.count"), "{err}");
        assert!(err.contains("set_a_0"), "{err}");
        assert!(err.contains("set_b_0"), "{err}");
    }

    #[test]
    fn test_resolve_bind_routes_ambiguous_and_missing() {
        // A field written by two transactions is ambiguous (SPEC 21.4 needs a
        // single proven write contract); a field no transaction writes has no
        // route at all.
        use briev_compiler::analysis::transition_graph::ReactorNode;
        use std::collections::HashSet;

        let node = |name: &str| ReactorNode {
            name: name.to_string(),
            is_reactive: false,
            precondition: briev_compiler::ast::Expr::Bool(true),
            body: vec![],
            bounded_pre: None,
            increments: None,
            is_pure_body: true,
            write_set: HashSet::from(["count".to_string()]),
            is_effectively_pure: false,
            lexicographic_vars: vec![],
        };
        let graph = briev_compiler::analysis::transition_graph::ReactorTransitionGraph {
            nodes: vec![node("w1"), node("w2")],
            has_triggers: false,
            live_fields: HashSet::new(),
            has_unguarded_ffi: HashSet::new(),
        };
        let mut universe = TypeUniverse::new();
        let routes = resolve_bind_routes(&Some(graph), &[], &mut universe, &[]);
        let err = routes
            .get("count")
            .expect("count has a resolution")
            .as_ref()
            .expect_err("ambiguous writers must error");
        assert!(err.contains("ambiguous"), "got: {err}");
    }

    /// Helper: create a temporary file with given content, run a function on its path.
    fn with_temp_file<F>(content: &str, f: F)
    where
        F: FnOnce(&Path),
    {
        let dir = std::env::temp_dir().join("briev_compile_test");
        std::fs::create_dir_all(&dir).ok();
        let path = dir.join(format!("test_{}.c", std::process::id()));
        std::fs::write(&path, content).ok();
        f(&path);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn test_compile_source_to_object_cached() {
        let content = "int foo() { return 42; }";
        with_temp_file(content, |path| {
            let cache_dir = get_ffi_cache_dir();
            // First compilation
            let result1 = compile_source_to_object(path, &cache_dir, false);
            assert!(result1.is_ok(), "first compile failed: {:?}", result1);
            let obj1 = result1.unwrap();
            assert!(obj1.exists(), "object file not created");
            // Same source → same hash → returns cached path (identical)
            let result2 = compile_source_to_object(path, &cache_dir, false);
            assert!(result2.is_ok(), "second compile failed: {:?}", result2);
            let obj2 = result2.unwrap();
            assert_eq!(obj1, obj2, "cached path should match");
        });
    }

    #[test]
    fn test_get_ffi_cache_dir_creates_dir() {
        let dir = get_ffi_cache_dir();
        assert!(dir.exists(), "cache directory should be created");
    }

    #[test]
    fn test_compile_source_to_object_bad_ext() {
        let path = Path::new("/tmp/test_bad_ext.xyz");
        std::fs::write(path, "hello").ok();
        let result = compile_source_to_object(path, &get_ffi_cache_dir(), false);
        assert!(
            result.is_err(),
            "expected compile error for unknown extension"
        );
        let _ = std::fs::remove_file(path);
    }
}
