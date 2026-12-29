// ── Plugin System — Stage-Based Architecture ────────────────────────────
//
// 2026-07-21: Expanded from 4 to 11 granular stages. The original hooks were
// named for passes: PreLex, Parsed, Resolved, Typed, Normalized, Verified,
// Allocated, Provenanced, Generated, Optimized, Linked. Each plugin declares
// which stages it runs at via stages(). Plugins are sorted by priority
// (lower = earlier) within each stage.
//
// 2026-12-29: SPEC §18.3 orders guarantees independently of compiler passes.
// The native implementation interleaves its compatibility hooks here:
//   Source(authored) → PreLex(source) → Parsed(ast) → Resolved(ast) → Typed(ast)
//   → Normalized(ast) → Verified(ast) → Allocated(ast) → Provenanced(ast)
//   → Checked → Realized → Generated(ir) → Optimized(ir) → Linked(bin) → Produced
//
// System plugins ship in plugins/{parsed,resolved,typed,...}/ directories.
// User inline plugins are $(Stage) blocks parsed from source files.
// Per-extension plugin selection via config/targets.dbvl [ext].plugins.
//
// 2026-07-21: Old Collect$/MatchIR$/InsertLiteralImport$/InsertRegistryImport$
// intrinsics removed. Replaced by direct AST navigation DSL (Tag$, Named$,
// ForEach$, Insert$, Delete$, Set$, etc.) operating on the live AST.
//
// 2026-07-15: Removed old PluginHook/PluginAction types. The new trait
// exposes stage-specific methods that return Result<(), String>.

#[cfg(not(target_arch = "wasm32"))]
pub mod composite;
#[cfg(not(target_arch = "wasm32"))]
pub mod entry_plugin;
#[cfg(not(target_arch = "wasm32"))]
pub mod env_plugin;
#[cfg(not(target_arch = "wasm32"))]
pub mod inline_frgn_plugin;
#[cfg(not(target_arch = "wasm32"))]
pub mod intrinsics;
#[cfg(not(target_arch = "wasm32"))]
pub mod loader;
pub mod print_plugin;
pub mod script_plugin;
pub mod stage_block;

use crate::ast::{StageKind, TopLevel};
use crate::target::TargetConfig;
use crate::type_universe::TypeUniverse;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

/// 2026-07-23: In-memory virtual filesystem for macro-generated output.
/// Files written to `virtual://` paths are stored here. Explicit persistent
/// writes use the separate immediate disk path in the evaluator.
pub type Vfs = HashMap<String, String>;

/// A single compiler plugin.
///
/// Each plugin declares which pipeline stages it participates in via
/// `stages()`. The corresponding `on_source`/`on_ast`/`on_ir`/`on_bin`
/// method handles mutable targets. Implement `on_milestone` for read-only
/// observations at Checked, Realized and Produced.
pub trait Plugin: std::fmt::Debug {
    /// Human-readable unique plugin name (e.g. "prelude", "inline-block").
    fn name(&self) -> &str;

    /// Which pipeline stages this plugin runs at.
    fn stages(&self) -> Vec<StageKind>;

    /// Observe a completed guarantee without access to mutable compiler state.
    fn on_milestone(&self, stage: StageKind) -> Result<(), String> {
        Err(format!("plugin '{}' has no {stage:?} observer. Implement on_milestone or remove the registration", self.name()))
    }

    /// Transform authored Source or preprocessed PreLex text.
    fn on_source(&self, _source: &mut String) -> Result<(), String> {
        Ok(())
    }

    /// Transform the AST at the given stage.
    /// The `program` and `universe` are the current compilation state.
    /// Called for every stage where `stage.is_ast_stage()` is true.
    fn on_ast(
        &self,
        _program: &mut Vec<TopLevel>,
        _universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        Ok(())
    }

