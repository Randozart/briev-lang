// Copyright 2026 Randy Smits-Schreuder Goedheijt
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0

//! 2026-08-23 (Phase 10): the compiler FRONTEND pipeline, now in the LIB.
//!
//! Extracted verbatim from the binary's `compile` module so library
//! consumers — the SPEC §23.4 conformance sweep, integration tests, and
//! future tooling — run the REAL parse/elaborate/typecheck path instead of
//! a shallow reimplementation. Codegen and linking stay in the binary.
//!
//! Undo: move these functions back into src/compile.rs and drop this
//! module.

use crate::ast::{Expr, StageKind, TopLevel, Type};
pub use crate::backend::llvm::TrgUnresolvedAction;
use crate::lexer::Token;
use crate::plugin::PluginManager;
use crate::plugin::loader::{discover_system_plugins, extract_inline_stage_blocks};
use crate::target::{BackendKind, get_extension};
use crate::type_universe::TypeUniverse;
use crate::{analysis, dbriev, macros};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeastStage {
    Parse,
    Resolve,
    TypeCheck,
    Normalize,
    Verify,
    Alloc,
    Provenance,
    Codegen,
    Optimize,
}

impl BeastStage {
    /// Stages that have AST data (get .beast files).
    pub fn has_ast(&self) -> bool {
        matches!(
            self,
            BeastStage::Parse
                | BeastStage::Resolve
                | BeastStage::TypeCheck
                | BeastStage::Normalize
                | BeastStage::Verify
                | BeastStage::Alloc
                | BeastStage::Provenance
        )
    }

    /// Stages that have IR text data (get .ir files).
    pub fn has_ir(&self) -> bool {
        matches!(self, BeastStage::Codegen | BeastStage::Optimize)
    }
}

impl std::str::FromStr for BeastStage {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "parse" => Ok(BeastStage::Parse),
            "resolve" => Ok(BeastStage::Resolve),
            "type-check" => Ok(BeastStage::TypeCheck),
            "normalize" => Ok(BeastStage::Normalize),
            "verify" => Ok(BeastStage::Verify),
            "alloc" => Ok(BeastStage::Alloc),
            "provenance" => Ok(BeastStage::Provenance),
            "codegen" => Ok(BeastStage::Codegen),
            "optimize" => Ok(BeastStage::Optimize),
            "all" => Err("use multiple --emit-beast flags for individual stages".to_string()),
            _ => Err(format!(
                "unknown BEAST stage '{}'. Use one of: parse, resolve, type-check, \
                             normalize, verify, alloc, provenance, codegen, optimize",
                s
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeastPosition {
    Before,
    After,
}

impl BeastPosition {
    pub fn priority(self) -> u32 {
        match self {
            BeastPosition::Before => 999,
            BeastPosition::After => 0,
        }
    }
}

#[derive(Debug)]
pub struct CompiledView {
    pub bindings: Vec<crate::view_compiler::Binding>,
    /// ID-injected HTML — the dom-shim's getElementById() calls resolve
    /// against this, never the raw markup. None when the build has no view.
    pub modified_html: Option<String>,
    /// 2026-08-12 (Iterable protocol, slice 4): the `b-each` iterable FIELDS
    /// whose Briev type is a generic collection (`Applied(base, args)`) — the
    /// backend emits a `__view_items_<field>()` snapshot materializer for
    /// these (driving op Count/op At), and the dom-shim renders from the
    /// snapshot instead of vector layout bytes.
    pub collection_iterables: std::collections::HashSet<String>,
    /// 2026-08-12 (slice 4): the subset whose ELEMENT type is String — the
    /// shim decodes each snapshot word as a `[len][bytes]` string pointer.
    pub collection_string_iterables: std::collections::HashSet<String>,
    /// 2026-10-23 (struct b-each): generic collections whose element is an
    /// obj/struct. The materializer flattens these primitive fields per item.
    pub collection_struct_iterables:
        std::collections::HashMap<String, Vec<crate::glue::web_generator::CollectionElementField>>,
    pub warnings: Vec<String>,
}

/// 2026-08-12 (2b3): the view-compiler mount specs — HTML-side pool specs
/// (component type → per-mount specs) and Briev-side instance specs (instance
/// var → spec). Bundled so compile_view stays at five parameters.
pub struct ViewMountSpecs {
    /// Component type → per-mount pool specs (`<Counter />` anonymous spawns).
    pub pools:
        std::collections::HashMap<String, Vec<crate::analysis::component_instances::MountSpec>>,
    /// Briev-side instance var → spec (`<c1 />` mounts `let c1: Counter`).
    pub instances:
        std::collections::HashMap<String, crate::analysis::component_instances::MountSpec>,
    /// 2026-10-07 (member-txn-on-plain-obj-var): bare member-txn name → the
    /// emitted top-level variant (`go` → `go_router`) for a plain top-level obj
    /// var whose view `b-trigger` references the member txn. The top-level
    /// `<view>` has no mount tag to rewrite through, so the rewrite is applied
    /// to the view itself. Empty for non-plain-var programs.
    pub top_level_variants: std::collections::HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BeastFilter {
    pub stage: BeastStage,
    pub position: Option<BeastPosition>,
}

impl std::str::FromStr for BeastFilter {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some(dot) = s.find('.') {
            let stage_str = &s[..dot];
            let pos_str = &s[dot + 1..];
            let stage: BeastStage = stage_str.parse()?;
            let position = match pos_str {
                "before" => BeastPosition::Before,
                "after" => BeastPosition::After,
                _ => {
                    return Err(format!(
                        "unknown beast position '{}'. Use before, after, or omit",
                        pos_str
                    ));
                }
            };
            Ok(BeastFilter {
                stage,
                position: Some(position),
            })
        } else {
            let stage: BeastStage = s.parse()?;
            Ok(BeastFilter {
                stage,
                position: None,
            })
        }
    }
}

#[derive(Clone)]
pub struct BuildOptions {
    pub config_dir: Option<String>,
    pub file_path: String,
    pub emit_ir_only: bool,
    pub out_dir: Option<String>,
    pub optimize_budget: u64,
    /// BEAST snapshot stages to emit (--emit-beast). Empty = no emission.
    pub emit_beast_stages: Vec<BeastFilter>,
    /// 2026-11-10: emit canonical HIR text at Typed and Provenanced
    /// (--emit-hir). Debug/tooling artifact; never read back.
    pub emit_hir: bool,
    /// 2026-11-17 (issue #5): `brievc check --validate` runs the backend
    /// normalizer + codegen + `opt -passes=verify` WITHOUT linking. This
    /// closes the check/build divergence where the frontend accepts a
    /// program whose emitted IR fails LLVM verification (missing sret slot,
    /// width mismatch, undefined SSA). Default `check` (no flag) stays
    /// frontend-only and cheap — the conformance sweep depends on that.
    pub validate_ir: bool,
    /// Selected backend (resolved from extension + --backend flag).
    pub backend: BackendKind,
    /// Select only the Vulkan image for an explicit standalone GPU target.
    pub vulkan_only: bool,
    /// Disable automatic stdlib import (for bare-metal/no-OS targets).
    pub no_stdlib: bool,
    /// Override stdlib search path.
    pub stdlib_path: Option<String>,
    /// Plugin names to disable (CLI --disable-plugin).
    pub disable_plugins: Vec<String>,
    /// Plugin names to enable exclusively (CLI --enable-plugin).
    pub enable_plugins: Vec<String>,
    /// Action on unresolved dynamic trigger target (--error-unresolved-trg).
    pub trg_unresolved_action: TrgUnresolvedAction,
    /// 2026-09-12 (causal DAG): print the "what fires into what" report
    /// (--explain-causality). Silent by default.
    pub explain_causality: bool,
    /// Report the worker gate verdict and effective placement.
    pub explain_thread: bool,
    /// Report the frontend's ownership and region decisions.
    pub explain_reclaim: bool,
    /// Print the accelerator eligibility report (--explain=accel).
    pub explain_accel: bool,
    /// 2026-07-16: P4 — Pre-compiled .o / .so / .a objects linked into the binary.
    pub extra_objects: Vec<PathBuf>,
    /// 2026-07-18: Build a shared library (.so) instead of an executable.
    pub shared: bool,
    /// 2026-09-01 (plan gpu-backend-hardening Track A): `brievc run x.abv` —
    /// after kernel emission, drive the GPU runtime IN-PROCESS (the RT is
    /// linked into brievc) instead of writing a runner .c file. The SPIR-V
    /// backend arm branches to the run phase machine when this is set.
    pub run: bool,
    /// 2026-08-03: Build a linkable static library (.a) — the `extern "C"`
    /// on-ramp. Runs the full backend in library_mode (emit_library_shim
    /// with __briev_init_state/__glue_release), packages .o + runtime into
    /// `ar rcs lib<name>.a`, and a PIC .so for c_abi hosts.
    pub library_mode: bool,
    /// 2026-09-13 (defn-liveness emission): diagnostic override — emit every
    /// defn regardless of reachability (IR diffing, liveness A/B). See
    /// docs/architecture/defn-liveness.md.
    pub keep_all_defns: bool,
    /// 2026-07-18: SVO (Small Vector Optimization) — inline storage for
    /// small List<T> elements (≤ N where N is from svo <~ N metadata).
    /// 2026-07-22: Override path for the GLUE config (config/glue.dbv). None = use compiler-shipped default.
    pub glue_config: Option<String>,
    /// 2026-07-18: Maximum size in bytes for stack allocation (alloca).
    /// Allocations exceeding this threshold fall back to heap (malloc).
    /// Used by the runtime fallback check in emit_dynamic_alloc.
    /// Default 4096 (4KB) — safe for most stack frames.
    pub stack_threshold: u64,
    /// 2026-07-25: Native integer width for Int protocol (default 64).
    /// WASM targets should set to 32 to avoid BigInt in JavaScript.
    pub int_bits: u64,
    /// 2026-07-26: Phase 6b — CSS content from <style> block in .rbv files.
    /// Written as app.css alongside the compiled output for webstack backend.
    pub style_css: Option<String>,
    /// 2026-07-26: Phase 6b — Raw HTML from <view> block in .rbv files.
    /// Wrapped in index.html boilerplate for webstack backend.
    pub view_html: Option<String>,
    /// 2026-07-26: Phase 6b — View bindings from processed <html> template.
    /// Passed to GlueWebGenerator for DOM binding table generation.
    pub view_bindings: Vec<crate::view_compiler::Binding>,
    /// 2026-07-26: Item 3 — Enable SSR (Server-Side Rendering).
    /// Pre-renders initial state into the HTML at compile time.
    /// Only meaningful for webstack backend.
    pub ssr: bool,
    /// 2026-07-26: Item 4 — Enable dev mode (HMR support).
    /// Uses dev-shim.mjs instead of dom-shim.mjs.
    /// Only meaningful for webstack backend.
    pub dev: bool,
    /// 2026-10-06 (web bundling): emit SEPARATE web assets
    /// (`<stem>.html/.mjs/.css/.wasm/.d.ts`) instead of the default
    /// single self-contained `<stem>.html` bundle. Only meaningful for the
    /// webstack backend.
    pub split: bool,
    /// Explicit rates for selected RBV graphics entries.
    pub draw_rates: Vec<String>,
    /// 2026-07-23: Allow macros to read files (FileRead$).
    pub allow_read: bool,
    /// 2026-07-23: Allow macros to write files (FileWrite$).
    pub allow_write: bool,
    /// 2026-07-23: Allow macros to execute shell commands (ShellCmd$).
    pub allow_run: bool,
    /// 2026-07-23: Allow macros to query host hardware (SysQuery$).
    pub allow_sys_query: bool,
    /// 2026-07-23: Allow macros network access (HttpFetch$).
    pub allow_net: bool,
    /// 2026-07-23: Instruction budget for macro execution (0 = unlimited).
    pub macro_budget: u64,
    /// 2026-07-23: Print virtual filesystem contents after compilation.
    pub dump_vfs: bool,
    /// 2026-07-23: Regenerate macro-lock.toml from current plugin files.
    pub update_lockfile: bool,
    /// 2026-07-23: Print macro expansion traces after compilation.
    pub dump_traces: bool,
    /// 2026-07-23: Diff mode — show changes macros make to the AST without
    /// writing output. Acts as a dry-run: shows added/removed/modified items.
    pub diff_mode: bool,
    /// 2026-07-23: Overrides for SysQuery$ results.
    /// Populated by --sysquery <key=value> and --sysquery-file <path> flags.
    /// Also populated by --target <name> from folio.toml profiles.
    /// Empty = query real host. Later values override earlier ones.
    pub sysquery_overrides: HashMap<String, String>,
    /// 2026-07-23: Target profile name (--target). None = default/single build.
    /// Overrides are resolved from folio.toml and merged into sysquery_overrides.
    pub target: Option<String>,
    /// 2026-09-22 (--all-targets): build every folio.toml [target.*] profile.
    pub all_targets: bool,
    /// 2026-07-23: Raw --sysquery flag pairs (unresolved, for run_build).
    pub sysquery_pairs: Vec<(String, String)>,
    /// 2026-07-23: Raw --sysquery-file paths (unresolved, for run_build).
    pub sysquery_files: Vec<String>,
    /// 2026-09-02: Minimum work-item count for GPU dispatch. Shapes with
    /// fewer work items fall to the CPU loop (--accel-cpu-fallback N).
    /// None = no fallback (current default). Only applies to .bv accel paths.
    pub accel_cpu_fallback: Option<u64>,
    /// 2026-11-08 (attr plan): GPU offload policy is a compiler MODE, not
    /// program metadata (`--accel`). None = keyword-marked bodies, try mode.
    pub accel_mode: Option<crate::analysis::accel::AccelMode>,
    /// 2026-11-17: an `accel`-declared node that will not run on the device is
    /// a warning by default; this makes it a hard error
    /// (`--deny-accel-cpu-fallback`), the CI gate for the intel/GPU lanes.
    pub deny_accel_cpu_fallback: bool,
    /// 2026-11-18: verify the emitted module before it is written/linked
    /// (default ON; `--no-verify-ir` opts out). A compile step that reports
    /// success on a module LLVM rejects is a silent defect: two codegen bugs in
    /// one session were invisible for exactly that reason.
    pub verify_ir: bool,
    /// 2026-09-06 (ISR plan): the active target profile's ISR mechanism —
    /// the configured default behind mechanism-less `isr` declarations.
    /// Populated from folio.toml [target.<name>] isr_mechanism.
    pub isr_mechanism: Option<String>,
    /// 2026-09-13 (rv64 capability kernel): explicit LLVM target triple override.
    /// Set via --triple CLI flag. Takes precedence over dbvl target_triple.
    pub triple_override: Option<String>,
    /// 2026-09-13 (rv64 capability kernel): explicit linker script path override.
    /// Set via --linker-script CLI flag. Takes precedence over dbvl linker_script.
    pub linker_script_override: Option<String>,
    /// 2026-09-22 (--all-targets): the per-target linker entry symbol (the
    /// `bootstrap bad` name), carried from a folio.toml `[target.*]` profile.
    pub entry_override: Option<String>,
    /// 2026-09-22 (bootstrap-bad plan): extract the flat loadable image
    /// (objcopy -O binary) after linking — the boot-sector / firmware blob
    /// a bootloader would load.
    pub raw_bin: bool,
    /// 2026-09-22 (universal-bootstrapper plan): with `raw_bin`, skip the
    /// link and objcopy the flat image from the object directly (an
    /// MBR-style `.code16`/`.org 510` body cannot link in a 64-bit ELF).
    pub no_link: bool,
    /// 2026-10-08 (file-based routing, Part 1b): the page key for this
    /// `.rbv` file, resolved from the folio.toml `[web.pages]` section.
    /// When set, the webstack emitter stamps `data-briev-page="<key>"` on
    /// `<body>` and (in `--split` mode) writes a `<stem>.page.json`
    /// manifest. None = the page has no declared key (attr omitted, no
    /// manifest). Provenance only — the compiler never interprets the key as
    /// a route (route policy is the stdlib's, Part 2).
    pub web_page_key: Option<String>,
    /// 2026-11-11 (verify-bodies plan): prove each txn/defn BODY satisfies its
    /// own [pre][post] via the symbolic+Z3 body prover (--verify-bodies).
    /// Default off — keeps the historical consistency-only contract behaviour.
    pub verify_bodies: bool,
    /// 2026-11-12 (standalone roadmap C1): write the body-verification report as
    /// JSON to this path (--verify-report). Tooling must not parse the human
    /// diagnostics: their wording is not a contract.
    pub verify_report: Option<String>,
    /// 2026-11-15 (issue #9): conservative compile profile. `--safe` selects
    /// `-O0 -march=x86-64` (the generic x86-64 baseline; no LTO, no
    /// -ffast-math) for the clang link and the frgn object compilation.
    /// For triaging large-IR instability and reproducing backend bugs
    /// without optimizer interference.
    pub safe_mode: bool,
    /// 2026-11-18 (W1-B, native-flake root cause): explicit `-march=<cpu>`
    /// override for the link step. Takes precedence over the per-target
    /// `march` in config/targets.dbvl and over the conservative default.
    /// `--march=native` is available for local development but is never the
    /// default — the ISA a binary runs on is a deployment-target property,
    /// not a build-host property.
    pub march_override: Option<String>,
    /// #278: opt-in native reactor trace lines on stderr (`--trace-reactor`).
    /// Compile-time only; default builds emit no trace instructions.
    pub reactor_trace: bool,
    /// #278: dump the latest tick's node/guard/worker snapshot after this
    /// many milliseconds without a node firing (`--reactor-stall-ms=N`).
    pub reactor_stall_ms: Option<u64>,
    /// #278: terminate with a nonzero exit status after a stall snapshot
    /// (`--reactor-stall-abort`). Requires `reactor_stall_ms`.
    pub reactor_stall_abort: bool,
}

impl BuildOptions {
    /// True when either #278 diagnostic mode needs instrumentation emitted.
    pub fn reactor_trace_active(&self) -> bool {
        self.reactor_trace || self.reactor_stall_ms.is_some()
    }
}

/// 2026-09-25 (interop Wave 1 C3): the de-facto default option set, lifted
/// out of `check_source_for` (Rule 17 — the tree carries several hand-rolled
/// `BuildOptions { … }` literals that duplicate this field set piecewise;
/// only `check_source_for` is migrated here, the CLI/feature literals set
/// real overrides from flags and stay explicit). `file_path` and
/// `triple_override` default to empty/None and callers override them.
impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            run: false,
            config_dir: None,
            file_path: String::new(),
            emit_ir_only: false,
            validate_ir: false,
            out_dir: None,
            optimize_budget: 256,
            emit_beast_stages: vec![],
            emit_hir: false,
            backend: BackendKind::Llvm,
            vulkan_only: false,
            no_stdlib: false,
            stdlib_path: None,
            disable_plugins: vec![],
            enable_plugins: vec![],
            trg_unresolved_action: TrgUnresolvedAction::Warn,
            explain_causality: false,
            explain_thread: false,
            explain_reclaim: false,
            explain_accel: false,
            extra_objects: vec![],
            shared: false,
            library_mode: false,
            keep_all_defns: false,
            int_bits: 64,
            glue_config: None,
            stack_threshold: 4096,
            allow_read: false,
            allow_write: false,
            allow_run: false,
            allow_sys_query: false,
            allow_net: false,
            macro_budget: 0,
            dump_vfs: false,
            update_lockfile: false,
            dump_traces: false,
            diff_mode: false,
            sysquery_overrides: HashMap::new(),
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
            verify_ir: true,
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
        }
    }
}