    /// Native Typed callbacks may mutate either input. Assume an edit
    /// unless the callback can report its changes directly.
    fn on_typed_ast(
        &self,
        program: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<bool, String> {
        self.on_ast(program, universe).map(|()| true)
    }

    /// Transform the IR text after codegen.
    /// Called for every stage where `stage.is_ir_stage()` is true.
    fn on_ir(&self, _ir: &mut String) -> Result<(), String> {
        Ok(())
    }

    /// Transform the binary after linking. Runs at Linked stage only.
    /// The callback receives the path to the compiled binary.
    fn on_bin(&self, _bin_path: &std::path::Path) -> Result<(), String> {
        Ok(())
    }

    /// 2026-07-21: Downcast support for StageBlockPlugin to access
    /// Stage$ plugin injection. Default impl returns None.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }
}

/// An internal entry storing a registered plugin together with its priority.
#[derive(Debug)]
struct PluginEntry {
    plugin: Rc<dyn Plugin>,
    priority: u32,
}

#[derive(Debug, Default)]
struct ScheduleEdits {
    additions: Vec<PluginEntry>,
    disables: Vec<String>,
    program_changed: bool,
}

/// Manages plugin lifecycle: registration, stage dispatch, and filtering.
///
/// Plugins are registered generically via `register()` and sorted by
/// priority within each stage they declare. `filter_for_extension()`
/// narrows the active set to plugins matching the extension's config.
/// CLI overrides (`--disable-plugin`, `--enable-plugin`) are applied
/// via `with_disabled()` and `with_enabled_only()` builders or set
/// directly on the manager.
#[derive(Debug)]
pub struct PluginManager {
    /// All registered plugins (regardless of extension filter).
    all: Vec<PluginEntry>,
    /// Plugin names to skip during dispatch.
    disabled: Vec<String>,
    /// If non-empty, ONLY these plugins run (overrides extension filter).
    enabled_only: Vec<String>,
    explicit_enable_filter: bool,
    /// Scheduling changes requested by the current AST stage.
    pending_schedule: Option<ScheduleEdits>,
    /// 2026-07-23: Capability sandbox for $ intrinsics.
    pub sandbox: crate::macros::eval::Sandbox,
    /// 2026-07-23: Virtual filesystem — stores macro-generated files in memory.
    /// Persistent disk writes use a separate path.
    pub vfs: Vfs,
    /// 2026-07-23: Indices of top-level items generated by $ macro intrinsics.
    /// Used for anti-infinite-recursion: All$() and Tag$() exclude tainted nodes.
    pub tainted_indices: BTreeSet<usize>,
    /// 2026-07-23: Macro expansion traces — maps top-level program indices to
    /// a description of which intrinsic created or last modified each node.
    pub expansion_traces: HashMap<usize, String>,
    /// 2026-07-23: Compile-time function registry — populated by $defn/$txn
    /// definitions inside $(Stage) blocks. Called from eval_nav_chain for
    /// non-$ function calls.
    pub fn_registry: HashMap<String, FnDef>,
    /// 2026-07-25: Evaluated compile-time variables ($let/$const). Values stored
    /// after initializer evaluation. The bool indicates `is_const`.
    pub comptime_vars: HashMap<String, (crate::macros::eval::NavValue, bool)>,
    /// 2026-07-25: Pending $let/$const entries whose initializer expressions
    /// have not yet been evaluated. Keyed by name, stores (expr, is_const).
    /// Evaluated in compile.rs after extraction, before stage block execution.
    pub pending_comptime: HashMap<String, (crate::ast::Expr, bool)>,
    /// 2026-12-01 (stage-validation plan S2): `FileWrite$(…, persist=true)`
    /// artifacts STAGED here instead of written immediately. The build only
    /// flushes them to disk at success — a failed build leaves no partial
    /// artifacts. Keys are the physical paths; last write wins.
    pub staged_artifacts: std::collections::BTreeMap<String, String>,
}

/// A compile-time function, defined via $defn or $txn inside a $(Stage) block.
/// 2026-07-23: Executed by the macro evaluator, not the LLVM backend.
#[derive(Debug, Clone)]
pub enum FnDef {
    Defn(crate::ast::Definition),
    Txn(crate::ast::Transaction),
}

impl PluginManager {
    /// Create an empty plugin manager.
    pub fn new() -> Self {
        PluginManager {
            all: Vec::new(),
            disabled: Vec::new(),
            enabled_only: Vec::new(),
            explicit_enable_filter: false,
            pending_schedule: None,
            sandbox: crate::macros::eval::Sandbox::permissive(),
            vfs: Vfs::new(),
            tainted_indices: BTreeSet::new(),
            expansion_traces: HashMap::new(),
            fn_registry: HashMap::new(),
            comptime_vars: HashMap::new(),
            pending_comptime: HashMap::new(),
            staged_artifacts: std::collections::BTreeMap::new(),
        }
    }

    /// Register a plugin. The manager reads `stages()` and inserts the
    /// plugin into every stage's list.
    ///
    /// 2026-07-15: Phase 2 — Flat registration; the manager distributes
    /// the plugin to all stages it declares. Priority extraction: for
    /// system plugins the priority is read from the plugin metadata; for
    /// inline $(Stage) blocks the priority is parsed from the AST.
    pub fn register(&mut self, plugin: Box<dyn Plugin>) {
        self.register_with_priority(plugin, 100);
    }

    /// Register a plugin with an explicit priority (lower = runs earlier).
    pub fn register_with_priority(&mut self, plugin: Box<dyn Plugin>, priority: u32) {
        self.all.push(PluginEntry {
            plugin: Rc::from(plugin),
            priority,
        });
    }

    /// Add plugin names to the disabled list. These plugins will be
    /// skipped during dispatch even if they pass the extension filter.
    /// 2026-07-15: Phase 2f — CLI support.
    pub fn with_disabled(mut self, names: Vec<String>) -> Self {
        self.disabled = names;
        self
    }

    /// Override plugin filter to only run these plugins.
    pub fn with_enabled_only(mut self, names: Vec<String>) -> Self {
        self.explicit_enable_filter = !names.is_empty();
        self.enabled_only = names;
        self
    }

    /// Set the sandbox for $ intrinsic capability checking.
    /// 2026-07-23: Default is permissive (all capabilities granted).
    /// Call with a restricted sandbox before running untrusted plugins.
    pub fn with_sandbox(mut self, sandbox: crate::macros::eval::Sandbox) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// Return a reference to the current sandbox.
    /// 2026-07-23: Used by the macro evaluator to check capabilities.
    pub fn sandbox(&self) -> &crate::macros::eval::Sandbox {
        &self.sandbox
    }

    /// Return a mutable reference to the sandbox.
    pub fn sandbox_mut(&mut self) -> &mut crate::macros::eval::Sandbox {
        &mut self.sandbox
    }
    /// Returns the current enabled_only list (may be empty).
    pub fn enabled_only(&self) -> &[String] {
        &self.enabled_only
    }

    /// 2026-07-23: Mutable accessor for adding inline plugins.
    pub fn enabled_only_mut(&mut self) -> &mut Vec<String> {
        &mut self.enabled_only
    }

    /// Return the list of plugin names enabled after applying:
    /// 1. Extension filter (if provided)
    /// 2. Disabled list removal
    /// 3. Enabled-only override (if non-empty)
    ///
    /// 2026-07-15: Phase 2 — Centralised filter logic so the caller
    /// can inspect which plugins will run without duplicating filtering.
    fn enabled_names(&self, ext_filter: Option<&[String]>) -> Vec<String> {
        let enabled: Vec<String> = self
            .all
            .iter()
            .filter(|entry| {
                let name = entry.plugin.name().to_string();
                // Extension filter: only if the name is in the extension's list
                if let Some(allowed) = ext_filter {
                    if !allowed.contains(&name) {
                        return false;
                    }
                }
                true
            })
            .map(|entry| entry.plugin.name().to_string())
            .collect();

        if self.enabled_only.is_empty() {
            enabled
                .into_iter()
                .filter(|n| !self.disabled.contains(n))
                .collect()
        } else {
            self.enabled_only
                .iter()
                .filter(|n| enabled.contains(n))
                .cloned()
                .collect()
        }
    }

    /// Filter plugins to only those allowed for the given file extension.
    /// Reads the extension's plugin list from `TargetConfig`. If the
    /// extension has no plugin list (None), uses the default set.
    ///
    /// 2026-07-15: Phase 2 — Per-extension plugin selection from
    /// config/targets.dbvl [ext].plugins.
    pub fn filter_for_extension(&mut self, ext: &str, config: &TargetConfig) {
        let allowed = config
            .lookup(ext)
            .and_then(|entry| entry.plugins.as_ref())
            .cloned()
            .unwrap_or_else(|| vec!["prelude".to_string()]);

        let allowed: Vec<String> = self
            .all
            .iter()
            .map(|entry| entry.plugin.name().to_string())
            .filter(|name| allowed.contains(name))
            .collect();

        // When filter_for_extension is used, we set enabled_only to the
        // intersection of the extension's plugin list and registered plugins.
        self.enabled_only = allowed;
        self.explicit_enable_filter = false;
    }