pub struct PreprocessedSource {
    pub briev_source: String,
    pub style_css: Option<String>,
    pub view_html: Option<String>,
    pub head: Option<crate::rbv::DocumentHead>,
}

pub fn evaluate_pending_comptime(
    pm: &mut PluginManager,
    program: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
) -> Result<(), String> {
    let pending: Vec<(String, crate::ast::Expr, bool)> = pm
        .pending_comptime
        .drain()
        .map(|(k, (e, c))| (k, e, c))
        .collect();
    // 2026-07-25: Use a fresh sandbox cloned from pm for evaluation, then
    // merge back to preserve capability tracking.
    let mut sandbox = pm.sandbox.clone();
    for (name, expr, is_const) in pending {
        let val = {
            let mut pm_opt: Option<&mut PluginManager> = Some(pm);
            crate::macros::eval::eval_nav_chain(
                &expr,
                program,
                universe,
                StageKind::Parsed,
                &std::collections::HashMap::new(),
                &mut sandbox,
                &mut pm_opt,
            )?
        };
        pm.comptime_vars.insert(name, (val, is_const));
    }
    pm.sandbox = sandbox;
    Ok(())
}

/// Expand the resolved program before typing or checked HIR lowering.
/// Keep the order shared by build, check and test. The entry points own
/// import policy and snapshots of the Resolved plugin stage.
pub fn expand_resolved_program(
    items: &mut Vec<TopLevel>,
    plugins: &PluginManager,
) -> Result<(), String> {
    // Composites consume compile-time references and can introduce calls.
    resolve_comptime_refs(plugins, items)?;
    crate::plugin::composite::expand_composites(items, plugins)?;
    // Resolve reference-only derived defn bodies before specialization and
    // typing so native and reference execution share the same call body.
    crate::analysis::desugar::rewrite_derived_defn_bodies(items)?;
    // Specialization appends instances and retargets the expanded calls.
    crate::analysis::variadic_specialize::specialize_variadic(items)?;
    // #207: qualified imported variants must be rewritten before typing.
    crate::analysis::desugar::rewrite_enum_variant_access(items)?;
    // Multi-index markers become row-major arithmetic. Wildcard selectors
    // expand in declaration order or fail when the lift is unavailable.
    crate::analysis::desugar::rewrite_multi_index(items)?;
    crate::analysis::desugar::rewrite_wildcard_lift(items)
}

/// Is this (stage, position) pair requested by `--emit-beast`?
pub fn beast_requested(opts: &BuildOptions, stage: BeastStage, position: BeastPosition) -> bool {
    opts.emit_beast_stages
        .iter()
        .any(|f| f.stage == stage && (f.position.is_none() || f.position == Some(position)))
}

/// Snapshot stem for a source path (`foo.bv` → `foo`).
pub fn snapshot_base(file_path: &str) -> &str {
    file_path.strip_suffix(".bv").unwrap_or(file_path)
}

/// AST-stage snapshot: `.beast` S-expression text (human/debug artifact).
pub fn emit_beast_snapshot(
    file_path: &str,
    stage: BeastStage,
    position: BeastPosition,
    items: &[TopLevel],
    universe: &TypeUniverse,
    opts: &BuildOptions,
) -> Result<(), String> {
    if !beast_requested(opts, stage, position) {
        return Ok(());
    }
    // 2026-11-10: AST stages only. Codegen/Optimize are IR stages and go
    // through emit_ir_snapshot — this function used to serialize the AST
    // into a file labelled `.ir`, which was misleading.
    let stage_name = match stage {
        BeastStage::Parse => "parse",
        BeastStage::Resolve => "resolve",
        BeastStage::TypeCheck => "types",
        BeastStage::Normalize => "normal",
        BeastStage::Verify => "verify",
        BeastStage::Alloc => "alloc",
        BeastStage::Provenance => "prov",
        other => {
            return Err(format!(
                "internal: AST snapshot requested for IR stage {other:?}"
            ));
        }
    };
    let data = crate::beast::to_beast(items, universe);
    let path = format!(
        "{}.{}.{:03}.beast",
        snapshot_base(file_path),
        stage_name,
        position.priority()
    );
    std::fs::write(&path, &data).map_err(|e| format!("cannot write '{}': {}", path, e))?;
    eprintln!("wrote beast snapshot: {}", path);
    Ok(())
}