    /// Avoid copying the authored input when no Source transform is active.
    pub fn authored_source<'a>(
        &mut self,
        source: &'a str,
    ) -> Result<std::borrow::Cow<'a, str>, String> {
        let mut input = std::borrow::Cow::Borrowed(source);
        self.dispatch(StageKind::Source, |plugin| plugin.on_source(input.to_mut()))?;
        Ok(input)
    }

    /// Run all active plugins' `on_source` at the given stage.
    pub fn run_source(&mut self, stage: StageKind, source: &mut String) -> Result<(), String> {
        self.dispatch(stage, |plugin| plugin.on_source(source))
    }

    pub fn run_milestone(&mut self, stage: StageKind) -> Result<(), String> {
        self.dispatch(stage, |plugin| plugin.on_milestone(stage))
    }

    fn callbacks(&self, stage: StageKind) -> Vec<Rc<dyn Plugin>> {
        self.active_plugins(None)
            .into_iter()
            .filter(|entry| entry.plugin.stages().contains(&stage))
            .map(|entry| Rc::clone(&entry.plugin))
            .collect()
    }

    fn dispatch(
        &mut self,
        stage: StageKind,
        mut invoke: impl FnMut(&dyn Plugin) -> Result<(), String>,
    ) -> Result<(), String> {
        for plugin in self.callbacks(stage) {
            self.sandbox.consume(plugin.name())?;
            invoke(plugin.as_ref())?;
        }
        Ok(())
    }

    /// Run all active plugins' `on_ast` at the given stage.
    /// Valid for all AST stages (Parsed through Provenanced).
    /// 2026-11-30: Own the scheduled callbacks independently of the
    /// registry while the evaluator borrows the manager. Stage$ edits
    /// reach the registry only after the stage succeeds.
    pub fn run_ast(
        &mut self,
        stage: StageKind,
        program: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        self.run_ast_with_edits(stage, program, universe)
            .map(|_| ())
    }

    pub(crate) fn has_late_ast_plugins(&self) -> bool {
        self.active_plugins(None).iter().any(|entry| {
            entry
                .plugin
                .stages()
                .iter()
                .any(|stage| *stage > StageKind::Typed && stage.is_ast_stage())
        })
    }

    pub(crate) fn record_program_edit(&mut self, changed: bool) {
        if let Some(edits) = &mut self.pending_schedule {
            edits.program_changed |= changed;
        }
    }

    /// Run one AST stage and report whether a plugin changed the program.
    ///
    /// Typed callbacks report mutation through `on_typed_ast`; StageBlock
    /// intrinsics record structural edits directly. Callers that run mutable
    /// stages use the bool to revalidate derived facts before consumption.
    pub fn run_ast_with_edits(
        &mut self,
        stage: StageKind,
        program: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<bool, String> {
        let callbacks = self.callbacks(stage);
        self.pending_schedule = Some(ScheduleEdits::default());
        let result = callbacks.into_iter().try_for_each(|plugin| {
            // 2026-12-19 (#289 Slice 1): every plugin invocation consumes one
            // macro-budget unit. Native builds default to unlimited (budget 0);
            // the kernel installs a finite positive budget.
            self.sandbox.consume(plugin.name())?;
            match plugin
                .as_any()
                .and_then(|p| p.downcast_ref::<stage_block::StageBlockPlugin>())
            {
                Some(block) => block.evaluate_body(program, universe, Some(self)),
                None if stage == StageKind::Typed => {
                    let changed = plugin.on_typed_ast(program, universe)?;
                    self.record_program_edit(changed);
                    Ok(())
                }
                None => {
                    plugin.on_ast(program, universe)?;
                    // Native callbacks can mutate the AST or the universe.
                    // Neither input has a structural revision counter.
                    self.record_program_edit(stage > StageKind::Typed);
                    Ok(())
                }
            }
        });
        let edits = self
            .pending_schedule
            .take()
            .expect("AST stage owns its edit queue");
        result?;
        if stage == StageKind::Parsed && program.iter().any(script_plugin::is_beginprogram_marker) {
            return Err("`beginprogram` requires the script plugin. Enable it or use a node with a `[beginprogram]` guard.".into());
        }
        if stage == StageKind::Parsed && program.iter().any(script_plugin::is_script_control) {
            return Err("top-level macro statements, `foreach`, `when` and `endprogram` require a flat Briev script. Enable the script plugin and use a script without a declared entry, or move these statements inside a defn or node. Use `hold` to declare a static law.".into());
        }
        let changed = edits.program_changed;
        self.apply_schedule_edits(edits);
        Ok(changed)
    }

    /// Run all active plugins' `on_ir` at the given stage.
    /// Valid for Generated and Optimized.
    pub fn run_ir(&self, stage: StageKind, ir: &mut String) -> Result<(), String> {
        for entry in self.active_plugins(None) {
            if entry.plugin.stages().contains(&stage) {
                entry.plugin.on_ir(ir)?;
            }
        }
        Ok(())
    }

    /// Flush staged `FileWrite$` artifacts to physical disk.
    ///
    /// 2026-12-01 (stage-validation plan S2): called once at build success.
    /// Each path is written last-write-wins (BTreeMap iteration is sorted,
    /// so the order is deterministic); parent directories are created on
    /// demand. An empty staged set is a no-op, so the call is idempotent.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn publish_staged_artifacts(&mut self) -> Result<(), String> {
        for (path, content) in self.staged_artifacts.iter() {
            Self::publish_one_artifact(path, content)?;
        }
        Ok(())
    }

    /// Write one staged artifact to disk, creating parent directories on
    /// demand. 2026-12-01 (stage-validation plan S2): the per-file step of
    /// `publish_staged_artifacts`, kept flat so the loop stays a straight pass.
    #[cfg(not(target_arch = "wasm32"))]
    fn publish_one_artifact(path: &str, content: &str) -> Result<(), String> {
        if let Some(parent) = std::path::Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "artifact publication: cannot create dir '{}': {}",
                        parent.display(),
                        e
                    )
                })?;
            }
        }
        std::fs::write(path, content)
            .map_err(|e| format!("artifact publication: cannot write '{}': {}", path, e))?;
        println!("published {}", path);
        Ok(())
    }

    /// Run all active plugins' `on_bin` at the Linked stage.
    pub fn run_bin(&self, bin_path: &std::path::Path) -> Result<(), String> {
        for entry in self.active_plugins(None) {
            if entry.plugin.stages().contains(&StageKind::Linked) {
                entry.plugin.on_bin(bin_path)?;
            }
        }
        Ok(())
    }

    /// Return all active plugins in priority order.
    ///
    /// A plugin is active if:
    /// - Its name is in `enabled_only` (if non-empty), OR it passes the
    ///   extension filter (already applied at construction time)
    /// - Its name is NOT in the disabled list
    ///
    /// 2026-07-15: Phase 2 — Flat control flow via guard clauses.
    fn active_plugins(&self, ext_filter: Option<&[String]>) -> Vec<&PluginEntry> {
        let mut active: Vec<&PluginEntry> = self
            .all
            .iter()
            .filter(|entry| {
                let name = entry.plugin.name();

                // 2026-08-27 (--disable-plugin bug, probed via B1 CIRCT probe):
                // the DISABLED check must precede the enabled_only override.
                // With an extension filter active (.bv ⇒ enabled_only =
                // ["prelude", …]), the old ordering early-returned true for
                // "prelude" BEFORE consulting the disabled list — so
                // --no-std/--disable-plugin prelude silently did nothing and
                // the LLVM stdlib prelude always loaded. Explicit disable
                // wins over every allow-path.
                if self.disabled.contains(&name.to_string()) {
                    return false;
                }

                // Check enabled_only override
                if !self.enabled_only.is_empty() {
                    return self.enabled_only.contains(&name.to_string());
                }

                // Check extension filter
                if let Some(allowed) = ext_filter {
                    if !allowed.contains(&name.to_string()) {
                        return false;
                    }
                }

                true
            })
            .collect();

        // Stable sort by priority (lower = earlier)
        active.sort_by_key(|entry| entry.priority);
        active
    }

    /// Number of registered plugins (before filtering).
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Return the names of all registered plugins (regardless of filtering).
    pub fn list_names(&self) -> Vec<String> {
        self.all
            .iter()
            .chain(
                self.pending_schedule
                    .iter()
                    .flat_map(|edits| &edits.additions),
            )
            .map(|e| e.plugin.name().to_string())
            .collect()
    }

    /// Add a plugin name to the disabled list outside stage dispatch.
    pub fn disable_plugin(&mut self, name: &str) {
        if !self.disabled.contains(&name.to_string()) {
            self.disabled.push(name.to_string());
        }
    }

    pub(crate) fn schedule_disable(&mut self, name: String) -> Result<(), String> {
        let edits = self
            .pending_schedule
            .as_mut()
            .ok_or("Stage$.Remove$ requires an active AST stage")?;
        edits.disables.push(name);
        Ok(())
    }

    fn apply_schedule_edits(&mut self, edits: ScheduleEdits) {
        for entry in edits.additions {
            if !self.explicit_enable_filter && !self.enabled_only.is_empty() {
                self.enabled_only.push(entry.plugin.name().to_string());
            }
            self.all.push(entry);
        }
        for name in edits.disables {
            self.disable_plugin(&name);
        }
    }

    /// Register a plugin during a stage (forward-only).
    /// Returns an error if the plugin's stage ≤ the current stage.
    pub fn register_during_stage(
        &mut self,
        plugin: Box<dyn Plugin>,
        priority: u32,
        current_stage: StageKind,
    ) -> Result<(), String> {
        let plugin_stages = plugin.stages();
        for s in &plugin_stages {
            if *s <= current_stage {
                return Err(format!(
                    "cannot register plugin at stage {:?} from stage {:?} — forward-only",
                    s, current_stage
                ));
            }
        }
        let edits = self
            .pending_schedule
            .as_mut()
            .ok_or("Stage$.Insert$ requires an active AST stage")?;
        edits.additions.push(PluginEntry {
            plugin: Rc::from(plugin),
            priority,
        });
        Ok(())
    }
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test plugin that records which methods were called.
    #[derive(Debug)]
    struct TestPlugin {
        name: String,
        stages: Vec<StageKind>,
    }

    impl TestPlugin {
        fn new(name: &str, stages: Vec<StageKind>) -> Self {
            TestPlugin {
                name: name.to_string(),
                stages,
            }
        }
    }

    impl Plugin for TestPlugin {
        fn name(&self) -> &str {
            &self.name
        }
        fn stages(&self) -> Vec<StageKind> {
            self.stages.clone()
        }
    }

    fn empty_state() -> (Vec<TopLevel>, TypeUniverse) {
        (vec![], TypeUniverse::new())
    }

    #[test]
    fn test_empty_manager() {
        let mgr = PluginManager::new();
        assert!(mgr.is_empty());
        assert_eq!(mgr.len(), 0);
    }

    #[test]
    fn test_register_plugin() {
        let mut mgr = PluginManager::new();
        let p = TestPlugin::new("test:noop", vec![StageKind::Parsed]);
        mgr.register(Box::new(p));
        assert_eq!(mgr.len(), 1);
    }

    #[derive(Debug)]
    struct LateMutator;

    impl Plugin for LateMutator {
        fn name(&self) -> &str {
            "test:late-mutator"
        }
        fn stages(&self) -> Vec<StageKind> {
            vec![StageKind::Normalized]
        }
        fn on_ast(
            &self,
            program: &mut Vec<TopLevel>,
            _universe: &mut TypeUniverse,
        ) -> Result<(), String> {
            program.push(TopLevel::Statement(Box::new(
                crate::ast::Statement::Expression(crate::ast::Expr::Decimal(1)),
            )));
            Ok(())
        }
    }

    #[test]
    fn native_late_ast_mutation_is_reported() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(LateMutator));
        let (mut program, mut universe) = empty_state();
        assert!(
            mgr.run_ast_with_edits(StageKind::Normalized, &mut program, &mut universe)
                .unwrap(),
            "a native late-stage mutation must be reported for revalidation"
        );
        assert_eq!(program.len(), 1);
    }

    #[test]
    fn test_parsed_ast_continues() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:parsed",
            vec![StageKind::Parsed],
        )));
        let (mut program, mut universe) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .is_ok());
    }

    #[test]
    fn test_typed_ast_continues() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:typed",
            vec![StageKind::Typed],
        )));
        let (mut program, mut universe) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Typed, &mut program, &mut universe)
            .is_ok());
    }

    #[test]
    fn test_generated_ir_continues() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:generated",
            vec![StageKind::Generated],
        )));
        let mut ir = String::new();
        assert!(mgr.run_ir(StageKind::Generated, &mut ir).is_ok());
    }

    #[test]
    fn test_optimized_ir_continues() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:optimized",
            vec![StageKind::Optimized],
        )));
        let mut ir = String::new();
        assert!(mgr.run_ir(StageKind::Optimized, &mut ir).is_ok());
    }

    #[test]
    fn test_enabled_only_filter() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "plugin:a",
            vec![StageKind::Parsed],
        )));
        mgr.register(Box::new(TestPlugin::new(
            "plugin:b",
            vec![StageKind::Parsed],
        )));
        mgr = mgr.with_enabled_only(vec!["plugin:a".to_string()]);

        let (mut program, mut universe) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .is_ok());

        let names = mgr.enabled_names(None);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0], "plugin:a");
    }

    #[test]
    fn test_disabled_skips_plugin() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "plugin:a",
            vec![StageKind::Parsed],
        )));
        mgr.register(Box::new(TestPlugin::new(
            "plugin:b",
            vec![StageKind::Parsed],
        )));
        mgr = mgr.with_disabled(vec!["plugin:b".to_string()]);

        let names = mgr.enabled_names(None);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0], "plugin:a");
    }

    #[test]
    fn test_plugin_not_called_for_wrong_stage() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:typedonly",
            vec![StageKind::Typed],
        )));
        let (mut program, mut universe) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .is_ok());
        let (mut program2, mut universe2) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Typed, &mut program2, &mut universe2)
            .is_ok());
    }

    #[test]
    fn test_multiple_stages() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "test:dual",
            vec![StageKind::Parsed, StageKind::Generated],
        )));
        let (mut program, mut universe) = empty_state();
        assert!(mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .is_ok());
        let mut ir = String::new();
        assert!(mgr.run_ir(StageKind::Generated, &mut ir).is_ok());
    }

    fn register_block(mgr: &mut PluginManager, name: &str, source: &str) {
        let tokens = crate::lexer::tokenize(source).unwrap();
        let program = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        let [TopLevel::StageBlock(block)] = program.as_slice() else {
            panic!("expected exactly one stage block");
        };
        mgr.register_with_priority(
            Box::new(loader::StageBlockPlugin::new(name.into(), block.clone())),
            block.priority,
        );
    }

    fn stage_source(path: &std::path::Path) -> String {
        let path = serde_json::to_string(path.to_str().unwrap()).unwrap();
        format!("Stage$.Insert$({path});")
    }

    #[test]
    fn stage_edits_commit_for_later_phases_under_the_extension_filter() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("extra.bv");
        std::fs::write(
            &path,
            r#"
            $(Parsed) { FileWrite$("virtual://retroactive", "unexpected"); };
            $(Typed @ highest) { FileWrite$("virtual://later", "last"); };
            $(Typed @ lowest) { FileWrite$("virtual://later", "first"); };
        "#,
        )
        .unwrap();
        let mut mgr = PluginManager::new();
        register_block(
            &mut mgr,
            "prelude-native",
            &format!(
                r#"
            $(Parsed @ lowest) {{
                {}
                Stage$.Remove$("script");
                Stage$.Remove$("entry");
                let names = Stage$.List$();
                let joined = StrJoin$(names, ",");
                FileWrite$("virtual://names", joined);
            }};
        "#,
                stage_source(&path)
            ),
        );
        register_block(
            &mut mgr,
            "script",
            r#"
            $(Parsed @ highest) { FileWrite$("virtual://same-phase", "ran"); };
        "#,
        );
        register_block(
            &mut mgr,
            "entry",
            r#"
            $(Typed) { FileWrite$("virtual://removed", "unexpected"); };
        "#,
        );
        mgr.filter_for_extension(".bv", &TargetConfig::load());
        let (mut program, mut universe) = empty_state();
        mgr.run_ast(StageKind::Parsed, &mut program, &mut universe)
            .unwrap();
        assert_eq!(mgr.vfs.get("same-phase").map(String::as_str), Some("ran"));
        assert!(mgr.vfs["names"].contains("extra-inject-0"));
        assert!(!mgr.vfs.contains_key("later"));
        mgr.run_ast(StageKind::Typed, &mut program, &mut universe)
            .unwrap();
        assert_eq!(mgr.vfs.get("later").map(String::as_str), Some("last"));
        assert!(!mgr.vfs.contains_key("removed"));
        assert!(!mgr.vfs.contains_key("retroactive"));
    }

    #[test]
    fn failed_ast_phase_discards_registration_and_removal_requests() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("extra.bv");
        std::fs::write(
            &path,
            r#"
            $(Typed) { FileWrite$("virtual://injected", "unexpected"); };
        "#,
        )
        .unwrap();
        let mut mgr = PluginManager::new();
        register_block(
            &mut mgr,
            "schedule",
            &format!(
                r#"
            $(Parsed @ lowest) {{ {} Stage$.Remove$("keep"); }};
        "#,
                stage_source(&path)
            ),
        );
        register_block(
            &mut mgr,
            "reject",
            r#"
            $(Parsed @ highest) { EmitError$("failed phase"); };
        "#,
        );
        register_block(
            &mut mgr,
            "keep",
            r#"
            $(Typed) { FileWrite$("virtual://original", "ran"); };
        "#,
        );
        let (mut program, mut universe) = empty_state();
        let error = mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .unwrap_err();
        assert_eq!(error, "failed phase");
        assert_eq!(mgr.list_names(), ["schedule", "reject", "keep"]);
        mgr.run_ast(StageKind::Typed, &mut program, &mut universe)
            .unwrap();
        assert_eq!(mgr.vfs.get("original").map(String::as_str), Some("ran"));
        assert!(!mgr.vfs.contains_key("injected"));
    }

    #[test]
    fn stage_file_registration_requires_read_permission() {
        let mut mgr = PluginManager::new().with_sandbox(crate::macros::eval::Sandbox::default());
        register_block(
            &mut mgr,
            "schedule",
            r#"
            $(Parsed) { Stage$.Insert$("missing.bv"); };
        "#,
        );
        let (mut program, mut universe) = empty_state();
        let error = mgr
            .run_ast(StageKind::Parsed, &mut program, &mut universe)
            .unwrap_err();
        assert!(
            error.contains("Stage$.Insert$") && error.contains("DiskRead"),
            "{error}"
        );
        assert_eq!(mgr.list_names(), ["schedule"]);
    }

    #[test]
    fn stage_registration_respects_explicit_enable_and_disable_filters() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("extra.bv");
        std::fs::write(
            &path,
            r#"
            $(Typed) { FileWrite$("virtual://extra", "ran"); };
        "#,
        )
        .unwrap();
        let source = format!("$(Parsed) {{ {} }};", stage_source(&path));
        let registered_name = "extra-inject-0";
        for (mut mgr, should_run) in [
            (
                PluginManager::new().with_enabled_only(vec!["schedule".to_string()]),
                false,
            ),
            (
                PluginManager::new()
                    .with_enabled_only(vec!["schedule".to_string(), registered_name.into()]),
                true,
            ),
            (
                PluginManager::new().with_disabled(vec![registered_name.into()]),
                false,
            ),
        ] {
            register_block(&mut mgr, "schedule", &source);
            let (mut program, mut universe) = empty_state();
            mgr.run_ast(StageKind::Parsed, &mut program, &mut universe)
                .unwrap();
            assert!(mgr.list_names().iter().any(|name| name == registered_name));
            mgr.run_ast(StageKind::Typed, &mut program, &mut universe)
                .unwrap();
            assert_eq!(mgr.vfs.contains_key("extra"), should_run);
        }
    }

    #[test]
    fn test_filter_for_extension() {
        let mut mgr = PluginManager::new();
        mgr.register(Box::new(TestPlugin::new(
            "prelude-native",
            vec![StageKind::Parsed],
        )));
        mgr.register(Box::new(TestPlugin::new(
            "some-other",
            vec![StageKind::Parsed],
        )));
        let config = TargetConfig::load();
        mgr.filter_for_extension(".bv", &config);
        let names = mgr.enabled_names(None);
        // 2026-09-09 (Family A/B): .bv now enables prelude-native (the plain
        // prelude plus cast_lanes + float_fmt for the pure-Briev runtime).
        assert_eq!(names.len(), 1);
        assert_eq!(names[0], "prelude-native");
    }
}