/// Apply the `###` module-config block before any downstream pass sees it.
/// The block is removed from the AST; overrides are applied over the
/// installed configuration (block > `--config-dir` > built-in) and its
/// `warn:` policy is enforced module-wide. Errors are never silenceable (D29).
pub fn enforce_module_config(items: &mut Vec<TopLevel>) -> Result<(), String> {
    use crate::ast::TopLevel;
    use crate::config_tuning::{IrrPolicy, apply_module_config};
    let Some(pos) = items
        .iter()
        .position(|i| matches!(i, TopLevel::ModuleConfig(_)))
    else {
        return Ok(());
    };
    let TopLevel::ModuleConfig(cfg) = items.remove(pos) else {
        return Ok(());
    };
    let applied = apply_module_config(&cfg.source)?;
    if !applied.keys.is_empty() {
        eprintln!("note: module config overrides: {}", applied.keys.join(", "));
    }
    if applied.irr_policy == IrrPolicy::Allow {
        return Ok(());
    }
    let irr_sites: Vec<&str> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Transaction(t) => t
                .modifiers
                .iter()
                .any(|m| m.name == "irr")
                .then_some(t.name.as_str()),
            TopLevel::SyncGroup { item, .. } => match item.as_ref() {
                TopLevel::Transaction(t) => t
                    .modifiers
                    .iter()
                    .any(|m| m.name == "irr")
                    .then_some(t.name.as_str()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    for name in irr_sites {
        match applied.irr_policy {
            IrrPolicy::Deny => {
                return Err(format!(
                    "node '{name}': `irr` is denied by this module's ### config (`warn: deny;`) — the site must resolve its declared-size warning instead. Fix: align the declared size, or remove `irr`."
                ));
            }
            IrrPolicy::Warn => {
                eprintln!(
                    "warning: node '{name}': `irr` silences declared-size warnings here (module policy: warn)"
                );
            }
            IrrPolicy::Allow => {}
        }
    }
    Ok(())
}

fn resolve_constant(pm: &PluginManager, c: &mut crate::ast::Constant) -> Result<(), String> {
    if let Expr::Identifier(name) = &c.expr {
        if let Some((val, _)) = pm.comptime_vars.get(name) {
            c.expr = nav_value_to_expr(val)?;
        }
    }
    // 2026-12-20 (#330): a compile-time binding can reveal a quoted
    // initializer. Resolve its type here so HIR and LLVM agree.
    if !c.ty_explicit && matches!(c.expr, Expr::Quoted(_)) {
        c.ty = Type::string();
    }
    Ok(())
}

pub fn resolve_comptime_refs(pm: &PluginManager, program: &mut [TopLevel]) -> Result<(), String> {
    for item in program.iter_mut() {
        match item {
            TopLevel::Constant(c) => resolve_constant(pm, c)?,
            TopLevel::Export(export) => {
                resolve_comptime_refs(pm, std::slice::from_mut(export.inner.as_mut()))?;
            }
            TopLevel::TypeDef(def) => resolve_comptime_refs(pm, &mut def.body.members)?,
            TopLevel::Trigger(trg) => {
                if let Expr::Identifier(name) = &trg.instance {
                    if let Some((val, _)) = pm.comptime_vars.get(name) {
                        trg.instance = nav_value_to_expr(val)?;
                    }
                }
            }
            // 2026-08-09: `init` seeding may reference $let/$const names —
            // resolve them the same way const initializers do.
            TopLevel::Init(init) => {
                if let Some(Expr::Identifier(name)) = &init.value {
                    if let Some((val, _)) = pm.comptime_vars.get(name) {
                        init.value = Some(nav_value_to_expr(val)?);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

pub fn nav_value_to_expr(val: &crate::macros::eval::NavValue) -> Result<Expr, String> {
    match val {
        crate::macros::eval::NavValue::Int(n) => Ok(Expr::Decimal(*n)),
        crate::macros::eval::NavValue::Bool(b) => Ok(Expr::Bool(*b)),
        crate::macros::eval::NavValue::Str(s) => Ok(Expr::Quoted(s.as_bytes().to_vec())),
        _ => Err(format!("cannot convert {:?} to Expr literal", val)),
    }
}

pub fn preprocess_source_for_path(
    file_path: &str,
    source: &str,
) -> Result<PreprocessedSource, String> {
    if get_extension(file_path) == ".rbv" {
        let document = crate::rbv::RbvFile::parse_document(source)
            .map_err(|e| format!("{file_path}: rbv parse error: {e}"))?;
        if let Some(rbv) = document {
            return Ok(PreprocessedSource {
                briev_source: rbv.briev_source,
                style_css: rbv.style_css,
                view_html: Some(rbv.view_html),
                head: rbv.head,
            });
        }
    }
    Ok(PreprocessedSource {
        briev_source: source.to_string(),
        style_css: None,
        view_html: None,
        head: None,
    })
}

pub fn compile_view(
    file_path: &str,
    items: &[crate::ast::TopLevel],
    opts: &BuildOptions,
    preprocessed: &PreprocessedSource,
    specs: &ViewMountSpecs,
) -> Result<CompiledView, String> {
    let raw_view = effective_view_html(opts, preprocessed, items);
    let Some(html) = raw_view else {
        return Ok(CompiledView {
            bindings: opts.view_bindings.clone(),
            modified_html: opts.view_html.clone(),
            collection_iterables: std::collections::HashSet::new(),
            collection_string_iterables: std::collections::HashSet::new(),
            collection_struct_iterables: std::collections::HashMap::new(),
            warnings: Vec::new(),
        });
    };

    let mut vc = crate::view_compiler::ViewCompiler::new();
    // 2026-08-11 (Phase 2b, SPEC 21.3): `render Name { ... }` blocks are
    // reusable view fragments — `<Name />` mounts them at compile time. The
    // analysis supplies the per-mount rewrite SPECS (decisions); the view
    // layer formats the raw fragment per mount (instance-qualified slots +
    // txn variants + data-instance marker).
    let raw_blocks: std::collections::HashMap<String, String> = items
        .iter()
        .filter_map(|item| match item {
            crate::ast::TopLevel::RenderBlock(rb) => {
                Some((rb.struct_name.clone(), rb.view_html.clone()))
            }
            _ => None,
        })
        .collect();
    vc.set_render_blocks(raw_blocks);
    vc.set_component_specs(specs.pools.clone());
    vc.set_instance_specs(specs.instances.clone());
    // 2026-10-07 (member-txn-on-plain-obj-var): a plain top-level obj var's
    // view references a member txn by BARE name — the view has no mount tag to
    // rewrite through, so rewrite the view's own directive values to the
    // emitted top-level variant (matching `@go_<var>`). Applied before
    // `vc.compile` so the bindings carry the variant (the liveness root then
    // matches the emitted export).
    let html = if specs.top_level_variants.is_empty() {
        html
    } else {
        crate::view_compiler::ViewCompiler::rewrite_top_level_txn_variants(
            &html,
            &specs.top_level_variants,
        )
    };
    for item in items {
        match item {
            crate::ast::TopLevel::StateDecl(sd) => {
                vc.register_signal(&sd.name, 0);
            }
            crate::ast::TopLevel::Transaction(t) => {
                vc.register_transaction(&t.name, 0);
            }
            crate::ast::TopLevel::Definition(d) => {
                vc.register_transaction(&d.name, 0);
            }
            _ => {}
        }
    }
    let (bindings, modified_html, diagnostics) = vc.compile(&html);
    // 2026-08-11: compile() surfaces validation_errors first (SPEC 21.4: a
    // rejected directive is never silently ignored) — split the merged list on
    // that count.
    let validation_count = vc.validation_errors.len();
    // 2026-08-11 (housekeeping 1b): a `b-each` iterable must be a STATIC
    // vector field (`Int[N]`/`Bool[N]` — the layout's i{int_bits} slot
    // array). A heap `List`/`String` iterable cannot be indexed by the slot
    // renderer; warn (the generator skips it — never a wrong render) instead
    // of silently rendering garbage.
    let field_types: std::collections::HashMap<String, crate::ast::Type> = items
        .iter()
        .filter_map(|item| match item {
            crate::ast::TopLevel::StateDecl(sd) => Some((sd.name.clone(), sd.ty.clone())),
            crate::ast::TopLevel::Statement(stmt) => {
                if let crate::ast::Statement::Let { name, ty, .. } = stmt.as_ref() {
                    ty.clone().map(|t| (name.clone(), t))
                } else {
                    None
                }
            }
            _ => None,
        })
        .collect();
    // Struct/obj field declarations, used to project element fields for a
    // collection `b-each`. Plain `struct` parses as StaticStruct while `obj`
    // parses as TypeDef, so both aggregate declaration forms must feed the
    // same primitive-field projection metadata. Only primitive fields are
    // published to the shim; aggregate fields stay out rather than being
    // decoded incorrectly.
    let struct_fields: std::collections::HashMap<String, Vec<(String, crate::ast::Type)>> = items
        .iter()
        .filter_map(|item| match item {
            crate::ast::TopLevel::TypeDef(td) => Some((
                td.name.clone(),
                td.body
                    .slots
                    .iter()
                    .map(|slot| (slot.name.clone(), slot.ty.clone()))
                    .collect(),
            )),
            crate::ast::TopLevel::StaticStruct(sd) => Some((sd.name.clone(), sd.fields.clone())),
            crate::ast::TopLevel::Obj(sd) => Some((
                sd.name.clone(),
                sd.fields
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect(),
            )),
            _ => None,
        })
        .collect();
    let warnings: Vec<String> = diagnostics.iter().skip(validation_count).cloned().collect();
    let mut collection_iterables: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut collection_string_iterables: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut collection_struct_iterables: std::collections::HashMap<
        String,
        Vec<crate::glue::web_generator::CollectionElementField>,
    > = std::collections::HashMap::new();
    let mut each_errors: Vec<String> = Vec::new();
    for binding in &bindings {
        if let crate::view_compiler::Directive::Each {
            iterable,
            item_name,
            ..
        } = &binding.directive
        {
            let Some(ty) = field_types.get(iterable) else {
                each_errors.push(format!(
                    "error[SRBV009]: view b-each:{item_name}=\"{iterable}\" references undefined iterable '{iterable}'"
                ));
                continue;
            };
            let is_vector = matches!(ty, crate::ast::Type::Vector(..));
            if is_vector {
                continue;
            }
            // 2026-08-12 (Iterable protocol, slice 4): a generic collection
            // iterable gets a snapshot materializer. Anything else is a
            // compile error: an unsupported b-each must never render empty.
            let crate::ast::Type::Applied(_, args) = ty else {
                each_errors.push(format!(
                    "error[SRBV012]: view b-each:{item_name}=\"{iterable}\" has a non-iterable or web-unsupported type {ty:?}; expected a vector or collection"
                ));
                continue;
            };
            collection_iterables.insert(iterable.clone());
            // 2026-08-12 (slice 4, String elements): a collection whose
            // element type is String materializes string POINTERS in the
            // snapshot — the shim decodes them as `[len][bytes]`.
            let is_string_elem = args
                .first()
                .map(|a| *a == crate::ast::Type::string())
                .unwrap_or(false);
            if is_string_elem {
                collection_string_iterables.insert(iterable.clone());
            }
            let elem_base = args.first().and_then(|elem| match elem {
                crate::ast::Type::Custom(base) | crate::ast::Type::Applied(base, _) => {
                    Some(base.clone())
                }
                _ => None,
            });
            if let Some(fields) = elem_base.and_then(|base| struct_fields.get(&base)) {
                let projected: Vec<_> = fields
                    .iter()
                    .filter_map(|(name, field_ty)| {
                        crate::glue::web_generator::web_view_field_tag(field_ty).map(|type_tag| {
                            crate::glue::web_generator::CollectionElementField {
                                name: name.clone(),
                                type_tag,
                            }
                        })
                    })
                    .collect();
                if !projected.is_empty() {
                    collection_struct_iterables.insert(iterable.clone(), projected);
                }
            }
        }
    }
    let mut directive_errors: Vec<String> =
        diagnostics.iter().take(validation_count).cloned().collect();
    directive_errors.extend(each_errors);
    if !directive_errors.is_empty() {
        return Err(format!(
            "{}: view directive errors:\n{}",
            file_path,
            directive_errors.join("\n")
        ));
    }
    // 2026-08-11: SRBV view-state verification applies only to the `.s` strict
    // profile (SPEC §3.2: `ui.s.rbv`) — strict changes ACCEPTANCE criteria.
    // Plain `.rbv`/`.bv` builds surface ViewCompiler diagnostics as warnings.
    if crate::conformance::is_strict(std::path::Path::new(file_path)) {
        let srbv = crate::view_compiler::verify_srbv(&bindings, items);
        if !srbv.is_empty() {
            return Err(format!(
                "{}: view reference errors:\n{}",
                file_path,
                srbv.join("\n")
            ));
        }
    }
    Ok(CompiledView {
        bindings,
        modified_html: Some(modified_html),
        collection_iterables,
        collection_string_iterables,
        collection_struct_iterables,
        warnings,
    })
}

pub fn view_root_signals(
    bindings: &[crate::view_compiler::Binding],
) -> std::collections::HashSet<String> {
    use crate::view_compiler::Directive;
    let mut set = std::collections::HashSet::new();
    for b in bindings {
        match &b.directive {
            Directive::Text { signal } => {
                set.insert(crate::view_compiler::root_signal(signal).0.to_string());
            }
            Directive::Show { expr } | Directive::Hide { expr } => {
                for field in crate::view_compiler::view_condition_fields(expr) {
                    set.insert(crate::view_compiler::root_signal(&field).0.to_string());
                }
            }
            Directive::When { expr } => {
                set.insert(
                    crate::view_compiler::condition_root_signal(expr)
                        .0
                        .to_string(),
                );
            }
            Directive::Class { pairs } => {
                for (_, v) in pairs {
                    set.insert(crate::view_compiler::root_signal(v).0.to_string());
                }
            }
            Directive::Attr { value, .. } => {
                set.insert(crate::view_compiler::root_signal(value).0.to_string());
            }
            Directive::Style { value, .. } => {
                set.insert(crate::view_compiler::root_signal(value).0.to_string());
            }
            Directive::Each { iterable, .. } => {
                set.insert(crate::view_compiler::root_signal(iterable).0.to_string());
            }
            Directive::Bind { target } => {
                // 2026-08-11 (Phase 2a2): b-bind WRITES the target — the field
                // must stay live so its slot exists for the transaction's
                // write + flush.
                set.insert(crate::view_compiler::root_signal(target).0.to_string());
            }
            Directive::Trigger { params, .. } => {
                set.extend(params.iter().filter_map(|(_, value)| {
                    crate::view_compiler::trigger_signal(value).map(str::to_owned)
                }));
            }
        }
    }
    set
}

/// 2026-10-07 (view-surface liveness, BUGS.md view-handler drop): the
/// transaction names the DOM shim fires EXTERNALLY — `b-trigger` handlers
/// at top level and inside `b-each` item templates. The shim resolves them
/// against the wasm export table (`_txn(name)` → `exports[name] ||
/// exports["txn_"+name]`), so a trigger-bound txn that defn-liveness drops
/// compiles to a dead button: the export is missing and the click throws at
/// runtime. Trigger arguments may observe fields, but a transaction name
/// is not a field signal. The handlers themselves are
/// roots exactly like reactor dispatch names. Computed from the PARSED
/// bindings — never by re-scanning view HTML. Empty for non-view builds.
pub fn view_trigger_txns(
    bindings: &[crate::view_compiler::Binding],
) -> std::collections::HashSet<String> {
    use crate::view_compiler::{Directive, ItemDirective};
    let mut set = std::collections::HashSet::new();
    for b in bindings {
        match &b.directive {
            Directive::Trigger { txn, .. } => {
                set.insert(txn.clone());
            }
            Directive::Each { item_bindings, .. } => {
                for ib in item_bindings {
                    if let ItemDirective::Trigger { txn, .. } = &ib.directive {
                        set.insert(txn.clone());
                    }
                }
            }
            _ => {}
        }
    }
    set
}

/// 2026-10-07 (view-surface liveness): the full external-txn root set for
/// the webstack shim = trigger txns (above) + the sole-writer txn of each
/// `b-bind:value` field, looked up in `resolve_bind_routes`'s map. ONLY
/// b-bind fields qualify — a display-only field (b-text/b-when/b-class)
/// reads state but never fires its writer, so rooting every sole writer
/// would silently keep dead txns alive and mute the unfired-txn warning.
pub fn view_external_roots(
    bindings: &[crate::view_compiler::Binding],
    routes: &std::collections::HashMap<
        String,
        Result<crate::glue::web_generator::BindRoute, String>,
    >,
) -> std::collections::HashSet<String> {
    use crate::view_compiler::Directive;
    let mut roots = view_trigger_txns(bindings);
    for b in bindings {
        let Directive::Bind { target } = &b.directive else {
            continue;
        };
        if let Some(Ok(route)) = routes.get(target) {
            roots.insert(route.txn.clone());
        }
    }
    roots
}

/// Derive the JS-side marshalling category for a callable parameter from its
/// Briev type through the protocol category. This is the one place both
/// `b-bind:value` and event-trigger parameter marshalling consult, so a String
/// parameter cannot be passed as a raw JS string by one path while another
/// path writes the `[len][bytes]` pointer.
fn web_param_kind(
    universe: &TypeUniverse,
    ty: &crate::ast::Type,
) -> crate::glue::web_generator::ParamKind {
    use crate::glue::web_generator::{ParamKind, TypeTag};
    let cat = crate::type_universe::protocol_category(universe, ty);
    ParamKind::from_type_tag(TypeTag::from_protocol_category(cat.as_deref()))
}

/// Transaction/defn name → parameter marshalling categories for the RBV event
/// shim. Later synthetic component variants are already present in `items`
/// when this runs at web-shim emission time.
pub fn resolve_view_callable_params(
    items: &[crate::ast::TopLevel],
    universe: &TypeUniverse,
) -> std::collections::HashMap<String, Vec<crate::glue::web_generator::ParamKind>> {
    use std::collections::HashMap;
    let mut out: HashMap<String, Vec<crate::glue::web_generator::ParamKind>> = HashMap::new();
    for item in items {
        let (name, parameters) = match item {
            crate::ast::TopLevel::Transaction(txn) => (&txn.name, &txn.parameters),
            crate::ast::TopLevel::Definition(defn) => (&defn.name, &defn.parameters),
            crate::ast::TopLevel::Export(export) => match export.inner.as_ref() {
                crate::ast::TopLevel::Definition(defn) => (&defn.name, &defn.parameters),
                _ => continue,
            },
            _ => continue,
        };
        let kinds = parameters
            .iter()
            .map(|(_, ty)| web_param_kind(universe, ty))
            .collect();
        out.insert(name.clone(), kinds);
    }
    out
}

/// Source-facing label for a reactive route key. Compiler-private module
/// symbols encode their origin id; display them as `module '<path>'::<name>`
/// while keeping the encoded key as the semantic map key. Component mount
/// keys such as `Counter.0.count` are already user-facing and stay unchanged.
pub fn bind_route_label(field: &str, modules: &[crate::import_resolver::ModuleRecord]) -> String {
    let Some((origin, original)) = crate::import_names::private_identity(field) else {
        return field.to_string();
    };
    match modules.get(origin as usize) {
        Some(module) => format!("module '{}'::{}", module.specifier, original),
        None => format!("module #{origin}::{original}"),
    }
}

pub fn resolve_bind_routes(
    graph: &Option<crate::analysis::transition_graph::ReactorTransitionGraph>,
    items: &[crate::ast::TopLevel],
    universe: &TypeUniverse,
    modules: &[crate::import_resolver::ModuleRecord],
) -> std::collections::HashMap<String, Result<crate::glue::web_generator::BindRoute, String>> {
    use crate::glue::web_generator::BindRoute;
    use std::collections::HashMap;

    let mut writers: HashMap<String, Vec<String>> = HashMap::new();
    // Flat scan of every (field, txn) write pair — the total write entries,
    // not nodes × fields (single logical pass; grouping below is linear).
    // 2026-08-12 (2b3 slice 3): compiler-generated lifecycle txns (`__reset_*`,
    // the b-when unmount resets) are not user routes — a b-bind:value must
    // resolve to the single USER writer, never the reset.
    let write_pairs: Vec<(String, String)> = graph
        .iter()
        .flat_map(|g| g.nodes.iter())
        .filter(|n| !n.name.starts_with("__reset_"))
        .flat_map(|n| n.write_set.iter().map(move |f| (f.clone(), n.name.clone())))
        .collect();
    for (field, txn) in write_pairs {
        writers.entry(field).or_default().push(txn);
    }

    // Transaction → sole parameter Briev type (type-driven marshalling).
    let mut param_ty: HashMap<String, crate::ast::Type> = HashMap::new();
    for item in items {
        let (name, params) = match item {
            crate::ast::TopLevel::Transaction(t) => (&t.name, &t.parameters),
            crate::ast::TopLevel::Definition(d) => (&d.name, &d.parameters),
            _ => continue,
        };
        if let Some((_, ty)) = params.first() {
            param_ty.insert(name.clone(), ty.clone());
        }
    }

    let mut out: HashMap<String, Result<BindRoute, String>> = HashMap::new();
    for (field, mut txns) in writers {
        txns.sort_unstable();
        if txns.len() > 1 {
            out.insert(
                field.clone(),
                Err(format!(
                    "ambiguous — transactions {} write {}; b-bind:value needs exactly one writer",
                    txns.join(", "),
                    bind_route_label(&field, modules)
                )),
            );
            continue;
        }
        let txn = txns[0].clone();
        match param_ty.get(&txn) {
            Some(ty) => {
                out.insert(
                    field.clone(),
                    Ok(BindRoute {
                        txn,
                        param_kind: web_param_kind(universe, ty),
                    }),
                );
            }
            None => {
                out.insert(
                    field.clone(),
                    Err(format!(
                        "transaction '{}' takes no parameters; b-bind:value must pass the input value",
                        txn
                    )),
                );
            }
        }
    }
    out
}

/// 2026-08-23 (Phase 10): moved with the frontend pipeline — target config
/// resolution reads only lib-side machinery (config_db + target_spec).
pub fn load_target_config(opts: &BuildOptions) -> crate::target::TargetConfig {
    match &opts.config_dir {
        Some(dir) => match crate::dbriev::config_db::resolve_config_file(
            std::path::Path::new(dir),
            "targets",
        ) {
            Some(path) => crate::target::TargetConfig::load_from(&path).unwrap_or_else(|e| {
                eprintln!(
                    "warning: cannot load '{}': {} — using baked fallback",
                    path.display(),
                    e
                );
                crate::target::TargetConfig::load()
            }),
            None => {
                eprintln!(
                    "warning: no targets config found in '{}' — using baked fallback",
                    dir
                );
                crate::target::TargetConfig::load()
            }
        },
        None => crate::target::TargetConfig::load(),
    }
}

pub fn check_source(file_path: &str, source: &str) -> Result<(), String> {
    check_source_for(file_path, source, None)
}

/// `check_source` with an explicit `--stdlib-path` (2026-11-18, dogfooding
/// gap G0). The plain `check_source` builds a DEFAULT `BuildOptions`, which
/// drops the stdlib root the caller configured — so a file outside the Briev
/// tree could never be typechecked (the prelude's `std/types/bootstrap.bv`
/// went unresolvable). Keeping `check_source`/`check_source_for` unchanged
/// (the sweep uses them) and adding this one follows the additive-only rule.
pub fn check_source_with_options(
    file_path: &str,
    source: &str,
    stdlib_path: Option<String>,
) -> Result<(), String> {
    check_source_with_abv(file_path, source, stdlib_path, None)
}

pub fn check_source_with_abv(
    file_path: &str,
    source: &str,
    stdlib_path: Option<String>,
    compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
) -> Result<(), String> {
    let opts = BuildOptions {
        file_path: file_path.to_string(),
        stdlib_path,
        ..Default::default()
    };
    check_with_options_and_driver(file_path, source, &opts, compile_abv)
}

pub fn check_with_options_and_driver(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
    compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
) -> Result<(), String> {
    if opts.draw_rates.is_empty() && crate::graphics::check_module(file_path, source)? {
        println!("OK (graphics types, draw bindings checked by explain graphics)");
        return Ok(());
    }
    let (_items, _universe) = parse_and_check_with_abv(file_path, source, opts, compile_abv)?;
    println!("OK");
    Ok(())
}

/// 2026-10-19 (contract tiers rollout): read the gate's stage from
/// `config/contracts.dbvl` (row: `policy: allow|warn|deny`). Absent file or
/// row = `allow` — the migration stage. The flip to `deny` is the config
/// commit that ends the stdlib contract migration (plan
/// 2026-10-19-contract-tiers-and-regularity.md).
/// Install the contract gate's stage from `config/contracts.dbvl`.
///
/// 2026-11-20 (issue #149): this used to be reachable only from
/// `check_source_for` (the conformance sweep), so `policy: deny` was enforced
/// inside `cargo test` and NOWHERE ELSE — `brievc check`, `build`, `run`,
/// `test` and `library` all compiled under `Allow`. A library author could
/// pass every local command and fail CI 21 minutes later on an unprovable
/// call site. Every acceptance entry now installs it, so one policy governs
/// them all.
///
/// Deliberately NOT installed from the library pipeline functions
/// (`check_source_with_options`, `compile_source`): the policy is
/// process-global (`config_tuning::CONTRACT_GATE_POLICY`), so installing it
/// there would flip the stage for every other test in the same process. The
/// CLI is a fresh process per invocation — that is the boundary where the
/// config belongs.
pub fn install_contract_gate_from_config() {
    use crate::config_tuning::{ContractGatePolicy, install_contract_gate_policy};
    let path = crate::resource_root().join("config/contracts.dbvl");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(db) = crate::dbriev::config_db::ConfigDb::from_quoted_str(&content) else {
        eprintln!("warning: config/contracts.dbvl parse error — gate policy stays 'allow'");
        return;
    };
    let Some(raw) = db.field_string("policy", 0) else {
        return;
    };
    let policy = match raw.trim() {
        "warn" => ContractGatePolicy::Warn,
        "deny" => ContractGatePolicy::Deny,
        "allow" => ContractGatePolicy::Allow,
        other => {
            eprintln!(
                "warning: config/contracts.dbvl: unknown policy '{other}' — gate policy stays 'allow'"
            );
            return;
        }
    };
    install_contract_gate_policy(policy);
}

/// Source-path prefixes where the contract gate does not refuse, from
/// `config/contracts.dbvl` (`exempt: "<prefix>";` rows, one per row).
///
/// 2026-11-20 (issue #149): enforcing `deny` on the CLI made the fixture
/// corpora honest about call sites they never had to prove. Two of them are
/// programs whose subject is something else entirely — a Saltpetre tensor
/// conformance corpus and the socket load fixtures — and hardening them is a
/// campaign, not a commit. Exempting them is the honest middle: acceptance
/// (`lib/`, `examples/`, `tests/tier1`, `tests/tier2`) keeps `deny`, the
/// exemption is a visible config row rather than a silent special case, and
/// every run that skips one says so on stderr.
fn contract_gate_exempt_roots() -> Vec<String> {
    let path = crate::resource_root().join("config/contracts.dbvl");
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(db) = crate::dbriev::config_db::ConfigDb::from_quoted_str(&content) else {
        return Vec::new();
    };
    // One row, comma-separated: the dbriev reader keeps a single value per
    // key, so repeated `exempt:` rows would silently collapse to the last one.
    db.field_string("exempt", 0)
        .map(|raw| {
            raw.split(',')
                .map(str::trim)
                .filter(|root| !root.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Is `source_path` inside `root`? A prefix must end at a path separator.
///
/// The path is first made repo-relative, so the same file exempts whether it
/// was named `tests/saltpetre/x.bv` or by its absolute path — an exemption that
/// depends on how the path was spelled is a hole, not a policy.
fn path_within(source_path: &str, root: &str) -> bool {
    let source = std::path::Path::new(source_path);
    let relative = source
        .strip_prefix(crate::resource_root())
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|_| source.to_path_buf());
    let normalised = relative.to_string_lossy();
    let normalised = normalised.strip_prefix("./").unwrap_or(&normalised);
    normalised == root
        || normalised
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(std::path::MAIN_SEPARATOR))
}

/// Install the gate for a compile of `source_path`, honouring an exempt root.
pub fn install_contract_gate_for_source(source_path: &str) {
    use crate::config_tuning::{ContractGatePolicy, install_contract_gate_policy};
    install_contract_gate_from_config();
    let Some(root) = contract_gate_exempt_roots()
        .into_iter()
        .find(|root| path_within(source_path, root))
    else {
        return;
    };
    eprintln!(
        "note: the contract gate is not enforced for `{source_path}` — \
         config/contracts.dbvl exempts `{root}` (its programs pin other subjects)"
    );
    install_contract_gate_policy(ContractGatePolicy::Allow);
}

/// Install the gate for an INSPECTION run (`--verify-report`,
/// `--verify-bodies`).
///
/// These invocations were asked for a report, not for an artifact, so the
/// stage is capped at `Warn`: a `deny` refusal here suppresses the very
/// document the user asked for (`tests/verify_report.rs` catches exactly
/// that — the report file was never written). The denial is still announced,
/// so the information is not lost, only the refusal.
pub fn install_contract_gate_for_inspection() {
    use crate::config_tuning::{
        ContractGatePolicy, contract_gate_policy, install_contract_gate_policy,
    };
    install_contract_gate_from_config();
    if contract_gate_policy() == ContractGatePolicy::Deny {
        install_contract_gate_policy(ContractGatePolicy::Warn);
    }
}

/// 2026-09-14 (machine-entry plan): check with an explicit target triple —
/// mechanism-less `node @ vector` declarations are target-relative (the
/// active profile names the mechanism), so target-gated sources need the
/// triple in scope. The conformance sweep passes a `// target: <triple>`
/// header hint here.
pub fn check_source_for(
    file_path: &str,
    source: &str,
    triple_override: Option<&str>,
) -> Result<(), String> {
    install_contract_gate_from_config();
    if crate::graphics::check_module(file_path, source)? {
        println!("OK (graphics types, draw bindings checked by explain graphics)");
        return Ok(());
    }
    let default_opts = BuildOptions {
        file_path: file_path.to_string(),
        triple_override: triple_override.map(|t| t.to_string()),
        ..Default::default()
    };
    let (_items, _universe) = parse_and_check(file_path, source, &default_opts)?;
    println!("OK");
    Ok(())
}

pub fn check_data_source(file_path: &str, source: &str) -> Result<(), String> {
    let is_dbvl = file_path.ends_with(".dbvl");
    let mut doc = if is_dbvl {
        crate::dbriev::v2::parse_document_track_offsets(source)
    } else {
        crate::dbriev::v2::parse_document(source)
    }
    .map_err(|e| format!("{}: {}", file_path, e))?;
    // Resolve `schema X from "file.dbv"` imports: load the referenced schema
    // files (relative to the checking file's directory) and merge their
    // schemas so the data groups can be validated against them.
    let base_dir = std::path::Path::new(file_path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let imports: Vec<String> = doc.imports.clone();
    for imp in imports {
        let candidate = base_dir.join(&imp);
        let Ok(import_src) = std::fs::read_to_string(&candidate) else {
            return Err(format!(
                "{}: cannot resolve schema import '{}' (wanted {})",
                file_path,
                imp,
                candidate.display()
            ));
        };
        let imported = crate::dbriev::v2::parse_document(&import_src)
            .map_err(|e| format!("{}: schema import '{}': {}", file_path, imp, e))?;
        doc.schemas.extend(imported.schemas);
    }
    let errors = crate::dbriev::validate::validate_document(&doc);
    if errors.is_empty() {
        println!(
            "OK ({} schema{}, {} data groups)",
            doc.schemas.len(),
            if doc.schemas.len() == 1 { "" } else { "s" },
            doc.data_groups.len()
        );
        Ok(())
    } else {
        Err(format!(
            "schema validation failed for '{}':\n  {}",
            file_path,
            errors.join("\n  ")
        ))
    }
}

pub fn build_plugin_manager(file_path: &str, opts: &BuildOptions) -> Result<PluginManager, String> {
    let mut pm = PluginManager::new();

    // Discover system plugins from plugins/<stage>/ — the prelude lives there,
    // so a missing resource tree is a hard error, not a silently untyped build.
    discover_system_plugins(&mut pm)?;

    // Register built-in Rust plugins
    pm.register(Box::new(crate::plugin::env_plugin::EnvPlugin));
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.register(Box::new(crate::plugin::entry_plugin::EntryPlugin));
    pm.register(Box::new(
        crate::plugin::inline_frgn_plugin::InlineFrgnPlugin,
    ));
    pm.register(Box::new(crate::plugin::script_plugin::ScriptPlugin));

    // Apply per-extension filtering from config/targets.dbvl
    let ext = get_extension(file_path);
    let config = load_target_config(opts);
    pm.filter_for_extension(&ext, &config);

    // Apply CLI overrides
    if !opts.enable_plugins.is_empty() {
        pm = pm.with_enabled_only(opts.enable_plugins.clone());
    }
    // --no-std disables the whole prelude FAMILY. The per-extension plugin
    // lists name different preludes (.bv → prelude-native, .ebv →
    // prelude-electronics, .sbv → prelude-hw; config/targets.dbvl), so
    // disabling only "prelude" silently did nothing on .bv files (the
    // normalizer still saw every stdlib type). Exact-name --disable-plugin
    // is untouched: it remains a per-plugin switch. with_disabled REPLACES,
    // so the two sources merge into one list here.
    let mut disabled_plugins = opts.disable_plugins.clone();
    if opts.no_stdlib {
        disabled_plugins.extend([
            "prelude".to_string(),
            "prelude-native".to_string(),
            "prelude-hw".to_string(),
            "prelude-electronics".to_string(),
            "prelude-web".to_string(),
        ]);
    }
    if !disabled_plugins.is_empty() {
        pm = pm.with_disabled(disabled_plugins);
    }

    // Apply sandbox from CLI flags
    use crate::macros::eval::Sandbox;
    let sandbox = Sandbox {
        allow_read: opts.allow_read,
        allow_write: opts.allow_write,
        allow_run: opts.allow_run,
        allow_sys_query: opts.allow_sys_query,
        allow_net: opts.allow_net,
        budget: opts.macro_budget,
        remaining: opts.macro_budget,
        sysquery_overrides: opts.sysquery_overrides.clone(),
    };
    pm = pm.with_sandbox(sandbox);

    Ok(pm)
}

/// 2026-09-25 (interop Wave 1 C3): the per-module plugin factory — given a
/// resolved module path, build the scoped PluginManager that dialect gets
/// AT THE ROOT: the same `build_plugin_manager` (per-extension plugin set
/// from `config/targets.dbvl`, CLI enable/disable, `--no-std`'s prelude
/// family, macro sandbox), so an imported module's Parsed-stage prelude is
/// exactly its root treatment. Installed on `ImportResolver::plugin_factory`
/// by the compile/check paths; `None` (default) = modules parse plain
/// (pre-C3 behavior; `library::parse_and_check` keeps it — that path runs no
/// plugin stages even at the root). How to undo: drop this helper, the
/// resolver field, and the `run_ast` block in `resolve_import`.
pub fn module_plugin_factory(
    opts: &BuildOptions,
    root_file_path: &str,
) -> Box<dyn Fn(&str) -> Result<PluginManager, String>> {
    let opts = opts.clone();
    let root_file_path = root_file_path.to_string();
    let root_is_browser = get_extension(&root_file_path) == ".rbv";
    Box::new(move |module_path| {
        // 2026-10-25: a browser root imports target-neutral `.bv` app modules
        // into the same WebAssembly program. Give those modules the root's web
        // prelude; the native `.bv` prelude would inject a second `byte_at`
        // beside the portable definition. Explicit foreign dialects keep theirs.
        let module_is_briev = get_extension(module_path) == ".bv";
        let plugin_path = if root_is_browser && module_is_briev {
            root_file_path.as_str()
        } else {
            module_path
        };
        build_plugin_manager(plugin_path, &opts)
    })
}

/// Entry-specific policy supplied to the shared frontend preparation.
pub struct FrontendConfig {
    /// Build mode may write `folio.lock`; check mode is strictly read-only.
    pub resolve_mode: crate::packages::ResolveMode,
    /// Imported accelerator reactor compiler, when the entrypoint supports it.
    pub compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
    /// Effective ISR mechanism for this entrypoint's target policy.
    pub isr_mechanism: Option<String>,
    /// Build-only: reject `bad<ptx>` units on a non-accelerator backend.
    pub validate_bad_gpu_target: bool,
    /// Whether this invocation can publish persistent plugin artifacts.
    pub publish_plugin_outputs: bool,
}

/// Facts that must be captured before import resolution merges modules.
pub struct RootFacts {
    /// Root-file transaction names (used by build liveness warnings).
    pub user_txns: std::collections::HashSet<String>,
    /// Root-file declaration names (used by build origin reporting).
    pub own_decl_names: std::collections::HashSet<String>,
    /// Resolved report identities before plugins can reorder items.
    pub proof_modules: std::collections::BTreeMap<String, String>,
}

/// Shared result of preprocessing, parsing and checking through Typed.
pub struct PreparedFrontend {
    pub items: Vec<TopLevel>,
    pub universe: TypeUniverse,
    pub plugins: PluginManager,
    pub resolver: crate::import_resolver::ImportResolver,
    pub preprocessed: PreprocessedSource,
    /// Preprocessed Briev text used for parsing and validation.
    pub source: String,
    /// Pre-macro AST captured for `--diff`, when requested.
    pub pre_macro_items: Option<Vec<TopLevel>>,
    pub root_facts: RootFacts,
}

fn validate_bad_gpu_target(
    items: &[TopLevel],
    backend: BackendKind,
    enabled: bool,
) -> Result<(), String> {
    if !enabled || matches!(backend, BackendKind::Spirv | BackendKind::Ptx) {
        return Ok(());
    }
    if items
        .iter()
        .any(|item| matches!(item, TopLevel::BadFn(unit) if unit.target.is_some()))
    {
        return Err("bad<ptx> units require an accelerator reactor; declare the matching node in an .abv module".into());
    }
    Ok(())
}

struct ParsedFrontend {
    policies: Option<crate::policy::PolicyRegistry>,
    strict: bool,
    preprocessed: PreprocessedSource,
    source: String,
    items: Vec<TopLevel>,
    pre_macro_items: Option<Vec<TopLevel>>,
}

fn prepare_plugin_manager(file_path: &str, opts: &BuildOptions) -> Result<PluginManager, String> {
    // 2026-07-23: --update-lockfile regenerates macro-lock.toml; otherwise
    // validate the lockfile against loaded plugins before any stage runs.
    let mut plugins = build_plugin_manager(file_path, opts)?;
    let project_root =
        std::env::current_dir().map_err(|e| format!("cannot determine project root: {}", e))?;
    let project_root_str = project_root.to_string_lossy().to_string();
    if opts.update_lockfile {
        let granted = crate::macros::lockfile::cli_granted_set(
            opts.allow_read,
            opts.allow_write,
            opts.allow_run,
            opts.allow_sys_query,
            opts.allow_net,
        );
        let lock = crate::macros::lockfile::generate_lockfile(&granted, None)?;
        crate::macros::lockfile::save_lockfile(&project_root_str, &lock)?;
    } else if let Some(lock) = crate::macros::lockfile::load_lockfile(&project_root_str)? {
        crate::macros::lockfile::validate_and_apply(&lock, &mut plugins, None)?;
    }
    Ok(plugins)
}

fn register_inline_blocks(
    items: &mut Vec<TopLevel>,
    plugins: &mut PluginManager,
) -> Result<(), String> {
    if items
        .iter()
        .any(|item| matches!(item, TopLevel::StageBlock(block) if block.stage == StageKind::Source))
    {
        return Err("inline $(Source) is discovered after parsing. Register a source plugin before compilation or use $(Parsed) for syntax edits".into());
    }
    extract_inline_stage_blocks(items, plugins);
    Ok(())
}

fn prepare_parsed_frontend(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
    plugins: &mut PluginManager,
) -> Result<ParsedFrontend, String> {
    // Keep view sections alongside the Briev text derived from the transformed input.
    let authored = plugins.authored_source(source)?;
    let preprocessed = preprocess_source_for_path(file_path, &authored)?;
    let prelexed = preprocessed.briev_source.clone();
    let tokens = lex_for_path(file_path, &prelexed)?;
    let policies = crate::policy::PolicyRegistry::load(opts.config_dir.as_deref())?;
    let mut parser = crate::parser::Parser::new(tokens, &prelexed);
    let (mut items, strict) = match &policies {
        Some(registry) => registry
            .parse_unit(&mut parser)
            .map_err(|e| format!("{file_path}: {e}"))?,
        None => (
            parser
                .parse_program()
                .map_err(|e| format!("{file_path}: parse error: {e}"))?,
            false,
        ),
    };
    let parse_warnings = parser.warnings;
    for warning in &parse_warnings {
        eprintln!("warning: {warning}");
    }
    // 2026-09-30 (D30): extract and apply the `###` block before any stage
    // sees it, so build, check and test enforce the same module policy.
    enforce_module_config(&mut items)?;

    // Extract inline $(Stage) blocks before the Parsed stage runs so they are
    // plugins rather than runtime code.
    register_inline_blocks(&mut items, plugins)?;
    // 2026-07-25: Evaluate $let/$const initializers before Parsed runs.
    {
        let mut eval_universe = TypeUniverse::new();
        evaluate_pending_comptime(plugins, &mut items, &mut eval_universe)?;
    }
    // 2026-07-23: Snapshot the pre-macro program for --diff.
    let pre_macro_items = opts.diff_mode.then(|| items.clone());
    // BEAST Parse Before/After bracket the Parsed plugin stage. These calls
    // are no-ops unless --emit-beast requested the stage.
    emit_beast_snapshot(
        file_path,
        BeastStage::Parse,
        BeastPosition::Before,
        &items,
        &TypeUniverse::new(),
        opts,
    )?;
    {
        let mut parsed_universe = TypeUniverse::new();
        plugins.run_ast(StageKind::Parsed, &mut items, &mut parsed_universe)?;
    }
    emit_beast_snapshot(
        file_path,
        BeastStage::Parse,
        BeastPosition::After,
        &items,
        &TypeUniverse::new(),
        opts,
    )?;

    Ok(ParsedFrontend {
        policies,
        strict,
        preprocessed,
        source: prelexed,
        items,
        pre_macro_items,
    })
}

fn proof_modules(
    items: &[TopLevel],
    resolver: &crate::import_resolver::ImportResolver,
    file: &str,
) -> std::collections::BTreeMap<String, String> {
    let path = std::path::Path::new(file)
        .canonicalize()
        .unwrap_or_else(|_| file.into());
    let root = path.parent().unwrap_or(std::path::Path::new("."));
    let mut modules = std::collections::BTreeMap::new();
    for (item, origin) in items.iter().zip(&resolver.item_origins) {
        let Some(name) = crate::analysis::verify_bodies::report_name(item) else {
            continue;
        };
        let module = origin.and_then(|id| resolver.modules.get(id as usize));
        let source = module.map_or(&path, |m| &m.source_path);
        let logical = source
            .strip_prefix(root)
            .ok()
            .and_then(|p| p.to_str())
            .or_else(|| module.map(|m| m.specifier.as_str()))
            .unwrap_or("root");
        modules
            .entry(name.to_string())
            .and_modify(|m| *m = "ambiguous".into())
            .or_insert_with(|| logical.into());
    }
    modules
}

fn capture_root_facts(items: &[TopLevel]) -> RootFacts {
    // 2026-10-06 (BUGS.md:5698): root-file txn names stay user-facing for
    // liveness warnings; capture them before imports merge into the program.
    let user_txns = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Transaction(t) => Some(t.name.clone()),
            _ => None,
        })
        .collect();
    // 2026-11-17: root declaration names are captured before the merge so
    // body-verification output can attribute them to this file rather than
    // to an imported module with the same name.
    let own_decl_names = crate::analysis::verify_bodies::declared_names(items);
    RootFacts {
        user_txns,
        own_decl_names,
        proof_modules: Default::default(),
    }
}

fn prepare_import_resolver(
    file_path: &str,
    opts: &BuildOptions,
    resolve_mode: crate::packages::ResolveMode,
    compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
) -> Result<crate::import_resolver::ImportResolver, String> {
    // Resolve imports after entry-specific policy has been applied. The
    // plugin factory gives imported modules their own dialect prelude, and
    // ABV modules run their own compiler when the entrypoint supplied one.
    let mut resolver = crate::import_resolver::ImportResolver::new();
    if let Some(ref stdlib_path) = opts.stdlib_path {
        resolver = resolver.with_stdlib_path(Some(std::path::PathBuf::from(stdlib_path)));
    }
    resolver.compile_abv = compile_abv;
    resolver.plugin_factory = Some(module_plugin_factory(opts, file_path));
    // 2026-10-06 (package/module v0): dependency roots are searched in source
    // order; only Build mode may write folio.lock.
    for root in crate::packages::project_dependency_roots(file_path, resolve_mode)
        .map_err(|e| e.to_string())?
    {
        resolver.add_search_path(root);
    }
    Ok(resolver)
}

fn run_resolved_stages(
    file_path: &str,
    opts: &BuildOptions,
    plugins: &mut PluginManager,
    items: &mut Vec<TopLevel>,
) -> Result<(), String> {
    // Imported modules can introduce inline stages and comptime bindings.
    register_inline_blocks(items, plugins)?;
    {
        let mut eval_universe = TypeUniverse::new();
        evaluate_pending_comptime(plugins, items, &mut eval_universe)?;
    }
    // BEAST Resolve Before/After bracket the Resolved plugin stage.
    emit_beast_snapshot(
        file_path,
        BeastStage::Resolve,
        BeastPosition::Before,
        items,
        &TypeUniverse::new(),
        opts,
    )?;
    plugins.run_ast(StageKind::Resolved, items, &mut TypeUniverse::new())?;
    emit_beast_snapshot(
        file_path,
        BeastStage::Resolve,
        BeastPosition::After,
        items,
        &TypeUniverse::new(),
        opts,
    )?;

    // All syntax-expanding passes finish before semantic typing and HIR.
    expand_resolved_program(items, plugins)
}

fn prepare_typed_boundary(
    file_path: &str,
    opts: &BuildOptions,
    isr_mechanism: Option<&str>,
    plugins: &mut PluginManager,
    items: &mut Vec<TopLevel>,
) -> Result<TypeUniverse, String> {
    let mut universe = TypeUniverse::new();
    let boundary = TypedPluginBoundary::new(file_path, isr_mechanism, opts.int_bits);
    let typed = boundary.prepare(items, &mut universe)?;
    // The TypeCheck snapshots bracket the Typed plugin stage after the first
    // successful type registration.
    emit_beast_snapshot(
        file_path,
        BeastStage::TypeCheck,
        BeastPosition::Before,
        items,
        &universe,
        opts,
    )?;
    typed.finish(plugins, items, &mut universe)?;
    emit_beast_snapshot(
        file_path,
        BeastStage::TypeCheck,
        BeastPosition::After,
        items,
        &universe,
        opts,
    )?;
    Ok(universe)
}

/// Move resolved CSS imports out of the AST and place them before any inline
/// `<style>` content, preserving first-import order for the cascade.
///
/// Import resolution's provenance ids identify physical modules, including
/// alias and diamond imports that share one cached module. A stylesheet
/// module therefore contributes once at its first import site; two distinct
/// stylesheet files with identical bytes remain distinct and both contribute.
/// Keeping `origins` aligned with `items` preserves the resolver invariant for
/// any later consumer.
fn take_imported_stylesheets(
    items: &mut Vec<TopLevel>,
    origins: &mut Vec<Option<u32>>,
    inline: Option<String>,
) -> Result<Option<String>, String> {
    if items.len() != origins.len() {
        return Err(format!(
            "internal: stylesheet provenance desync — {} items vs {} origins",
            items.len(),
            origins.len()
        ));
    }
    let mut styles: Vec<String> = Vec::new();
    let mut kept_items = Vec::with_capacity(items.len());
    let mut kept_origins = Vec::with_capacity(origins.len());
    let mut seen_stylesheet_origins = std::collections::HashSet::new();
    for (item, origin) in std::mem::take(items)
        .into_iter()
        .zip(std::mem::take(origins))
    {
        if let TopLevel::Stylesheet(css) = item {
            let duplicate =
                origin.is_some_and(|module_id| !seen_stylesheet_origins.insert(module_id));
            if !duplicate {
                styles.push(css);
            }
        } else {
            kept_items.push(item);
            kept_origins.push(origin);
        }
    }
    *items = kept_items;
    *origins = kept_origins;
    styles.extend(inline);
    Ok(if styles.is_empty() {
        None
    } else {
        Some(styles.join("\n"))
    })
}

/// Run the single frontend preparation sequence from source to the Typed
/// boundary. Entrypoints differ only in the policy carried by `config`; later
/// stages continue with the returned plugin manager, resolver and AST.
pub fn prepare_frontend(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
    config: FrontendConfig,
) -> Result<PreparedFrontend, String> {
    let FrontendConfig {
        resolve_mode,
        compile_abv,
        isr_mechanism,
        validate_bad_gpu_target: check_bad_gpu_target,
        publish_plugin_outputs,
    } = config;
    let timings_enabled = std::env::var("BRIEV_PHASE_TIMINGS").ok().as_deref() == Some("1");
    let mut rolling_start = timings_enabled.then(std::time::Instant::now);
    let lap = |rolling_start: &mut Option<std::time::Instant>| {
        let elapsed = rolling_start.as_ref().map(|start| start.elapsed());
        if elapsed.is_some() {
            *rolling_start = Some(std::time::Instant::now());
        }
        elapsed
    };
    let mut plugins = prepare_plugin_manager(file_path, opts)?;
    plugins.check_outputs_only = !publish_plugin_outputs;
    let setup = lap(&mut rolling_start);
    let ParsedFrontend {
        policies,
        strict,
        mut preprocessed,
        source: prelexed,
        mut items,
        pre_macro_items,
    } = prepare_parsed_frontend(file_path, source, opts, &mut plugins)?;
    let parse = lap(&mut rolling_start);
    crate::graphics::project_imports(file_path, &mut items, &opts.draw_rates)?;
    let mut root_facts = capture_root_facts(&items);
    rolling_start = timings_enabled.then(std::time::Instant::now);
    let mut resolver = prepare_import_resolver(file_path, opts, resolve_mode, compile_abv)?;
    resolver.policies = policies;
    validate_bad_gpu_target(&items, opts.backend, check_bad_gpu_target)?;
    items = resolver.resolve_imports(items, &std::path::PathBuf::from(file_path))?;
    preprocessed.style_css = take_imported_stylesheets(
        &mut items,
        &mut resolver.item_origins,
        preprocessed.style_css.take(),
    )?;
    if opts.verify_report.is_some() {
        root_facts.proof_modules = proof_modules(&items, &resolver, file_path);
    }
    let resolve_imports = lap(&mut rolling_start);
    run_resolved_stages(file_path, opts, &mut plugins, &mut items)?;
    let resolved_plugins = lap(&mut rolling_start);
    let mut prepare = || {
        prepare_typed_boundary(
            file_path,
            opts,
            isr_mechanism.as_deref(),
            &mut plugins,
            &mut items,
        )
    };
    let universe = if strict {
        crate::config_tuning::with_strict_contract_gate(prepare)
    } else {
        prepare()
    }?;
    if resolver.policies.is_some() {
        crate::policy::finish_checks(&mut items);
    }
    let typing = lap(&mut rolling_start);
    if let (Some(setup), Some(parse), Some(resolve_imports), Some(resolved_plugins), Some(typing)) =
        (setup, parse, resolve_imports, resolved_plugins, typing)
    {
        eprintln!(
            "frontend_timings setup={}us parse={}us resolve_imports={}us resolved_plugins={}us typing={}us",
            setup.as_micros(),
            parse.as_micros(),
            resolve_imports.as_micros(),
            resolved_plugins.as_micros(),
            typing.as_micros(),
        );
    }

    Ok(PreparedFrontend {
        items,
        universe,
        plugins,
        resolver,
        preprocessed,
        source: prelexed,
        pre_macro_items,
        root_facts,
    })
}

/// A final typed program together with the checked semantic HIR built from
/// that exact AST revision. Late AST mutations require a fresh value.
pub struct CheckedProgram {
    items: Vec<TopLevel>,
    universe: TypeUniverse,
    hir: crate::hir::HirProgram,
}

impl CheckedProgram {
    pub fn from_typed(items: Vec<TopLevel>, universe: TypeUniverse) -> Result<Self, String> {
        let hir = crate::hir::lower_checked_typed(&items, &universe)?;
        Ok(Self {
            items,
            universe,
            hir,
        })
    }

    pub fn items(&self) -> &[TopLevel] {
        &self.items
    }

    pub fn universe(&self) -> &TypeUniverse {
        &self.universe
    }

    pub fn hir(&self) -> &crate::hir::HirProgram {
        &self.hir
    }

    /// Consuming the snapshot ends the guarantee that these parts agree.
    pub fn into_parts(self) -> (Vec<TopLevel>, TypeUniverse, crate::hir::HirProgram) {
        (self.items, self.universe, self.hir)
    }
}

#[cfg(test)]
mod checked_program_tests {
    use super::*;
    #[test]
    fn checked_snapshot_rebuilds_parameter_bindings() {
        let source = "defn probe(alpha: Int) -> Int { term alpha; };";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let checked = CheckedProgram::from_typed(items, TypeUniverse::new()).unwrap();
        assert_eq!(checked.hir().callables[0].params[0].name, "alpha");
        let (mut items, universe, _) = checked.into_parts();
        let TopLevel::Definition(def) = &mut items[0] else {
            panic!("expected definition")
        };
        def.parameters[0].0 = "beta".into();
        def.body = vec![crate::ast::Statement::Term(Some(
            crate::ast::Expr::Identifier("beta".into()),
        ))];
        let revised = CheckedProgram::from_typed(items, universe).unwrap();
        assert_eq!(revised.hir().callables[0].params[0].name, "beta");
        assert_eq!(revised.items().len(), 1);
    }
}

pub fn compile_to_typed(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
) -> Result<(Vec<TopLevel>, TypeUniverse), String> {
    let prepared = compile_to_typed_frontend(file_path, source, opts)?;
    Ok((prepared.items, prepared.universe))
}

/// Test/VM entrypoint: return both the typed AST and the checked semantic HIR
/// constructed for that exact revision.
pub fn compile_to_typed_checked(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
) -> Result<CheckedProgram, String> {
    let mut prepared = compile_to_typed_frontend(file_path, source, opts)?;
    let checked =
        CheckedProgram::from_typed(prepared.items, prepared.universe).map_err(|error| {
            format!(
                "cannot build the checked semantic HIR for '{}': {error}",
                file_path
            )
        })?;
    prepared.plugins.run_milestone(StageKind::Checked)?;
    Ok(checked)
}

fn compile_to_typed_frontend(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
) -> Result<PreparedFrontend, String> {
    prepare_frontend(
        file_path,
        source,
        opts,
        FrontendConfig {
            resolve_mode: crate::packages::ResolveMode::Build,
            compile_abv: None,
            isr_mechanism: effective_isr_mechanism(opts),
            validate_bad_gpu_target: false,
            publish_plugin_outputs: false,
        },
    )
}

pub fn effective_view_html(
    opts: &BuildOptions,
    preprocessed: &PreprocessedSource,
    items: &[crate::ast::TopLevel],
) -> Option<String> {
    if let Some(h) = opts.view_html.as_ref().or(preprocessed.view_html.as_ref()) {
        return Some(h.clone());
    }
    let root = items.iter().find_map(|item| match item {
        crate::ast::TopLevel::RenderBlock(rb) if rb.struct_name == "Root" => {
            Some(rb.view_html.clone())
        }
        _ => None,
    });
    if root.is_some() {
        return root;
    }
    let parts: Vec<String> = items
        .iter()
        .filter_map(|item| match item {
            crate::ast::TopLevel::RenderBlock(rb) => Some(rb.view_html.clone()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

pub(crate) fn parse_and_check(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
) -> Result<(Vec<crate::ast::TopLevel>, TypeUniverse), String> {
    parse_and_check_with_abv(file_path, source, opts, None)
}

fn parse_and_check_with_abv(
    file_path: &str,
    source: &str,
    opts: &BuildOptions,
    compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
) -> Result<(Vec<TopLevel>, TypeUniverse), String> {
    // 2026-08-18 (check/build divergence): `brievc check` MUST run the SAME
    // pipeline stages as `brievc build` before check_types — plugin manager +
    // lockfile, Source, inline stage blocks, comptime evaluation, the Parsed
    // and Resolved plugin stages, import resolution, and comptime-ref
    // resolution. The check path was a stale LEAN pipeline (parse → resolve →
    // check) predating those stages; it silently diverged — e.g. `brievc check`
    // over-reported "expected List<K> for arrow assignment, found K" on
    // imported generic collection scans while `build` was clean (the resolver
    // now walks member OUTPUT types so `import { HashMap }` brings `List`; the
    // divergence class is closed by sharing the pipeline).
    let PreparedFrontend {
        items,
        universe,
        source,
        mut plugins,
        ..
    } = prepare_frontend(
        file_path,
        source,
        opts,
        FrontendConfig {
            resolve_mode: crate::packages::ResolveMode::Check,
            compile_abv,
            isr_mechanism: effective_isr_mechanism(opts),
            validate_bad_gpu_target: false,
            publish_plugin_outputs: false,
        },
    )?;
    // 2026-10-14 (fix/sbv-hardware-validator-gate): validate the program
    // that downstream consumers receive, including any Typed edits.
    crate::hardware_validator::HardwareValidator::enforce_silicon(file_path, &items, &source)?;
    // 2026-08-01 (C4): watchdog contract checks also run on the `check` path
    // (parse_and_check) — `brievc check` must catch trigger/handler violations
    // and missing on-fire handlers the same way `brievc build` does.
    let advisories = crate::analysis::advisories::Advisories::new(&items);
    advisories.validate_watchdog()?;
    // Convergence safety: a reactive txn that never advances its own precondition,
    // and which no other txn advances either, would fire forever *by accident*.
    // `unbounded` is the declared answer to that (SPEC 10.9), so the check skips
    // declarations carrying it: intent is exempt, accidents are not.
    //
    // Advisory for now. The pass has never run in production, so promoting it
    // straight to an error would turn untested analysis into a corpus break; the
    // documented sequence is warn, migrate, then error.
    let txns: std::collections::HashMap<String, crate::ast::Transaction> = items
        .iter()
        .filter_map(|item| match item {
            crate::ast::TopLevel::Transaction(txn) => Some((txn.name.clone(), txn.clone())),
            _ => None,
        })
        .collect();
    for txn in txns.values() {
        if txn
            .modifiers
            .iter()
            .any(|annotation| annotation.name == "unbounded")
        {
            // An `unbounded` declaration waives the termination obligation and owes
            // interruptibility instead (SPEC 10.9). Advisory for now: the check is
            // structural, and a body with no inner loop satisfies it trivially.
            for message in crate::analysis::interruptibility::loops_without_yield(&txn.body) {
                eprintln!("warning: {}: {message}", txn.name);
            }
            continue;
        }
        for (severity, message) in crate::analysis::provenance::check_convergence_safety(
            &txn.name,
            txn.is_reactive,
            &txn.contract.pre_condition,
            &txn.body,
            &txns,
        ) {
            eprintln!("warning: {severity}: {message}");
        }
    }
    {
        // 2026-08-04: term termination diagnostics — `check` must catch
        // unreachable code after a terminating `term <value>`/`term! <value>`
        // exactly like `build` does, or the two paths silently diverge.
        // 2026-08-22 (spec-conformance plan Phase 2): casing advisory — `check`
        // reports the same advisories as `build` so the two paths never diverge.
        advisories.validate_termination_and_casing()?;
    }
    // 2026-08-22 (Phase 9): `.s` strict gate in `check` too — acceptance
    // criteria must not diverge between check and build (2026-08-18 lesson).
    if crate::conformance::is_strict(std::path::Path::new(file_path)) {
        let mc = crate::macros::memcheck::run_memcheck(&items);
        crate::analysis::strict::enforce(&items, &mc)?;
    }
    // 2026-08-22 (Phase 8): linearity gate in `check` too — acceptance never
    // diverges between paths.
    let task_errors = crate::analysis::task_linear::analyze(&items);
    if !task_errors.is_empty() {
        return Err(format!("task handle errors:\n{}", task_errors.join("\n")));
    }
    // 2026-11-20 (evented-net Wave 2): fd/linear-object linearity — the
    // task_linear discipline applied to objs declared `attr linear: true;`
    // (Socket first). Acceptance must not diverge between paths, same as
    // the task gate above.
    let obj_errors = crate::analysis::obj_linear::analyze(&items);
    if !obj_errors.is_empty() {
        return Err(format!("linear object errors:\n{}", obj_errors.join("\n")));
    }
    // 2026-08-07 (object instance pools): `check` must reject unprovable
    // spawn counts exactly like `build` (Briev has no runtime errors).
    let (_, _, spawn_errors, _) = crate::analysis::spawn_pool::analyze(&items);
    if !spawn_errors.is_empty() {
        return Err(format!("spawn pool errors:\n{}", spawn_errors.join("\n")));
    }
    // 2026-11-20 (evented-net Wave 3): the io/pure strand facts — advisory
    // warnings on spawned segments that block the round-robin between
    // yields. Warnings, never errors (the G2 discipline: evidence first,
    // then the promotion flip).
    for strand_warning in crate::analysis::strand::analyze(&items) {
        eprintln!("warning: {strand_warning}");
    }
    validate_initializer_ownership(&items, &universe)?;
    // `check` is an acceptance frontend: validate that the exact typed
    // revision can produce a checked semantic HIR. Do not invent facts here;
    // this is the same constructor used by build and test.
    advisories.into_checked(&universe).map_err(|error| {
        format!(
            "cannot build the checked semantic HIR for '{}': {error}",
            file_path
        )
    })?;
    plugins.run_milestone(StageKind::Checked)?;
    Ok((items, universe))
}

/// #254: process-global initializer storage reaching an unannotated
/// object-pointer foreign boundary is unresolved ownership intent. Both
/// `check` and `build` diagnose it at the call site; `consume` disables
/// reclamation and `borrow` licenses it.
fn validate_initializer_ownership(
    items: &[TopLevel],
    universe: &TypeUniverse,
) -> Result<(), String> {
    let initializer_ownership =
        crate::analysis::reclamation::analyze_global_initializers(items, Some(universe));
    if initializer_ownership.errors.is_empty() {
        return Ok(());
    }
    Err(format!(
        "ownership errors:\n{}",
        initializer_ownership.errors.join("\n")
    ))
}

pub fn lex_for_path(
    file_path: &str,
    source: &str,
) -> Result<Vec<(Token, std::ops::Range<usize>)>, String> {
    if crate::conformance::is_formatted(std::path::Path::new(file_path)) {
        crate::layout::layout_process(source)
            .map_err(|e| format!("{}: formatted-source error: {}", file_path, e))
    } else {
        crate::lexer::tokenize(source).map_err(|error| format!("{file_path}: {error}"))
    }
}

pub fn parse(
    file_path: &str,
    tokens: &[(Token, std::ops::Range<usize>)],
    source: &str,
) -> Result<Vec<crate::ast::TopLevel>, String> {
    parse_with_warnings(file_path, tokens, source).map(|(items, _)| items)
}

/// 2026-11-08 (attr plan): the parse plus its advisory diagnostics (unclaimed
/// bare attrs). Callers that surface warnings use this; `parse` drops them.
pub fn parse_with_warnings(
    file_path: &str,
    tokens: &[(Token, std::ops::Range<usize>)],
    source: &str,
) -> Result<(Vec<crate::ast::TopLevel>, Vec<String>), String> {
    let mut parser = crate::parser::Parser::new(tokens.to_vec(), source);
    let items = parser
        .parse_program()
        .map_err(|e| format!("{}: parse error: {}", file_path, e))?;
    Ok((items, parser.warnings))
}

pub fn validate_constraints(items: &[crate::ast::TopLevel]) -> Result<(), String> {
    // 2026-09-11 (Phase A3): bounds and op params match by category NAME —
    // the bare fundamental (`Float`) and the legacy `Float` spelling are
    // the same category, so both link a constraint to its operator.
    fn category_of(t: &crate::ast::Type) -> Option<String> {
        match t {
            crate::ast::Type::Custom(n)
                if crate::type_universe::FUNDAMENTAL_TYPES.contains(&n.as_str()) =>
            {
                Some(n.clone())
            }
            _ => None,
        }
    }
    for item in items {
        let crate::ast::TopLevel::TypeDef(td) = item else {
            continue;
        };
        for tp in &td.type_params {
            let crate::ast::top::TypeParam {
                name,
                bound: Some(bound),
            } = tp
            else {
                continue;
            };
            let Some(bound_category) = category_of(bound) else {
                continue;
            };
            // Check at least one operator references this category in its params
            let has_op = td.body.operators.iter().any(|op| {
                op.params
                    .iter()
                    .any(|p| category_of(p).as_deref() == Some(bound_category.as_str()))
            });
            if !has_op {
                return Err(format!(
                    "constraint '{}: {}' in type '{}' is unsatisfiable — \
                     no operator references {} in its parameters. \
                     Add an op declaration like 'op ...({}, ...)' to use this constraint.",
                    name, bound, td.name, bound_category, bound_category
                ));
            }
        }
    }
    Ok(())
}

/// 2026-09-14 (machine-entry plan): the effective ISR mechanism — the CLI
/// override, else the target profile's row (keyed by the resolved triple,
/// longest prefix). The inference source for mechanism-less
/// `node @ vector` declarations.
fn effective_isr_mechanism(opts: &BuildOptions) -> Option<String> {
    if opts.isr_mechanism.is_some() {
        return opts.isr_mechanism.clone();
    }
    let profile_triple = match &opts.triple_override {
        Some(t) => Some(t.clone()),
        None => load_target_config(opts)
            .lookup(&get_extension(&opts.file_path))
            .and_then(|e| e.target_triple.clone()),
    };
    profile_triple.and_then(|t| crate::config_tuning::target_settings_for(&t).isr_mechanism)
}

/// Shared frontend boundary for the live Typed AST and its guard proofs.
pub struct TypedPluginBoundary<'a> {
    file_path: &'a str,
    isr_mechanism: Option<&'a str>,
    int_bits: u64,
}

impl<'a> TypedPluginBoundary<'a> {
    pub fn new(file_path: &'a str, isr_mechanism: Option<&'a str>, int_bits: u64) -> Self {
        Self {
            file_path,
            isr_mechanism,
            int_bits,
        }
    }

    /// Check authored code and expose checked lifecycle monitors to plugins.
    pub fn prepare(
        self,
        items: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<PreparedTypedPlugins<'a>, String> {
        crate::analysis::lifecycle::lower_lifecycle_laws(items);
        let (guards, elaborated) = if self.is_software()
            && items
                .iter()
                .any(crate::hir::software_hold::is_assignment_law)
        {
            // The first proof can depend on generated hold writes. Keep
            // that checked copy apart from the authored bodies and law
            // so a Typed edit can be elaborated afresh.
            let mut elaborated = items.clone();
            crate::hir::software_hold::elaborate(&mut elaborated)?;
            let guards = self.check(&mut elaborated, universe)?;
            expose_inferred_outputs(items, &elaborated);
            (guards, Some(elaborated))
        } else {
            (self.check(items, universe)?, None)
        };
        Ok(PreparedTypedPlugins {
            boundary: self,
            guards,
            elaborated,
        })
    }

    fn is_software(&self) -> bool {
        !self.file_path.ends_with(".ebv")
    }

    fn check_after_edit(
        &self,
        items: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<crate::typechecker::CheckedGuards, String> {
        if self.is_software() {
            crate::hir::software_hold::elaborate(items)?;
        }
        let mut refreshed = TypeUniverse::new();
        let guards = self.check(items, &mut refreshed)?;
        *universe = refreshed;
        Ok(guards)
    }

    fn check(
        &self,
        items: &mut [TopLevel],
        universe: &mut TypeUniverse,
    ) -> Result<crate::typechecker::CheckedGuards, String> {
        resolve_array_extents(items);
        validate_array_extents(items)?;
        // Declared types (including imported quantities) must already be
        // registered when the checker admits literals and resolves calls.
        crate::backend::register_types::register_typedefs(items, universe, self.int_bits)?;
        validate_constraints(items)?;
        crate::typechecker::check_before_guard_lowering(
            items,
            universe,
            self.isr_mechanism,
            self.file_path.ends_with(".ebv"),
        )
        .map_err(render_type_errors)
    }
}

/// 2026-12-19 (#317): resolve logical extents before type registration,
/// checking and HIR lowering. Re-run after AST edits that can change
/// constants. A fixed point resolves forward and chained declarations without
/// depending on source order; a cyclic constant set never resolves.
pub fn resolve_array_extents(items: &mut [TopLevel]) {
    let mut definitions: std::collections::BTreeMap<String, &crate::ast::Expr> =
        std::collections::BTreeMap::new();
    collect_array_extent_constants(items, &mut definitions);
    let mut constants = HashMap::new();
    loop {
        let mut progressed = false;
        for (name, expr) in &definitions {
            if constants.contains_key(name) {
                continue;
            }
            if let Some(value) = crate::analysis::gemm_shape::lit(expr, &constants) {
                constants.insert(name.clone(), value);
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    crate::import_names::resolve_named_array_dimensions(items, &constants);
}

/// Collect integer `const` initializers visible to fixed array dimensions,
/// descending through declaration wrappers that preserve top-level scope.
fn collect_array_extent_constants<'a>(
    items: &'a [TopLevel],
    out: &mut std::collections::BTreeMap<String, &'a crate::ast::Expr>,
) {
    for item in items {
        match item {
            TopLevel::Export(export) => {
                collect_array_extent_constants(std::slice::from_ref(export.inner.as_ref()), out);
            }
            TopLevel::SyncGroup { item, .. } | TopLevel::Fuzzed { item, .. } => {
                collect_array_extent_constants(std::slice::from_ref(item.as_ref()), out);
            }
            TopLevel::Cfg(cfg) => collect_array_extent_constants(&cfg.items, out),
            TopLevel::Constant(constant) if constant.ty == crate::ast::Type::int() => {
                out.insert(constant.name.clone(), &constant.expr);
            }
            _ => {}
        }
    }
}

/// 2026-12-19 (#317): reject dimensions that are not positive compile-time
/// integers or generic type-parameter formulas. Run after
/// `resolve_array_extents`; this is the single diagnostic boundary for
/// unknown names, runtime values, cycles and non-positive formulas.
pub fn validate_array_extents(items: &mut [TopLevel]) -> Result<(), String> {
    let unresolved = crate::import_names::unresolved_array_dimensions(items);
    if unresolved.is_empty() {
        return Ok(());
    }
    Err(format!(
        "invalid array dimensions:\n  {}",
        unresolved.join("\n  ")
    ))
}

// Hold elaboration removes only the assignment laws from the top-level
// sequence. Reuse the inferred signature information from the first check
// for Typed reflection, without exposing generated writes for editing.
fn expose_inferred_outputs(items: &mut [TopLevel], elaborated: &[TopLevel]) {
    let authored = items
        .iter_mut()
        .filter(|item| !crate::hir::software_hold::is_assignment_law(item));
    for (item, checked) in authored.zip(elaborated) {
        match (item, checked) {
            (TopLevel::Definition(item), TopLevel::Definition(checked)) => {
                item.output_type.clone_from(&checked.output_type);
            }
            (TopLevel::Transaction(item), TopLevel::Transaction(checked)) => {
                item.output_type.clone_from(&checked.output_type);
            }
            _ => {}
        }
    }
}

/// A checked program awaiting its Typed callbacks. Build can snapshot
/// this boundary for BEAST without running the callbacks twice.
pub struct PreparedTypedPlugins<'a> {
    boundary: TypedPluginBoundary<'a>,
    guards: crate::typechecker::CheckedGuards,
    elaborated: Option<Vec<TopLevel>>,
}

impl PreparedTypedPlugins<'_> {
    pub fn finish(
        self,
        plugins: &mut PluginManager,
        items: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        let guards = if plugins.run_ast_with_edits(StageKind::Typed, items, universe)? {
            self.boundary
                .check_after_edit(items, universe)
                .map_err(|error| {
                    format!(
                        "after Typed plugin edits in {}:\n{error}",
                        self.boundary.file_path
                    )
                })?
        } else {
            if let Some(elaborated) = self.elaborated {
                *items = elaborated;
            }
            self.guards
        };
        // Guard elimination must follow the last edit. Typed is now the
        // final mutable milestone, so no later plugin can erase a premise.
        guards.lower_guards(items);
        Ok(())
    }
}

fn render_type_errors(errors: Vec<crate::errors::TypeError>) -> String {
    let messages: Vec<_> = errors.iter().map(ToString::to_string).collect();
    format!("type errors:\n  {}", messages.join("\n  "))
}

pub fn check_types(
    items: &mut [crate::ast::TopLevel],
    universe: &TypeUniverse,
    isr_mechanism: Option<&str>,
    surface_electronics: bool,
) -> Result<(), String> {
    validate_constraints(items)?;
    // 2026-10-05 (surface-capability gate): `surface_electronics` comes from
    // the callers' file path (the same extension key the plugin filter
    // uses). Only `.ebv` runs the electronics analysis that materializes
    // component-pin layout; elsewhere a component-pin access is a boundary
    // error at the typecheck, never a codegen panic (BUGS.md).
    crate::typechecker::check_program_with_target(
        items,
        universe,
        isr_mechanism,
        surface_electronics,
    )
    .map_err(render_type_errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glue::web_generator::{BindRoute, ParamKind};
    use crate::view_compiler::{Binding, Directive, ItemBinding, ItemDirective};

    fn compile_probe_view(source: &str, html: &str) -> Result<CompiledView, String> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize probe");
        let items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .expect("parse probe");
        let opts = BuildOptions::default();
        let preprocessed = PreprocessedSource {
            briev_source: source.to_string(),
            style_css: None,
            view_html: Some(html.to_string()),
            head: None,
        };
        let specs = ViewMountSpecs {
            pools: std::collections::HashMap::new(),
            instances: std::collections::HashMap::new(),
            top_level_variants: std::collections::HashMap::new(),
        };
        compile_view("probe.rbv", &items, &opts, &preprocessed, &specs)
    }

    #[test]
    fn b_each_camel_case_collection_is_materialized() {
        let html = r#"<ul><li b-each:cell="memorySidecarCells" b-key="cell"><span b-text="cell">x</span></li></ul>"#;
        let compiled = compile_probe_view("let memorySidecarCells: List<Int> = [];", html)
            .expect("camelCase collection iterable must compile");
        assert!(
            compiled.collection_iterables.contains("memorySidecarCells"),
            "materializer must keep the exact field name: {:?}",
            compiled.collection_iterables
        );
        assert!(
            !compiled.collection_iterables.contains("memorysidecarcells"),
            "case-folded lookup must not leak into metadata"
        );
    }

    #[test]
    fn b_each_undefined_iterable_is_a_compile_error() {
        let html = r#"<ul><li b-each:cell="memorySidecarCells" b-key="cell">x</li></ul>"#;
        let err = compile_probe_view("let count: Int = 0;", html)
            .expect_err("undefined iterable must not compile to an empty loop");
        assert!(err.contains("b-each:cell=\"memorySidecarCells\""), "{err}");
        assert!(
            err.contains("undefined iterable 'memorySidecarCells'"),
            "{err}"
        );
    }

    #[test]
    fn b_each_non_iterable_field_is_a_compile_error() {
        let html = r#"<ul><li b-each:cell="count" b-key="cell">x</li></ul>"#;
        let err = compile_probe_view("let count: Int = 0;", html)
            .expect_err("scalar iterable must not compile to an empty loop");
        assert!(err.contains("b-each:cell=\"count\""), "{err}");
        assert!(err.contains("non-iterable"), "{err}");
    }

    #[test]
    fn imported_stylesheets_move_before_inline_css_and_dedupe_module_origins() {
        let mut items = vec![
            TopLevel::Stylesheet(".imported { color: teal; }".to_string()),
            TopLevel::Stylesheet(".second { display: block; }".to_string()),
            TopLevel::Stylesheet(".imported { color: teal; }".to_string()),
        ];
        let mut origins = vec![Some(0), Some(1), Some(0)];

        let css = take_imported_stylesheets(
            &mut items,
            &mut origins,
            Some(".inline { color: coral; }".to_string()),
        )
        .unwrap();

        assert!(items.is_empty());
        assert!(origins.is_empty());
        assert_eq!(
            css.as_deref(),
            Some(
                ".imported { color: teal; }\n.second { display: block; }\n.inline { color: coral; }"
            )
        );
    }

    #[test]
    fn distinct_stylesheet_modules_keep_identical_css_in_import_order() {
        let mut items = vec![
            TopLevel::Stylesheet(".shared { color: teal; }".to_string()),
            TopLevel::Stylesheet(".shared { color: teal; }".to_string()),
        ];
        let mut origins = vec![Some(0), Some(1)];

        let css = take_imported_stylesheets(&mut items, &mut origins, None).unwrap();

        assert!(items.is_empty());
        assert!(origins.is_empty());
        assert_eq!(
            css.as_deref(),
            Some(".shared { color: teal; }\n.shared { color: teal; }")
        );
    }

    #[test]
    fn imported_stylesheet_provenance_desync_is_an_internal_error() {
        let mut items = vec![TopLevel::Stylesheet(".imported {}".to_string())];
        let mut origins = Vec::new();

        let error = take_imported_stylesheets(&mut items, &mut origins, None).unwrap_err();

        assert!(error.contains("stylesheet provenance desync"), "{error}");
        assert_eq!(items.len(), 1);
        assert!(origins.is_empty());
    }

    fn bind_route_node(name: &str, field: &str) -> crate::analysis::transition_graph::ReactorNode {
        crate::analysis::transition_graph::ReactorNode {
            name: name.to_string(),
            is_reactive: false,
            precondition: Expr::Bool(true),
            body: Vec::new(),
            bounded_pre: None,
            increments: None,
            is_pure_body: true,
            write_set: std::collections::HashSet::from([field.to_string()]),
            is_effectively_pure: false,
            lexicographic_vars: Vec::new(),
        }
    }

    #[test]
    fn bind_route_diagnostics_show_private_module_owner() {
        let private = crate::import_names::private_symbol_name(0, "count");
        let modules = vec![crate::import_resolver::ModuleRecord {
            specifier: "./a.bv".to_string(),
            source_path: std::path::PathBuf::from("/tmp/a.bv"),
            kind: None,
        }];
        let graph = crate::analysis::transition_graph::ReactorTransitionGraph {
            nodes: vec![
                bind_route_node("set_a", &private),
                bind_route_node("set_b", &private),
            ],
            has_triggers: false,
            live_fields: std::collections::HashSet::new(),
            has_unguarded_ffi: std::collections::HashSet::new(),
        };
        let routes = resolve_bind_routes(&Some(graph), &[], &TypeUniverse::new(), &modules);
        let error = routes
            .get(&private)
            .expect("private route key remains the semantic map key")
            .as_ref()
            .expect_err("two writers must be ambiguous");
        assert!(error.contains("module './a.bv'::count"), "{error}");
        assert!(!error.contains(&private), "encoded key leaked: {error}");
        assert_eq!(
            bind_route_label("Counter.0.count", &modules),
            "Counter.0.count"
        );
    }

    #[test]
    fn formula_array_extents_refresh_after_constant_edits() {
        use crate::ast::{Dimension, Statement, Type};

        let source = "const N: Int = 3; let values: Int[N * 2];";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let mut items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        for expected in [6, 10, 0] {
            resolve_array_extents(&mut items);
            let TopLevel::Statement(statement) = items.last().unwrap() else {
                panic!("expected array declaration");
            };
            assert!(matches!(
                statement.as_ref(),
                Statement::Let { ty: Some(Type::Vector(_, dimensions)), .. }
                    if matches!(dimensions.as_slice(), [Dimension::Expression(_, extent)] if *extent == expected)
            ));

            match expected {
                6 => {
                    let TopLevel::Constant(constant) = &mut items[0] else {
                        panic!("expected constant declaration");
                    };
                    constant.expr = Expr::Decimal(5);
                }
                10 => {
                    items.remove(0);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn named_array_extents_refresh_after_constant_edits() {
        use crate::ast::{Dimension, Statement, Type};

        let source = "const N: Int = 3; let values: Int[N];";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let mut items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        for expected in [3, 5, 0] {
            resolve_array_extents(&mut items);
            let TopLevel::Statement(statement) = items.last().unwrap() else {
                panic!("expected array declaration");
            };
            assert!(matches!(
                statement.as_ref(),
                Statement::Let { ty: Some(Type::Vector(_, dimensions)), .. }
                    if dimensions == &[Dimension::Named("N".to_owned(), expected)]
            ));

            match expected {
                3 => {
                    let TopLevel::Constant(constant) = &mut items[0] else {
                        panic!("expected constant declaration");
                    };
                    constant.expr = Expr::Decimal(5);
                }
                5 => {
                    items.remove(0);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn parse_surfaces_unclaimed_attr_warnings() {
        // 2026-11-08 (attr plan): the advisory channel reaches callers that
        // surface warnings; registered keys stay silent.
        let src = "attr ghost_key: 1;\nattr readonly: true;";
        let tokens = crate::lexer::tokenize(src).expect("lex");
        let (_, warnings) = parse_with_warnings("t.bv", &tokens, src).expect("parse");
        assert_eq!(warnings.len(), 1, "one unclaimed-key warning: {warnings:?}");
        assert!(warnings[0].contains("ghost_key"));
        assert!(!warnings[0].contains("readonly"));
    }

    #[test]
    fn abv_frontend_enables_print_macro_expansion() {
        let opts = BuildOptions {
            file_path: "kernel.abv".to_string(),
            ..BuildOptions::default()
        };
        let manager = build_plugin_manager("kernel.abv", &opts).expect("plugin manager");
        assert!(
            manager.enabled_only().iter().any(|name| name == "print"),
            "the accelerator frontend must expand print!/println! before checked HIR"
        );
    }

    #[test]
    fn import_free_bv_prelude_loads_and_includes_cli_surface() {
        let source = "defn answer() -> Int { term 42; };";
        let tokens = crate::lexer::tokenize(source).expect("lex");
        let mut items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .expect("parse");
        let opts = BuildOptions {
            file_path: "bare.bv".to_string(),
            stdlib_path: Some(
                crate::resource_root()
                    .join("lib")
                    .to_string_lossy()
                    .to_string(),
            ),
            ..BuildOptions::default()
        };
        let mut manager = build_plugin_manager("bare.bv", &opts).expect("plugin manager");
        manager
            .run_ast(StageKind::Parsed, &mut items, &mut TypeUniverse::new())
            .expect("Parsed stage");
        let imports: Vec<&str> = items
            .iter()
            .filter_map(|item| match item {
                TopLevel::Import(import) => Some(import.path()),
                _ => None,
            })
            .collect();
        assert!(
            imports.contains(&"std/types/bootstrap.bv"),
            "prelude-native must still load for an import-free root: {imports:?}"
        );
        assert!(
            imports.contains(&"std/cli.bv"),
            "the native prelude owns the CLI surface for normal builds: {imports:?}"
        );

        let no_std = BuildOptions {
            no_stdlib: true,
            ..opts
        };
        let mut manager = build_plugin_manager("bare.bv", &no_std).expect("no-std manager");
        let no_std_tokens = crate::lexer::tokenize(source).expect("lex no-std");
        let mut items = crate::parser::Parser::new(no_std_tokens, source)
            .parse_program()
            .expect("parse no-std");
        manager
            .run_ast(StageKind::Parsed, &mut items, &mut TypeUniverse::new())
            .expect("no-std Parsed stage");
        assert!(
            !items.iter().any(|item| matches!(item, TopLevel::Import(_))),
            "--no-std must not inject any prelude import: {items:?}"
        );
    }

    #[test]
    fn browser_root_imports_plain_briev_module_with_browser_prelude() {
        let dir = tempfile::tempdir().expect("temporary project directory");
        let root = dir.path().join("main.rbv");
        let helper = dir.path().join("helper.bv");
        std::fs::write(&helper, "obj HelperValue { value: Int; };").unwrap();
        let source = "import \"./helper.bv\";\nlet value: HelperValue = HelperValue { value: 1 };\n<view><p b-text=\"value.value\">1</p></view>";
        std::fs::write(&root, source).unwrap();
        let opts = BuildOptions {
            file_path: root.to_string_lossy().to_string(),
            stdlib_path: Some(
                crate::resource_root()
                    .join("lib")
                    .to_string_lossy()
                    .to_string(),
            ),
            ..BuildOptions::default()
        };
        let result = parse_and_check(root.to_str().unwrap(), source, &opts);
        assert!(
            result.is_ok(),
            "browser root import should typecheck: {result:?}"
        );
    }

    /// Invariant 4 (issue #207): `brievc test` compiles the SAME program
    /// `brievc check` and `brievc build` accept. `compile_to_typed` (the test
    /// path) had never run the pre-typecheck desugars, so a qualified
    /// imported-enum construction (`Color.Red`) reached the typechecker as
    /// ordinary field access and failed with "undefined variable 'Color'".
    #[test]
    fn compile_to_typed_runs_enum_variant_rewrite() {
        let dir = tempfile::tempdir().expect("temporary project directory");
        std::fs::write(dir.path().join("dep_enum.bv"), "enum Color { Red, Green };").unwrap();
        std::fs::write(
            dir.path().join("dep_use.bv"),
            "import \"./dep_enum.bv\";\n\ndefn pick() [true][term == Color.Red] -> Color {\n    term Color.Red;\n};\n",
        )
        .unwrap();
        let root = dir.path().join("repro.bv");
        let source = "import \"./dep_use.bv\";\n\ntest t { expect 1 == 1; };\n";
        std::fs::write(&root, source).unwrap();
        let opts = BuildOptions {
            file_path: root.to_string_lossy().to_string(),
            stdlib_path: Some(
                crate::resource_root()
                    .join("lib")
                    .to_string_lossy()
                    .to_string(),
            ),
            ..BuildOptions::default()
        };
        let result = compile_to_typed(root.to_str().unwrap(), source, &opts);
        assert!(
            result.is_ok(),
            "the test compile path must accept qualified imported-enum construction: {result:?}"
        );
    }

    #[test]
    fn check_lowers_one_program_for_watchdog_advisories_and_validation() {
        use crate::hir::lower::PROGRAM_LOWERINGS;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("main.bv");
        let source = "defn probe(n: Int) -> Int { term n + 1; }; node start [beginprogram][true] { Print#(probe(1)); endprogram; };";
        std::fs::write(&root, source).unwrap();
        let lib = crate::resource_root().join("lib");
        let before = PROGRAM_LOWERINGS.get();
        check_source_with_options(
            root.to_str().unwrap(),
            source,
            Some(lib.to_string_lossy().into_owned()),
        )
        .unwrap();
        assert_eq!(PROGRAM_LOWERINGS.get() - before, 1);
    }

    #[test]
    fn check_source_with_options_resolves_prelude_from_stdlib_path_ooc() {
        // Dogfooding gap G0 (2026-11-18): `check_source` built a DEFAULT
        // BuildOptions, so a file OUTSIDE the repo tree could never be
        // typechecked — the prelude's `std/types/bootstrap.bv` went
        // unresolvable even with an explicit stdlib path (the resolver saw
        // the flag, the default opts dropped it). `check_source_with_options`
        // threads the path through; this test pins the outside-the-tree case
        // by pointing at the repo's own lib from a Cargo-supplied temp dir.
        let dir = tempfile::tempdir().expect("temporary project directory");
        let root = dir.path().join("main.bv");
        std::fs::write(
            &root,
            "defn answer() [true][term == 42] -> Int { term 42; };
node entry [beginprogram][true] { let _ = answer(); };",
        )
        .unwrap();
        let source = std::fs::read_to_string(&root).unwrap();
        let result = check_source_with_options(
            root.to_str().unwrap(),
            &source,
            Some(
                crate::resource_root()
                    .join("lib")
                    .to_string_lossy()
                    .to_string(),
            ),
        );
        assert!(
            result.is_ok(),
            "outside-tree check with an explicit stdlib path must typecheck: {result:?}"
        );
    }

    #[test]
    fn match_empty_list_arm_uses_the_declared_collection_result_type() {
        let dir = tempfile::tempdir().expect("temporary project directory");
        let root = dir.path().join("match_list.bv");
        let source = "import \"std/json.bv\";\ndefn protocol_array(value: JsonValue) -> List<JsonValue> { match value { Array(values) => values, _ => [] } };\ndefn protocol_fields() -> List<(String,JsonValue)> { term [(\"x\",Null())]; };";
        std::fs::write(&root, source).unwrap();
        let opts = BuildOptions {
            file_path: root.to_string_lossy().to_string(),
            stdlib_path: Some(
                crate::resource_root()
                    .join("lib")
                    .to_string_lossy()
                    .to_string(),
            ),
            ..BuildOptions::default()
        };
        let (items, universe) = parse_and_check(root.to_str().unwrap(), source, &opts)
            .expect("typed match with an empty List arm");
        let mut backend = crate::backend::llvm::LlvmBackend::new().with_type_universe(universe);
        let ir = backend.generate(&items, None);
        assert!(!ir.is_empty(), "codegen must emit the checked program");
    }

    fn bind(element_id: &str, target: &str) -> Binding {
        Binding {
            element_id: element_id.to_string(),
            directive: Directive::Bind {
                target: target.to_string(),
            },
        }
    }

    fn trigger(element_id: &str, txn: &str) -> Binding {
        Binding {
            element_id: element_id.to_string(),
            directive: Directive::Trigger {
                event: "click".to_string(),
                txn: txn.to_string(),
                params: vec![],
                scope: crate::view_compiler::TriggerScope::Element,
            },
        }
    }

    fn routes(
        entries: &[(&str, &str)],
    ) -> std::collections::HashMap<String, Result<BindRoute, String>> {
        entries
            .iter()
            .map(|(field, txn)| {
                (
                    field.to_string(),
                    Ok(BindRoute {
                        txn: txn.to_string(),
                        param_kind: ParamKind::String,
                    }),
                )
            })
            .collect()
    }

    #[test]
    fn trigger_txns_are_collected() {
        let bindings = vec![
            trigger("btn1", "go"),
            trigger("btn2", "toggle"),
            bind("input", "name"),
        ];
        let set = view_trigger_txns(&bindings);
        assert!(set.contains("go"));
        assert!(set.contains("toggle"));
        assert_eq!(set.len(), 2, "b-bind contributes no trigger root");
    }

    /// 2026-10-07 (popstate): a Window-scope trigger is liveness-rooted exactly
    /// like an Element-scope trigger — the scope does not affect the root set,
    /// so a window-bound txn is emitted (no dead button).
    #[test]
    fn window_scope_trigger_is_rooted() {
        let bindings = vec![Binding {
            element_id: "root".to_string(),
            directive: Directive::Trigger {
                event: "popstate".to_string(),
                txn: "sync_route".to_string(),
                params: vec![],
                scope: crate::view_compiler::TriggerScope::Window,
            },
        }];
        let set = view_trigger_txns(&bindings);
        assert!(
            set.contains("sync_route"),
            "window-scope trigger txn must be rooted: {set:?}"
        );
        assert_eq!(set.len(), 1, "one root from the window trigger");
    }

    #[test]
    fn each_item_trigger_txns_are_collected() {
        let bindings = vec![Binding {
            element_id: "list".to_string(),
            directive: Directive::Each {
                iterable: "items".to_string(),
                item_name: "item".to_string(),
                template_html: String::new(),
                container_id: "list".to_string(),
                item_bindings: vec![ItemBinding {
                    marker: 0,
                    directive: ItemDirective::Trigger {
                        event: "click".to_string(),
                        txn: "remove_item".to_string(),
                        params: Vec::new(),
                    },
                }],
                key_expr: "item".to_string(),
            },
        }];
        let set = view_trigger_txns(&bindings);
        assert!(set.contains("remove_item"));
    }

    #[test]
    fn external_roots_add_only_bind_routes() {
        // Trigger txns + the sole-writer of each b-bind field; a display-only
        // field present in `routes` is NOT rooted unless bound.
        let bindings = vec![trigger("btn", "go"), bind("name_input", "name")];
        let routes = routes(&[("name", "set_name"), ("unbound_field", "set_unbound")]);
        let roots = view_external_roots(&bindings, &routes);
        assert!(roots.contains("go"));
        assert!(roots.contains("set_name"));
        assert!(!roots.contains("set_unbound"));
    }

    #[test]
    fn external_roots_skip_unresolved_bind() {
        // A b-bind whose field has no route (multiple/zero writers) adds
        // nothing — the shim surfaces a diagnostic elsewhere.
        let bindings = vec![bind("input", "ambiguous")];
        let mut routes = std::collections::HashMap::new();
        routes.insert("ambiguous".to_string(), Err("multiple writers".to_string()));
        assert!(view_external_roots(&bindings, &routes).is_empty());
    }

    // ── .sbv synthesizability gate (fix/sbv-hardware-validator-gate, 2026-10-14) ──
    // These prove the HardwareValidator — previously dead code with zero call
    // sites — now runs on the `check`/`build` frontend for Silicon roots. They
    // drive the FULL pipeline via `check_source` (the `brievc check` entry), so
    // a regression that un-wires the gate turns the three "rejects" tests red.
    // Behavioral: they assert the acceptance decision, not the diagnostic text.

    #[test]
    fn sbv_well_formed_die_passes_the_gate() {
        // Sized register + total contracts: the synthesizable shape. Must pass
        // (same shape as tests/silicon/sized_register.sbv).
        let src = "import \"std/types.bv\";\n\
                   reg let count: UInt<8> = 0;\n\
                   txn inc [count < 255] [count == count + 1] {\n\
                   count = count + 1;\n}\n";
        assert!(
            check_source("chip.sbv", src).is_ok(),
            "a sized-type, total-contract .sbv must pass the synthesizability gate"
        );
    }

    #[test]
    fn sbv_float_state_is_rejected() {
        // Float is not synthesizable (B5007). The gate must fire for a .sbv.
        let src = "let temperature: Float = 0.0;\n";
        let err =
            check_source("chip.sbv", src).expect_err("a .sbv with a Float state must be rejected");
        assert!(
            err.contains("synthesizability"),
            "expected the .sbv synthesizability gate to fire, got: {err}"
        );
    }

    #[test]
    fn sbv_true_precondition_is_rejected() {
        // A `[true]` (default/trivial) precondition is not total — B5004.
        let src = "import \"std/types.bv\";\n\
                   reg let count: UInt<8> = 0;\n\
                   txn tick [true] [count == count + 1] {\n\
                   count = count + 1;\n}\n";
        let err = check_source("chip.sbv", src)
            .expect_err("a .sbv txn with a [true] precondition must be rejected");
        assert!(
            err.contains("synthesizability"),
            "expected the .sbv synthesizability gate to fire, got: {err}"
        );
    }

    #[test]
    fn non_sbv_float_state_is_not_gated() {
        // The SAME Float state in a plain `.bv` must NOT trip the Silicon gate —
        // the guard is the Silicon classification, nothing else.
        let src = "let temperature: Float = 0.0;\n";
        // A `.bv` with only a bare state may fail other frontend gates, but it
        // must never fail with the .sbv synthesizability message.
        if let Err(e) = check_source("script.bv", src) {
            assert!(
                !e.contains("synthesizability"),
                ".bv must not hit the .sbv synthesizability gate, got: {e}"
            );
        }
    }
}
