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
// Runtime Exception for Use as a Language:
// When the Work or any Derivative Work thereof is used to generate code
// ("generated code"), such generated code shall not be subject to the
// terms of this License, provided that the generated code itself is not
// a Derivative Work of the Work. This exception does not apply to code
// that is itself a compiler, interpreter, or similar tool that incorporates
// or embeds the Work.

use crate::ast::{Expr, Import, ImportKind, StageKind, TopLevel, Type};
use crate::conformance::{SourceKind, classify};
use crate::dbriev::v2 as dbriev_v2;
use crate::import_names::{
    is_private_symbol, private_identity, private_symbol_name, rewrite_item_references,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Per-scope selective-import provenance: `(origin module id, local name)`
/// -> the declaration's original exported name. Scoped to one resolved
/// program (module/root) so an alias never leaks across unrelated scopes.
type PublicAliases = HashMap<(u32, String), String>;

// 2026-07-21: Prelude is now a system plugin (plugins/parsed/prelude.bv) that
// runs at the $(Parsed) stage via the AST navigation DSL (Tag$ + Insert$).
// 2026-07-15: Removed hardcoded prelude injection.
// Removed fields: use_stdlib, core_imported. Removed method: with_use_stdlib.

/// Load the module registry from config/module-registry.toml (or its Data
/// Briev form module-registry.dbvl — Phase 3, 2026-08-03).
/// When the file doesn't exist or can't be parsed, returns an empty map
/// so that Registry imports fall back to literal filesystem resolution.
/// 2026-07-15: Phase 7i
fn load_module_registry() -> HashMap<String, String> {
    crate::dbriev::config_db::load_string_registry(Path::new("config"), "module-registry")
}

/// 2026-09-25 (interop Wave 1, plan `2026-09-25-interop-wave1.md` C1): the
/// provenance record for one loaded module — every file-backed load (Briev
/// `.bv`, electronics `.ebv`, CSS, SVG, DBriev `.dbv`) registers exactly one
/// record, appended once (cache hits reuse the record's id, so a diamond
/// import shares a single id across both splice sites).
///
/// `item_origins` on the resolver is the parallel shadow vector: index i
/// carries `Some(module id)` when items[i] came from a module and `None`
/// when it is a root-file item or generated (e.g. `import "target"` board
/// items are synthesized from board DBriev tables, not one source file).
///
/// Consumers: the cross-dialect collision rule (Wave 1 C4) needs to know
/// WHICH module a colliding name came from, and per-module dialect semantics
/// (C3) key off `kind`. Zero behavior change on its own — nothing reads the
/// fields until C3/C4 land.
///
/// How to undo: delete `ModuleRecord`, the two resolver fields,
/// `push_module`, and the origins threading (every mirror mutation pairs
/// with an items mutation — see `resolve_imports_inner`).
#[derive(Debug, Clone)]
pub struct ModuleRecord {
    pub specifier: String,
    pub source_path: PathBuf,
    pub kind: Option<SourceKind>,
}

// 2026-12-22: a literal spelling identifies a module only within its
// lookup scope. Asset loaders also bind the projected name at load time.
// Keep paths lossless, including non-UTF8 parent directories.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ModuleKey {
    specifier: String,
    directory: Option<PathBuf>,
    binding: Option<String>,
}

impl ModuleKey {
    fn new(import: &Import, source: &Path) -> Self {
        let path = import.path();
        let projected = [".svg", ".dbv", ".dbvl"]
            .iter()
            .any(|ext| path.ends_with(ext));
        let local = projected
            || path.ends_with(".css")
            || path.ends_with(".bad")
            || relative_code_path(path);
        Self {
            specifier: path.to_owned(),
            directory: source.parent().filter(|_| local).map(Path::to_path_buf),
            binding: import
                .symbols
                .first()
                .filter(|_| projected)
                .map(|(name, _)| name.clone()),
        }
    }
}

fn relative_code_path(path: &str) -> bool {
    path.starts_with("./") || path.starts_with("../")
}

// 2026-12-30: only raw, successfully parsed plain Briev can cross
// revisions. Cap retained source and module count independently. These
// are admission limits, not a bound on the heap size of a parsed tree.
#[derive(Default)]
struct ModuleParses {
    previous: HashMap<PathBuf, (String, Vec<TopLevel>)>,
    current: HashMap<PathBuf, (String, Vec<TopLevel>)>,
    bytes: usize,
    hits: usize,
}

impl ModuleParses {
    fn lookup(&mut self, path: &Path, source: &str) -> Option<Vec<TopLevel>> {
        let (old, items) = self.previous.remove(path)?;
        if old != source {
            return None;
        }
        let result = items.clone();
        self.retain(path, old, items);
        self.hits += 1;
        Some(result)
    }

    fn retain(&mut self, path: &Path, source: String, items: Vec<TopLevel>) {
        self.bytes += source.len();
        self.current.insert(path.to_owned(), (source, items));
    }

    fn admits(&self, path: &Path, source: &str) -> bool {
        path.extension().is_some_and(|ext| ext == "bv")
            && self.current.len() < 128
            && source.len() <= (4 << 20) - self.bytes
    }
}

pub struct ImportResolver {
    pub(crate) policies: Option<crate::policy::PolicyRegistry>,
    policy_graph: crate::policy::Inheritance,
    policy_ids: HashMap<ModuleKey, u32>,
    policy_parent: Option<u32>,
    parses: Option<Box<ModuleParses>>,
    canonical_modules: HashMap<PathBuf, ModuleKey>,
    loaded_modules:
        HashMap<ModuleKey, (Vec<TopLevel>, Vec<String>, Vec<Option<u32>>, PublicAliases)>,
    search_paths: Vec<PathBuf>,
    root_path: PathBuf,
    stdlib_path: Option<PathBuf>,
    /// Board name for `import "target"` resolution (e.g., "stm32f407").
    board_name: Option<String>,
    // 2026-07-01: Cycle detection for import resolution.
    // Tracks physical files currently being resolved to detect A→B→A cycles.
    in_progress: HashSet<PathBuf>,
    /// Registry mapping from module names to filesystem paths.
    /// Loaded from config/module-registry.toml or hardcoded fallback.
    /// 2026-07-15: Phase 7i — import <name> resolution.
    registry: HashMap<String, String>,
    /// 2026-08-09 (Phase 11, Slice 2): the deterministic resolution record —
    /// (import specifier → canonical resolved path), in source order. SPEC
    /// §7.1 requires resolution to be deterministic AND to record the resolved
    /// path; this is the audit trail (reproducible builds, diagnostics).
    pub resolved_paths: Vec<(String, String)>,
    /// Files consumed during resolution that are not parsed module records
    /// (for example target-board tables read by `import "target"`). Native
    /// test reuse fingerprints these alongside `modules` and `bad_imports`.
    pub input_files: Vec<PathBuf>,
    /// Missing higher-priority candidates can shadow a previously resolved module.
    pub missing_candidates: Vec<PathBuf>,
    /// 2026-09-22 (per-arch stdlib boot entries): resolved absolute paths
    /// of `.bad` imports at the `.bv` top level. The resolver records them
    /// (a `.bad` file is never parsed as Briev); the bad backend inlines
    /// them when compiling `bootstrap bad` bodies.
    pub bad_imports: Vec<PathBuf>,
    /// 2026-09-25 (interop Wave 1 C1): append-only provenance table —
    /// index = module id. See `ModuleRecord` for the full rationale.
    pub modules: Vec<ModuleRecord>,
    /// 2026-09-25 (interop Wave 1 C1): parallel to the FINAL items vector
    /// returned by `resolve_imports` — `None` = root-file or generated item,
    /// `Some(id)` = `modules[id]`. Kept in lockstep with every items
    /// mutation (splice/dedup/filter) inside `resolve_imports_inner`.
    pub item_origins: Vec<Option<u32>>,
    /// 2026-09-25 (interop Wave 1 C3): per-module dialect prelude. Given a
    /// resolved module path, build the scoped PluginManager whose
    /// Parsed-stage plugins run on the module AFTER parse and BEFORE nested
    /// resolution (`resolve_import`), so the `Import$` anchors its prelude
    /// splices are resolved by the inner walk — exactly the stage order a
    /// root file gets (`pipeline::compile_to_typed` runs Parsed, then
    /// resolves). Built from the ROOT's BuildOptions via
    /// `pipeline::module_plugin_factory`, so a module gets the per-extension
    /// treatment `config/targets.dbvl` gives a root file of its dialect
    /// (including `--no-std`'s prelude family and CLI enable/disable).
    /// `None` = modules parse plain (pre-C3 behavior; `library::parse_and_check`
    /// keeps it — that path runs no plugin stages even at the root).
    /// How to undo: drop this field, the `run_ast` block in `resolve_import`,
    /// and `pipeline::module_plugin_factory`.
    pub plugin_factory: Option<Box<dyn Fn(&str) -> Result<crate::plugin::PluginManager, String>>>,
    pub compile_abv: Option<Box<crate::abv_import::CompileAbv>>,
    pub accelerated_module: Option<(PathBuf, crate::backend::spirv::runner::RunnerArtifact)>,
}

/// 2026-10-20 (PR #26 reconciliation — trait defaults cross-module):
/// structural conformance means NOTHING references the trait by name
/// (`ByteBuf`/`GrowBuf` conform to `ByteSink` without naming it), so the
/// reference closure dropped the trait from a named-import splice and the
/// typechecker could not resolve its DEFAULT members in the importer
/// (`put_u16_be` has no member). Keep every trait declaration from a module
/// origin that contributed a kept item: a module's trait surface is part of
/// its public API, and unused traits emit no code. Split out of
/// `filter_items_with_origins` (Praetor complexity).
fn retain_module_traits(
    items: &[TopLevel],
    origins: &[Option<u32>],
    keep: &mut std::collections::HashSet<String>,
) {
    let kept_origins: std::collections::HashSet<u32> = items
        .iter()
        .zip(origins)
        .filter(|(it, _)| item_name(it).map_or(false, |n| keep.contains(n)))
        .filter_map(|(_, o)| *o)
        .collect();
    for (item, origin) in items.iter().zip(origins) {
        if let TopLevel::Trait(t) = item {
            let same_module = origin.map_or(true, |o| kept_origins.contains(&o));
            if same_module {
                keep.insert(t.name.clone());
            }
        }
    }
}

/// The name of a top-level item, if it carries one.
pub(crate) fn item_name(item: &TopLevel) -> Option<&str> {
    match item {
        TopLevel::Definition(d) => Some(d.name.as_str()),
        TopLevel::Signature(s) => Some(s.name.as_str()),
        TopLevel::ForeignBinding(fb) => Some(fb.effective_briev_name()),
        TopLevel::Transaction(t) => Some(t.name.as_str()),
        TopLevel::Constant(c) => Some(c.name.as_str()),
        TopLevel::Obj(s) => Some(s.name.as_str()),
        TopLevel::TypeDef(t) => Some(t.name.as_str()),
        TopLevel::Enum(e) => Some(e.name.as_str()),
        TopLevel::Trait(t) => Some(t.name.as_str()),
        TopLevel::Impl(i) => Some(i.target.as_str()),
        TopLevel::StaticStruct(s) => Some(s.name.as_str()),
        TopLevel::StateDecl(s) => Some(s.name.as_str()),
        TopLevel::Trigger(trg) => Some(trg.name.as_str()),
        TopLevel::TriggerBinding { name, .. } => Some(name.as_str()),
        TopLevel::Cell(c) => Some(c.name.as_str()),
        // 2026-09-11 (library globals): a top-level `let` is a named state
        // item — it imports (and lands in the program's state struct) like
        // any other named declaration. Previously dropped, which made
        // library-level mutable state impossible (the fasta buffered-stdout
        // gap, BUGS.md 2026-09-11).
        TopLevel::Statement(s) => match s.as_ref() {
            crate::ast::Statement::Let { name, .. } => Some(name.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// The item's name as an owned String (for HashSet membership).
fn top_level_name(item: &TopLevel) -> Option<String> {
    item_name(item).map(|s| s.to_string())
}

/// Items the import filter always splices verbatim (module-wide linkage,
/// compile-time stages, and foreign ABI edges). Their names never participate
/// in private-dependency renaming (#307).
fn always_imported(item: &TopLevel) -> bool {
    matches!(
        item,
        TopLevel::ForeignBinding { .. }
            | TopLevel::Stylesheet(_)
            | TopLevel::SvgComponent { .. }
            | TopLevel::LinkDependency(_)
            | TopLevel::StageBlock(_)
            | TopLevel::CompileTimeDefn(_)
            | TopLevel::CompileTimeTxn(_)
            | TopLevel::CompileTimeLet(_, _)
            | TopLevel::CompileTimeConst(_, _)
    )
}

struct PrivateRenameContext<'a> {
    keep: &'a HashSet<String>,
    public_names: &'a HashSet<String>,
    sed_names: &'a [String],
    rename: &'a HashMap<String, String>,
    source_aliases: &'a PublicAliases,
}

impl PrivateRenameContext<'_> {
    fn should_rename(&self, name: &str) -> bool {
        self.keep.contains(name)
            && !self.public_names.contains(name)
            && !is_private_symbol(name)
            && !self.sed_names.iter().any(|s| s == name)
    }
}

/// Names the importing module's own code refers to (types, calls, state).
/// Resolution uses this set to keep a transitively pulled dependency at its
/// source name when the importer itself refers to it (`Result` is the
/// canonical case: fs.bv imports constructors but writes `Result<...>` in its
/// signatures). Names declared by the importer are excluded so its own helper
/// with the same spelling does not force an imported helper public.
fn importer_reference_names(
    items: &[TopLevel],
    origins: &[Option<u32>],
    own_origin: Option<u32>,
) -> HashSet<String> {
    let own_items: Vec<&TopLevel> = items
        .iter()
        .zip(origins)
        .filter(|(_, origin)| **origin == own_origin)
        .map(|(item, _)| item)
        .collect();
    let own: HashSet<String> = own_items
        .iter()
        .filter_map(|item| item_name(item))
        .map(str::to_string)
        .collect();
    let mut refs = HashSet::new();
    for item in own_items {
        refs.extend(crate::import_names::collect_reference_names(item));
    }
    refs.retain(|name| !own.contains(name));
    refs
}

impl ImportResolver {
    /// Declaration names contributed by the modules loaded for this unit.
    ///
    /// 2026-11-17 (skip-origin reporting): the body prover is handed the MERGED
    /// item vector, so its report names prelude and imported declarations
    /// beside the file's own. `std/iterator.bv` is prelude-injected into every
    /// native unit, so its 25 generic declarations appear in ~80 reports and a
    /// corpus total read as 80x more unmodelled surface than exists.
    ///
    /// The prover cannot recover the split itself: `item_origins` is indexed
    /// against this resolver's OUTPUT, and `compile.rs` mutates the item vector
    /// five times afterwards (inline stage blocks, comptime evaluation, the
    /// Resolved stage, comptime refs, composite expansion). Names survive those
    /// passes, so the split is done by name.
    pub fn imported_decl_names(&self) -> std::collections::HashSet<String> {
        // One flat pass over every loaded module's items; the naming rule lives
        // in `briev_verify::verify::report_name` so the split cannot drift from
        // the names the report prints.
        self.loaded_modules
            .values()
            .flat_map(|(items, _, _, _)| items)
            .filter_map(|item| briev_verify::verify::report_name(item))
            .map(str::to_string)
            .collect()
    }
}

/// The Custom/Applied type names referenced by an item's slots/fields.
/// 2026-08-01 (D3): used by the named-import dependency closure — `List`
/// references `ListBuffer<T>` in its slots, which must be imported too.
fn referenced_type_names(item: &TopLevel) -> Vec<String> {
    crate::import_names::referenced_type_names(item)
}

/// 2026-08-16 (Phase 3c): the NAMED functions/txns a kept item CALLS in its
/// body. A named import (`import { iter_map } from "std/iterator.bv"`) must
/// also bring `iter_map_loop` (the helper txn iter_map's body calls) — the
/// existing closure only pulled referenced TYPE names, so a generic adapter
/// body referencing its `_loop` sibling resolved to the raw-type fallback
/// (the call's return became Int, and the body failed to typecheck:
/// "expected Bool for term value ... found Int").
/// A module's `let`/`const` state that a kept defn READS (or writes). The
/// import filter keeps only the named symbols plus referenced functions/types;
/// without this, an `out defn` that touches the module's own top-level `let`
/// state loses that state at splice and its body fails to typecheck
/// ("undefined variable"). Mirrors `referenced_function_names` but walks
/// identifier reads (`Expr::Identifier`) instead of calls. An Assign LHS is a
/// write to state whose type is already declared by the `let`, so pulling it
/// in is harmless.
fn referenced_state_names(item: &TopLevel) -> Vec<String> {
    // 2026-10-18 (fixture campaign): rewritten on the one exhaustive AST
    // visitor (ast::visit, Rule 17) — same drift the function-name walker
    // had: no `Statement::Match` arms, no obj/type member bodies.
    let mut out = Vec::new();
    crate::ast::visit::walk_toplevel(item, &mut |e| {
        out.extend(e.collect_vars());
    });
    out
}

fn referenced_function_names(item: &TopLevel) -> Vec<String> {
    // 2026-10-18 (fixture campaign): rewritten on the one exhaustive AST
    // visitor (ast::visit, Rule 17). The hand-rolled predecessor missed
    // `Statement::Match` arms entirely (a call inside a match arm was
    // dropped from the transitive import closure; at splice re-typecheck
    // the unresolved name fell back to the raw-Int fallback and the arm
    // unification failed: "expected Int, found Result<…>") and never
    // descended into obj/type member bodies (`GrowBuf.put_u8` →
    // same-module `grow_to_fit`; every cross-module importer failed).
    // `walk_toplevel` covers both (members + all statement forms) and
    // cannot rot silently — its matches are exhaustive over the AST.
    let mut out = Vec::new();
    crate::ast::visit::walk_toplevel(item, &mut |e| {
        // 2026-12-02 (#203): a method call `b.add(1)` is an Expr::MethodCall,
        // not an Expr::Call — the member name (`add`) must join the transitive
        // import closure or a selective import drops the defn and the re-
        // typecheck sees `type 'B' has no member 'add'`.
        match e {
            Expr::Call(name, _, _) => out.push(name.clone()),
            Expr::MethodCall(_, name, _, _) => out.push(name.clone()),
            _ => {}
        }
    });
    out
}

/// Return the first existing path, recording every earlier candidate as
/// absent so a newly created higher-priority file invalidates native reuse.
fn first_existing_candidate(
    candidates: impl IntoIterator<Item = PathBuf>,
    missing: &mut Vec<PathBuf>,
) -> Option<PathBuf> {
    for candidate in candidates {
        if candidate.exists() {
            return Some(candidate);
        }
        missing.push(candidate);
    }
    None
}

fn bad_import_candidates(
    search_paths: &[PathBuf],
    source_dir: &Path,
    import_path: &str,
    stdlib_root: Option<PathBuf>,
) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = search_paths
        .iter()
        .map(|path| source_dir.join(path).join(import_path))
        .chain(std::iter::once(source_dir.join(import_path)))
        .chain(
            std::env::current_dir()
                .ok()
                .into_iter()
                .map(|cwd| cwd.join(import_path)),
        )
        .collect();
    if let Some(root) = stdlib_root {
        // `.bad` stdlib lives at <repo>/std/bad/ — the repo root is one
        // level up from the .bv stdlib root (`lib/`). Also try `lib/bad/`.
        if let Some(repo) = root.parent() {
            candidates.push(repo.join(import_path));
        }
        let rel = import_path.strip_prefix("std").unwrap_or(import_path);
        candidates.push(root.join("bad").join(rel));
    }
    candidates
}

impl ImportResolver {
    pub fn new() -> Self {
        ImportResolver {
            canonical_modules: HashMap::new(),
            loaded_modules: HashMap::new(),
            search_paths: vec![
                PathBuf::from("lib"),
                PathBuf::from("imports"),
                PathBuf::from("."),
            ],
            root_path: PathBuf::from("."),
            stdlib_path: None,
            board_name: None,
            in_progress: HashSet::new(),
            registry: HashMap::new(),
            parses: None,
            policies: None,
            policy_graph: Default::default(),
            policy_ids: HashMap::new(),
            policy_parent: None,
            resolved_paths: Vec::new(),
            input_files: Vec::new(),
            missing_candidates: Vec::new(),
            bad_imports: Vec::new(),
            modules: Vec::new(),
            item_origins: Vec::new(),
            plugin_factory: None,
            compile_abv: None,
            accelerated_module: None,
        }
    }

    /// Set the board name for `import "target"` resolution.
    pub fn with_board(mut self, board: &str) -> Self {
        self.board_name = Some(board.to_string());
        self
    }

    /// Set the stdlib root path for import# resolution
    pub fn with_stdlib_path(mut self, path: Option<PathBuf>) -> Self {
        self.stdlib_path = path;
        self
    }

    pub fn add_search_path(&mut self, path: PathBuf) {
        self.search_paths.push(path);
    }

    /// 2026-07-16: P3 — Resolve a path relative to the stdlib root.
    /// Searches the same paths as resolve_stdlib_root().
    pub fn resolve_stdlib_relative_path(&self, relative: &str) -> Option<PathBuf> {
        self.resolve_stdlib_root()
            .map(|root| root.join(relative))
            .filter(|p| p.exists())
    }

    fn record_board_file(&mut self, path: PathBuf) -> bool {
        if path.exists() {
            self.input_files.push(path);
            return true;
        }
        self.missing_candidates.push(path);
        false
    }

    fn record_optional_board_file(&mut self, path: PathBuf) {
        let _ = self.record_board_file(path);
    }

    fn merge_board_schema(
        &mut self,
        doc: &mut crate::dbriev::v2::DbrievDocument,
        board_path: &Path,
    ) {
        let schemas_path = board_path.with_file_name("map.dbv");
        if !self.record_board_file(schemas_path.clone()) {
            return;
        }
        let Ok(schema_content) = std::fs::read_to_string(&schemas_path) else {
            return;
        };
        let Ok(schema_doc) = crate::dbriev::v2::parse_document(&schema_content) else {
            return;
        };
        doc.schemas.extend(schema_doc.schemas);
        // map.dbv is merged inline — drop it from doc.imports so the bridge
        // does not re-emit it as a literal import.
        doc.imports.retain(|i| i != "map.dbv");
    }

    fn merge_board_registers(
        &mut self,
        doc: &mut crate::dbriev::v2::DbrievDocument,
        board_path: &Path,
    ) {
        let registers_path = board_path.with_file_name("registers.dbvl");
        if !self.record_board_file(registers_path.clone()) {
            return;
        }
        let Ok(reg_content) = std::fs::read_to_string(&registers_path) else {
            return;
        };
        let Ok(reg_doc) = crate::dbriev::v2::parse_document(&reg_content) else {
            return;
        };
        doc.data_groups.extend(reg_doc.data_groups);
    }

    fn load_schema_import(
        &mut self,
        doc: &mut crate::dbriev::v2::DbrievDocument,
        import_path: &str,
    ) -> bool {
        let candidates: Vec<PathBuf> = self
            .search_paths
            .iter()
            .map(|path| path.join(import_path))
            .chain(std::iter::once(PathBuf::from(import_path)))
            .collect();
        let Some(path) = first_existing_candidate(candidates, &mut self.missing_candidates) else {
            return false;
        };
        self.input_files.push(path.clone());
        let Ok(schema_content) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Ok(schema_doc) = crate::dbriev::v2::parse_document(&schema_content) else {
            return false;
        };
        doc.schemas.extend(schema_doc.schemas);
        true
    }

    /// Resolve the stdlib root path, trying multiple sources in order:
    /// 1. Explicitly configured path (from --stdlib-path)
    /// 2. BRIEV_STDLIB_PATH env var
    /// 3. BRIEV_HOME, then the executable-relative install, archive or development tree
    /// 4. root_path/lib/ (project-local)
    pub fn resolve_stdlib_root(&self) -> Option<PathBuf> {
        // 1. Explicitly configured
        if let Some(ref path) = self.stdlib_path {
            if path.exists() {
                return Some(path.clone());
            }
        }

        // 2. Environment variable
        if let Ok(env_path) = std::env::var("BRIEV_STDLIB_PATH") {
            let p = PathBuf::from(env_path);
            if p.exists() {
                return Some(p);
            }
        }

        // 2b. `BRIEV_HOME` — the documented install/source root (2026-11-17).
        // Same rung `glue::abi::abi_dir` already honours. Without it a build
        // whose SOURCE sits outside the project tree (a tempdir in a test, a
        // file in /tmp, a generated corpus) could not find `lib/std` even
        // though `BRIEV_HOME` named it: the ladder fell through to the
        // executable's `../../lib` and the nearest-ancestor `Cargo.toml` walk,
        // neither of which exists for an installed compiler. That failure
        // silently broke five gate binaries, so the harness had to be run with
        // TMPDIR inside the repo to get a green gate.
        if let Ok(home) = std::env::var("BRIEV_HOME") {
            let lib = PathBuf::from(home).join("lib");
            if lib.join("std").is_dir() {
                return Some(lib);
            }
        }

        // 2026-11-02 archive and installed layouts share the resource locator.
        // In a shallow extraction, ../../lib may be the OS library directory.
        if let Some(root) = crate::executable_resource_root() {
            return Some(root.join("lib"));
        }

        // 3b. The INVOCATION's working directory (2026-11-17). A generated or
        // temporary source file is not part of a project, but the command that
        // compiles it is: `brievc build /tmp/x.bv` run from a project root must
        // find that root's `lib/std`. Without this rung the ladder fell through
        // to `self.root_path/lib` (the *source file's* directory) and failed —
        // which is why the reduction-harness predicates could not use a
        // tempdir fixture, and why the gate needed TMPDIR inside the repo.
        if let Ok(cwd) = std::env::current_dir() {
            let candidate = cwd.join("lib");
            if candidate.join("std").is_dir() {
                return Some(candidate);
            }
        }

        // 4. Project-local lib/
        let local = self.root_path.join("lib");
        if local.exists() {
            return Some(local);
        }

        None
    }

    fn parse_module(
        &mut self,
        specifier: &str,
        resolved_path: &Path,
        resolved_str: &str,
        parse_source: String,
    ) -> Result<Vec<TopLevel>, String> {
        let mut cache = self
            .parses
            .as_mut()
            .filter(|cache| cache.admits(resolved_path, &parse_source));
        if let Some(hit) = cache
            .as_mut()
            .and_then(|c| c.lookup(resolved_path, &parse_source))
        {
            return Ok(hit);
        }
        // 2026-08-06 → 2026-09-25 (Wave 1 C2): imports now lex through the
        // shared `lex_for_path` (formatted `.f` profiles layout-process,
        // real token spans for error messages) — same entry as the root
        // compile path, so an imported module parses EXACTLY like a root
        // file of its dialect.
        let tokens = crate::pipeline::lex_for_path(resolved_str, &parse_source)?;
        let mut parser = crate::parser::Parser::new(tokens, &parse_source);
        // 2026-12-30: the July parser compatibility fallback (warned
        // since August) published an empty module after a failed edit.
        // Only a successful parse can supply declarations to this revision.
        let program = parser.parse_program().map_err(|error| {
            format!(
                "Cannot parse import '{}' at '{}'. Correct the imported source and retry.\n{error}",
                specifier,
                resolved_path.display()
            )
        })?;

        if let Some(cache) = cache {
            cache.retain(resolved_path, parse_source, program.clone());
        }
        Ok(program)
    }

    /// Reuse unchanged plain Briev parses from the last successful root.
    /// Search, reads, preludes and resolution still run on every revision.
    pub fn with_parse_cache(mut self) -> Self {
        self.parses = Some(Box::default());
        self
    }

    /// Number of imported modules that skipped parsing on this revision.
    pub fn reused_modules(&self) -> usize {
        self.parses.as_ref().map_or(0, |cache| cache.hits)
    }

    /// Resolve every import in `items`, splicing resolved module items at
    /// the import sites. Public signature is unchanged since provenance
    /// landed (2026-09-25, Wave 1 C1): callers read the resolved origins
    /// afterwards from `self.item_origins` (parallel to the returned items).
    pub fn resolve_imports(
        &mut self,
        items: Vec<TopLevel>,
        file_path: &PathBuf,
    ) -> Result<Vec<TopLevel>, String> {
        // The resolver records dependencies for one compilation. A new
        // root must repeat lookup even if an earlier resolution failed.
        self.registry = load_module_registry();
        self.policy_graph = Default::default();
        self.policy_ids.clear();
        self.policy_parent = None;
        if let Some(cache) = &mut self.parses {
            cache.hits = 0;
            cache.bytes = 0;
        }
        self.loaded_modules.clear();
        self.canonical_modules.clear();
        self.in_progress.clear();
        self.modules.clear();
        self.item_origins.clear();
        self.resolved_paths.clear();
        self.missing_candidates.clear();
        self.bad_imports.clear();
        self.input_files.clear();
        self.accelerated_module = None;
        self.root_path = file_path.parent().unwrap_or(Path::new(".")).to_path_buf();
        let root_origins = vec![None; items.len()];
        let resolved = self.resolve_imports_inner(items, root_origins, file_path);
        if let Some(cache) = &mut self.parses {
            cache.previous = std::mem::take(&mut cache.current);
            if resolved.is_err() {
                cache.previous.clear();
            }
        }
        let (mut items, origins, _aliases) = resolved?;
        // #288: carry provenance past later passes that reorder declarations.
        // Silent zip truncation would also drop inherited policy checks.
        assert_origins_aligned(items.len(), origins.len(), "applying module provenance")?;
        for (item, origin) in items.iter_mut().zip(&origins) {
            if let (TopLevel::RenderBlock(render), Some(origin)) = (item, origin) {
                render.source_path = Some(self.modules[*origin as usize].source_path.clone());
            }
        }
        if self.policies.is_some() {
            std::mem::take(&mut self.policy_graph).apply(&mut items, &origins);
        }
        self.item_origins = origins;
        Ok(items)
    }

    /// The recursion core: identical to the old `resolve_imports`, except
    /// every mutation of `items` mirrors on `origins` at the SAME index
    /// (splice⇔splice) so the two vectors never desync —
    /// an origins/items desync would misattribute C4 collisions.
    /// `origins` enters aligned with `items` (root call: all `None`;
    /// module call from `resolve_import`: all `Some(module id)`).
    fn resolve_imports_inner(
        &mut self,
        items: Vec<TopLevel>,
        origins: Vec<Option<u32>>,
        file_path: &PathBuf,
    ) -> Result<(Vec<TopLevel>, Vec<Option<u32>>, PublicAliases), String> {
        let mut items = items;
        let mut origins = origins;
        let mut aliases = PublicAliases::new();
        let importer_origin = origins.first().copied().flatten();
        // Own declarations survive splicing. Only generated items sharing
        // this origin (for example target imports) can change their scope.
        let mut references = None;
        let empty = HashSet::new();

        let mut index = 0;

        while index < items.len() {
            let import = match &items[index] {
                TopLevel::Import(import) => Some((import.clone(), false)),
                // `export import` — the only re-export form (SPEC 7.3). The
                // resolved names become module-level (imports are inlined), so
                // importers of this module see them.
                TopLevel::Export(e) => match e.inner.as_ref() {
                    TopLevel::Import(import) => Some((import.clone(), true)),
                    _ => None,
                },
                _ => None,
            };
            let Some((import, _is_reexport)) = import else {
                index += 1;
                continue;
            };
            let importer_refs = if import.symbols.is_empty() {
                &empty
            } else {
                references.get_or_insert_with(|| {
                    importer_reference_names(&items, &origins, importer_origin)
                })
            };
            self.policy_parent = importer_origin;
            let (resolved, resolved_origins, resolved_aliases) =
                self.resolve_import(&import, file_path, importer_refs)?;
            if resolved_origins.contains(&importer_origin) {
                references = None;
            }
            self.merge_public_aliases(&mut aliases, resolved_aliases)?;
            // 2026-12-30: replace the import in one splice per vector so
            // the suffix moves at most once. Revisit this index even for
            // an empty expansion, or the next import would be skipped.
            items.splice(index..=index, resolved);
            origins.splice(index..=index, resolved_origins);
        }

        // 2026-12-18 (#307): a declaration imported publicly and also pulled
        // privately by another module has two spellings but one origin. Fold
        // them back to the public spelling before the collision/dedup gate so
        // a module's state cannot split into two copies.
        self.coalesce_private_with_public(&mut items, &mut origins, &aliases);

        // 2026-09-26 (Wave 1 C4): the pre-dedup collision gate — see
        // `check_cross_module_collisions`. Replaces `record_imported_names`,
        // which only saw pairs inside ONE splice pass.
        self.check_cross_module_collisions(&items, &origins)?;

        // 2026-06-13: Dedup items (2026-09-25: survivors keep their origins)
        let (items, origins) = dedup_items_with_origins(items, origins)?;
        Self::retain_surviving_aliases(&items, &origins, &mut aliases);
        Ok((items, origins, aliases))
    }

    /// Merge one import's alias provenance into the enclosing scope. Two
    /// different original declarations aliased onto the same local name in
    /// one scope are a genuine collision: allowing one to overwrite the other
    /// would silently change which declaration private rewriting refers to.
    fn merge_public_aliases(
        &self,
        into: &mut PublicAliases,
        from: PublicAliases,
    ) -> Result<(), String> {
        for ((origin, local), original) in from {
            let key = (origin, local.clone());
            if let Some(prior) = into.get(&key) {
                if *prior != original {
                    return Err(format!(
                        "import name '{}' conflicts: it aliases both '{}' and '{}' from {} — \
                         one shared root namespace cannot bind one name to two declarations. \
                         Fix: give one side a distinct local alias (`{{ Local: Exported }}`).",
                        local,
                        prior,
                        original,
                        Self::origin_side(&self.modules, Some(origin)),
                    ));
                }
            } else {
                into.insert(key, original);
            }
        }
        Ok(())
    }

    /// Drop provenance entries whose item did not survive dedup, so a stale
    /// alias cannot later relabel a different declaration.
    fn retain_surviving_aliases(
        items: &[TopLevel],
        origins: &[Option<u32>],
        aliases: &mut PublicAliases,
    ) {
        let live: HashSet<(u32, String)> = items
            .iter()
            .zip(origins)
            .filter_map(|(item, origin)| {
                let module_id = (*origin)?;
                Self::item_name(item).map(|name| (module_id, name.to_string()))
            })
            .collect();
        aliases.retain(|key, _| live.contains(key));
    }

    /// 2026-12-18 (#307): coalesce a private dependency with a public import of
    /// the same `(origin, original name)`. Deterministic private identity lets
    /// two importers share a dependency, but a direct public import has the
    /// simpler source name; keeping both would duplicate module state. The
    /// private name carries an unambiguous encoded original name, so this
    /// only merges exact same-origin identities, never unrelated identical
    /// bodies (two state lets initialized to zero must stay distinct).
    fn coalesce_private_with_public(
        &self,
        items: &mut Vec<TopLevel>,
        origins: &mut Vec<Option<u32>>,
        aliases: &PublicAliases,
    ) {
        let public = Self::public_origin_names(items, origins, aliases);
        if public.is_empty() {
            return;
        }
        let replacements = Self::private_coalesce_map(items, origins, &public);
        if replacements.is_empty() {
            return;
        }
        let old_items = std::mem::take(items);
        let old_origins = std::mem::take(origins);
        for (mut item, origin) in old_items.into_iter().zip(old_origins) {
            if Self::item_name(&item).map_or(false, |n| replacements.contains_key(n)) {
                continue;
            }
            rewrite_item_references(&mut item, &replacements);
            items.push(item);
            origins.push(origin);
        }
    }

    fn public_origin_names(
        items: &[TopLevel],
        origins: &[Option<u32>],
        aliases: &PublicAliases,
    ) -> HashMap<(u32, String), String> {
        let mut public = HashMap::new();
        for (item, origin) in items.iter().zip(origins.iter()) {
            let Some(module_id) = origin else {
                continue;
            };
            let Some(name) = Self::item_name(item) else {
                continue;
            };
            if !is_private_symbol(name) {
                let original = aliases
                    .get(&(*module_id, name.to_string()))
                    .cloned()
                    .unwrap_or_else(|| name.to_string());
                public.insert((*module_id, original), name.to_string());
            }
        }
        public
    }

    fn private_coalesce_map(
        items: &[TopLevel],
        origins: &[Option<u32>],
        public: &HashMap<(u32, String), String>,
    ) -> HashMap<String, String> {
        let mut replacements = HashMap::new();
        for (item, origin) in items.iter().zip(origins.iter()) {
            let Some(module_id) = origin else {
                continue;
            };
            let Some(name) = Self::item_name(item) else {
                continue;
            };
            let Some((private_origin, original)) = private_identity(name) else {
                continue;
            };
            if private_origin != *module_id {
                continue;
            }
            if let Some(public_name) = public.get(&(private_origin, original)) {
                if public_name.as_str() != name {
                    replacements.insert(name.to_string(), public_name.clone());
                }
            }
        }
        replacements
    }

    /// 2026-09-26 (Wave 1 C4, plan 2026-09-25-interop-wave1): BEFORE dedup,
    /// any two items sharing an unqualified-namespace key with DIFFERENT
    /// origins and DIFFERENT `{:?}` dumps is a hard error. This is the gate
    /// that makes SPEC 7.2's "import order never changes meaning" true:
    /// last-wins shadowing across module boundaries (root-vs-import and
    /// module-local-vs-import — the order-dependent winner) is retired.
    /// Escapes: same origin (diamond), identical dump (benign duplicate,
    /// e.g. `SYS_WRITE` in both fs.bv and net.bv), and `impl` (coherence,
    /// §17.2). Selective rename (`{ Local: Exported }`) moves one side to a
    /// different key. Replaces `record_imported_names` (retired 2026-09-26:
    /// this check sees every pair the record saw, keyed like the dedup it
    /// guards, plus the root pairs the record could not see). How to undo:
    /// delete this method + `collision_key` and restore the record maps/call
    /// from the C3 commit.
    fn check_cross_module_collisions(
        &self,
        items: &[TopLevel],
        origins: &[Option<u32>],
    ) -> Result<(), String> {
        assert_origins_aligned(items.len(), origins.len(), "checking collisions")?;
        // 2026-12-30: a merged alias table has one original per (origin, name).
        // Equal keys and origins therefore already imply equal original names.
        // Revisit this if aliases ever become declaration-specific. Defer the
        // exact dump comparison until two different origins share a key.
        let mut seen = HashMap::new();
        for (item, origin) in items.iter().zip(origins) {
            if matches!(item, TopLevel::Impl(_)) {
                continue;
            }
            let Some(key) = collision_key(item) else {
                continue;
            };
            if let Some(&(prior_origin, prior)) = seen.get(&key) {
                if prior_origin == *origin || format!("{prior:?}") == format!("{item:?}") {
                    continue;
                }
                return Err(format!(
                    "import name '{}' conflicts: provided by {} and also by {} — one \
                     shared root namespace means the winner would depend on import \
                     order. Fix: rename one side with a selective import \
                     (`{{ Local: Exported }}`) or make the two definitions identical.",
                    key.1,
                    Self::origin_side(&self.modules, prior_origin),
                    Self::origin_side(&self.modules, *origin),
                ));
            }
            seen.insert(key, (*origin, item));
        }
        Ok(())
    }

    /// C5 module controller surface: an explicit `export txn` is a controller
    /// annotation. A module may expose at most one exported controller for
    /// any private (non-exported) module state. Enforced at module-resolution
    /// time so the rule does not depend on a root `b-bind`.
    fn validate_exported_controller_surface(
        items: &[TopLevel],
        origins: &[Option<u32>],
        module_id: u32,
        specifier: &str,
    ) -> Result<(), String> {
        let mut exported_controllers: HashSet<String> = HashSet::new();
        let mut exported_state: HashSet<String> = HashSet::new();
        let mut private_state: HashSet<String> = HashSet::new();
        for (item, origin) in items.iter().zip(origins) {
            if *origin != Some(module_id) {
                continue;
            }
            match item {
                TopLevel::Export(export) => match export.inner.as_ref() {
                    TopLevel::Transaction(txn) => {
                        exported_controllers.insert(txn.name.clone());
                    }
                    TopLevel::Statement(stmt) => {
                        if let crate::ast::Statement::Let { name, .. } = stmt.as_ref() {
                            exported_state.insert(name.clone());
                        }
                    }
                    TopLevel::StateDecl(state) => {
                        exported_state.insert(state.name.clone());
                    }
                    _ => {}
                },
                TopLevel::Statement(stmt) => {
                    if let crate::ast::Statement::Let { name, .. } = stmt.as_ref() {
                        private_state.insert(name.clone());
                    }
                }
                TopLevel::StateDecl(state) => {
                    private_state.insert(state.name.clone());
                }
                _ => {}
            }
        }
        private_state.retain(|state| !exported_state.contains(state));
        if exported_controllers.len() < 2 {
            return Ok(());
        }
        let graph =
            crate::analysis::transition_graph::ReactorTransitionGraph::build(items, &None, &[]);
        let mut controllers_by_state: std::collections::BTreeMap<
            String,
            std::collections::BTreeSet<String>,
        > = std::collections::BTreeMap::new();
        for node in &graph.nodes {
            if !exported_controllers.contains(&node.name) {
                continue;
            }
            for state in &node.write_set {
                if private_state.contains(state) {
                    controllers_by_state
                        .entry(state.clone())
                        .or_default()
                        .insert(node.name.clone());
                }
            }
        }
        let conflicts: Vec<_> = controllers_by_state
            .into_iter()
            .filter(|(_, controllers)| controllers.len() > 1)
            .collect();
        if conflicts.is_empty() {
            return Ok(());
        }
        let detail = conflicts
            .iter()
            .map(|(state, controllers)| {
                format!(
                    "'{}' ({})",
                    state,
                    controllers.iter().cloned().collect::<Vec<_>>().join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        Err(format!(
            "module '{}' exports multiple controller transactions for private state {} — \
             export at most one controller transaction per private state, or export the \
             state as an explicit shared cell",
            specifier, detail
        ))
    }

    /// The message-side name for an origin: `None` = the main file.
    fn origin_side(modules: &[ModuleRecord], origin: Option<u32>) -> String {
        match origin {
            None => "the main file".to_string(),
            Some(id) => modules
                .get(id as usize)
                .map(|m| format!("'{}'", m.specifier))
                .unwrap_or_else(|| "an unknown module".to_string()),
        }
    }

    /// 2026-09-25 (interop Wave 1 C1): register a loaded file-backed module
    /// and return its id. Called once per ACTUAL load — cache hits reuse the
    /// cached origins, so a diamond import shares one record. Returns the
    /// index of the pushed record.
    fn push_module(&mut self, specifier: &str, source_path: &Path) -> u32 {
        let kind = classify(source_path);
        self.modules.push(ModuleRecord {
            specifier: specifier.to_string(),
            source_path: source_path.to_path_buf(),
            kind,
        });
        (self.modules.len() - 1) as u32
    }

    /// 2026-09-25 (Wave 1 C2): the three candidate rounds for ONE extension:
    /// (1) each search path (`lib/`, `imports/`, `.`) under `source_dir`,
    /// (2) `lib/` under the ancestor holding the nearest `Cargo.toml` —
    /// std/*, glue/*, and any lib/ module findable from anywhere; the walk-up
    /// stops at the first Cargo.toml (the compiler repo or a user project
    /// root), (3) `source_dir` directly. Extracted from `resolve_import` so
    /// implicit `.bv`/`.ebv` search and explicit-extension imports share one
    /// resolution order (Rule 17).
    fn search_module_file(
        &mut self,
        source_dir: &Path,
        module_path: &str,
        ext: &str,
    ) -> Option<PathBuf> {
        for search_dir in &self.search_paths {
            let candidate = source_dir
                .join(search_dir)
                .join(format!("{}{}", module_path, ext));
            if candidate.exists() {
                return Some(candidate);
            }
            self.missing_candidates.push(candidate);
        }
        // 2026-10-06 (install story, folio): a literal `import "std/…"` must
        // resolve against the stdlib ROOT — the prelude injects exactly those
        // literal imports, and an installed compiler has no ancestor
        // Cargo.toml/lib to walk to. Project-local paths above still win.
        if let Some(std_root) = self.resolve_stdlib_root() {
            let candidate = std_root.join(format!("{}{}", module_path, ext));
            if candidate.exists() {
                return Some(candidate);
            }
            self.missing_candidates.push(candidate);
        }
        let mut current = source_dir.to_path_buf();
        while let Some(parent) = current.parent() {
            let cargo_manifest = parent.join("Cargo.toml");
            if cargo_manifest.exists() {
                self.input_files.push(cargo_manifest);
                let lib_candidate = parent.join("lib").join(format!("{}{}", module_path, ext));
                if lib_candidate.exists() {
                    return Some(lib_candidate);
                }
                self.missing_candidates.push(lib_candidate);
                break;
            }
            self.missing_candidates.push(cargo_manifest);
            current = parent.to_path_buf();
        }
        let direct = source_dir.join(format!("{}{}", module_path, ext));
        if direct.exists() {
            return Some(direct);
        }
        self.missing_candidates.push(direct);
        None
    }

    /// 2026-09-25 (Wave 1 C2): house-style not-found diagnostic — what was
    /// searched (truthful: exactly the extensions the search probes), why,
    /// and the concrete fix. If a DATA file sits at the same path it is
    /// called out: data dialects are not code imports — the explicit
    /// `x.dbv` specifier loads typed constants (learn-briev/11-triggers.md);
    /// an implicit specifier over a data file is this error case.
    fn not_found_diagnostic(
        &mut self,
        specifier: &str,
        module_path: &str,
        explicit_ext: Option<&str>,
        source_dir: &Path,
    ) -> String {
        let exts = match explicit_ext {
            Some(ext) => ext.to_string(),
            None => ".{bv,ebv}".to_string(),
        };
        let dir = source_dir.display();
        let mut msg = format!(
            "Cannot find module '{specifier}'. Searched: {dir}/lib/{mp}{exts}, \
             {dir}/imports/{mp}{exts}, {dir}/{mp}{exts}, and lib/ under the \
             nearest project root.",
            specifier = specifier,
            mp = module_path,
            exts = exts,
            dir = dir,
        );
        if let Some(data_path) = ["dbv", "dbvl"].iter().find_map(|extension| {
            self.search_module_file(source_dir, module_path, &format!(".{}", extension))
        }) {
            msg.push_str(&format!(
                " A data file exists at '{}' — data dialects are not code \
                 imports: load its constants with `import {{ name }} from \
                 \"{}\"`, or check it with `brievc check`.",
                data_path.display(),
                specifier,
            ));
        }
        msg.push_str(&format!(
            " Fix: create {mp}.bv (or {mp}.ebv) in a searched directory, correct \
             the import path, or — for a file in another dialect — import it with \
             its explicit extension (`import \"./{mp}.<ext>\"`).",
            mp = module_path,
        ));
        msg
    }

    /// Resolve `import "target"` — loads the board D-briev description and emits typed constants.
    fn resolve_target_import(&mut self) -> Result<Vec<TopLevel>, String> {
        let board = self
            .board_name
            .clone()
            .unwrap_or_else(|| "stm32f407".to_string());

        // 2026-09-06 (ISR plan): activate the board UNCONDITIONALLY — the
        // address map (addresses.dbvl) and the named ISR vector table
        // (interrupts.dbvl) load through address_resolver's own search
        // (lib/boards/<board>/), independent of whether the D-briev device
        // description below resolves. Board activation must never depend on
        // the description being present.
        crate::address_resolver::set_active_board(&board);

        // 2026-08-03 (Phase 2): the board map is now a directory:
        //   lib/boards/<board>/map.dbv          — schemas only
        //   lib/boards/<board>/addresses.dbvl   — flat KEY: addr; size; table
        //   lib/boards/<board>/registers.dbvl   — flat register detail
        // The old single-file `boards/<board>.dbvl` is obsolete. Look for the
        // addresses table first; fall back to the legacy single file.
        let addresses_path = first_existing_candidate(
            self.search_paths
                .iter()
                .map(|p| p.join("boards").join(&board).join("addresses.dbvl"))
                .chain(std::iter::once(
                    PathBuf::from(&board).join("addresses.dbvl"),
                )),
            &mut self.missing_candidates,
        );

        let mut doc = if let Some(path) = addresses_path {
            self.input_files.push(path.clone());
            // Activate the board map so address_resolver agrees with this table.
            crate::address_resolver::set_active_board(&board);

            let content = std::fs::read_to_string(&path)
                .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
            let mut doc = crate::dbriev::v2::parse_document(&content)
                .map_err(|e| format!("Failed to parse '{}': {}", path.display(), e))?;

            // Merge the schema carrier (map.dbv) and register detail table.
            self.merge_board_schema(&mut doc, &path);
            self.merge_board_registers(&mut doc, &path);
            self.record_optional_board_file(path.with_file_name("interrupts.dbvl"));
            doc
        } else {
            // Legacy single-file board (pre-2026-08-03). Kept as a fallback
            // for out-of-tree board packs that still ship the old layout.
            let file_name = format!("{}.dbvl", &board);
            let file_path = first_existing_candidate(
                self.search_paths
                    .iter()
                    .map(|p| p.join("boards").join(&file_name))
                    .chain(std::iter::once(PathBuf::from(&file_name))),
                &mut self.missing_candidates,
            );
            let path = match file_path {
                Some(p) => p,
                None => {
                    return Err(format!(
                        "Board file 'lib/boards/{}.dbvl' or 'lib/boards/{}/addresses.dbvl' not found. \
                     Use --board <name> or create a board directory.",
                        board, board
                    ));
                }
            };
            self.input_files.push(path.clone());
            let content = std::fs::read_to_string(&path)
                .map_err(|e| format!("Failed to read '{}': {}", path.display(), e))?;
            crate::dbriev::v2::parse_document(&content)
                .map_err(|e| format!("Failed to parse '{}': {}", path.display(), e))?
        };

        // Resolve schema imports (schema <path>; directives)
        let mut resolved_imports = Vec::new();
        let schema_imports = doc.imports.clone();
        for import_path in &schema_imports {
            if self.load_schema_import(&mut doc, import_path) {
                resolved_imports.push(import_path.clone());
            }
        }
        doc.imports.retain(|i| !resolved_imports.contains(i));

        let items = crate::dbriev::bridge::document_to_program(&doc, &board);

        Ok(items)
    }

    fn canonical_policy_edge(&mut self, identity: &Path) {
        if self.policies.is_some()
            && let Some(key) = self.canonical_modules.get(identity).cloned()
        {
            self.policy_edge(&key);
        }
    }

    fn parse_import_unit(
        &mut self,
        key: &ModuleKey,
        id: u32,
        path: &Path,
        source: String,
    ) -> Result<Vec<TopLevel>, String> {
        let display = path.to_string_lossy();
        let Some(registry) = &self.policies else {
            return self.parse_module(&key.specifier, path, &display, source);
        };
        let tokens = crate::pipeline::lex_for_path(&display, &source)?;
        let mut parser = crate::parser::Parser::new(tokens, &source);
        let (program, strict) = registry
            .parse_unit(&mut parser)
            .map_err(|error| format!("{display}: {error}"))?;
        if strict {
            self.policy_graph.strict.insert(id);
        }
        self.policy_ids.insert(key.clone(), id);
        self.policy_edge(key);
        Ok(program)
    }

    fn policy_edge(&mut self, key: &ModuleKey) {
        if self.policies.is_none() {
            return;
        }
        if let (Some(parent), Some(&id)) = (self.policy_parent, self.policy_ids.get(key)) {
            self.policy_graph
                .edges
                .entry(parent)
                .or_default()
                .insert(id);
        }
    }

    fn resolve_import(
        &mut self,
        import: &Import,
        source_file: &PathBuf,
        importer_refs: &HashSet<String>,
    ) -> Result<(Vec<TopLevel>, Vec<Option<u32>>, PublicAliases), String> {
        // Skip empty module paths
        if import.path().is_empty() {
            return Ok((vec![], vec![], PublicAliases::new()));
        }

        // Handle Registry imports — look up name in registry dir first,
        // then fall back to the TOML module registry config.
        // 2026-07-15: Phase 7i
        // 2026-07-26: Check ~/.briev/registry/ before TOML registry.
        if let ImportKind::Registry(name) = &import.kind {
            // 2026-07-26: Check registry directory first (user-installed modules
            // take priority over baked config/module-registry.toml entries).
            if let Some(reg_path) = crate::registry::find_registry_entry(name) {
                // 2026-08-09 (Phase 11, Slice 2): record the registry name →
                // canonical path (SPEC §7.1 determinism record).
                self.resolved_paths.push((
                    import.path().to_string(),
                    reg_path.to_string_lossy().to_string(),
                ));
                let literal_import = Import::literal(
                    reg_path.to_string_lossy().to_string(),
                    import.symbols.clone(),
                );
                return self.resolve_import(&literal_import, source_file, importer_refs);
            }
            let resolved_path = self.registry.get(name.as_str());
            let actual_path = match resolved_path {
                Some(p) => p.clone(),
                None => {
                    // Name not found in registry — fall back to using the name
                    // as a literal path (same as import "name").
                    name.clone()
                }
            };
            self.resolved_paths
                .push((import.path().to_string(), actual_path.clone()));
            let literal_import = Import::literal(actual_path, import.symbols.clone());
            return self.resolve_import(&literal_import, source_file, importer_refs);
        }

        // Handle `import "target"` — board-level device description
        if import.path() == "target" {
            // Generated items (assembled from board DBriev tables) — not a
            // single source file, so they carry no module origin (Wave 1 C1).
            let items = self.resolve_target_import()?;
            let n = items.len();
            return Ok((items, vec![None; n], PublicAliases::new()));
        }

        // 2026-08-22 (spec-conformance plan Phase 1a): glob imports are
        // invalid (SPEC §7.2). Removed the directory-glob expansion that used
        // to live here (`resolve_glob`); a `*`/`**` path is now an error.
        // Undo: restore resolve_glob + its call site + the non-recursive test.
        if import.path().contains('*') {
            return Err(format!(
                "glob import '{}' is invalid — import each file explicitly (SPEC §7.2)",
                import.path()
            ));
        }

        let cache_key = ModuleKey::new(import, source_file);
        self.policy_edge(&cache_key);
        if let Some((cached, sed_names, cached_origins, cached_aliases)) =
            self.loaded_modules.get(&cache_key)
        {
            if cache_key.binding.is_some() {
                return Ok((
                    cached.clone(),
                    cached_origins.clone(),
                    cached_aliases.clone(),
                ));
            }
            return self.filter_items_with_origins(
                cached,
                cached_origins,
                sed_names,
                &import.symbols,
                importer_refs,
                cached_aliases,
            );
        }

        // Check for CSS import (loader extracted 2026-09-25, C1: flat
        // control flow — the exists/load/cache/record body lives in the
        // helper; `None` means "not an existing file, fall through").
        if import.path().ends_with(".css") {
            if let Some((items, origins)) = self.load_css_import(import, source_file)? {
                return Ok((items, origins, PublicAliases::new()));
            }
        }

        // Check for SVG import (same extraction as CSS above).
        if import.path().ends_with(".svg") {
            if let Some((items, origins)) = self.load_svg_import(import, source_file)? {
                return Ok((items, origins, PublicAliases::new()));
            }
        }

        // Check for DBriev import (.dbv, .dbvl)
        if import.path().ends_with(".dbv") || import.path().ends_with(".dbvl") {
            let dbriev_src_dir = source_file
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));

            let dbriev_path = first_existing_candidate(
                self.search_paths
                    .iter()
                    .map(|p| dbriev_src_dir.join(p).join(&import.path()))
                    .chain(std::iter::once(dbriev_src_dir.join(&import.path()))),
                &mut self.missing_candidates,
            )
            .ok_or_else(|| {
                format!(
                    "DBriev file not found: {} (searched in lib/, imports/, ./ and source dir)",
                    import.path()
                )
            })?;

            let content = std::fs::read_to_string(&dbriev_path).map_err(|e| {
                format!(
                    "Failed to read DBriev file '{}': {}",
                    dbriev_path.display(),
                    e
                )
            })?;

            let is_dbvl = import.path().ends_with(".dbvl");

            // For .dbvl files, use offset-tracking parser for lazy loading
            let doc = if is_dbvl {
                dbriev_v2::parse_document_track_offsets(&content)
            } else {
                dbriev_v2::parse_document(&content)
            }
            .map_err(|e| {
                format!(
                    "Failed to parse DBriev file '{}': {}",
                    dbriev_path.display(),
                    e
                )
            })?;

            // Determine the constant name from import symbols
            let constant_name = import
                .symbols
                .first()
                .map(|(local, _)| local.clone())
                .unwrap_or_else(|| {
                    dbriev_path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| "data".to_string())
                });

            let mut dbriev_items =
                crate::dbriev::bridge::document_to_program_flags(&doc, &constant_name, is_dbvl);

            let program_for_cache = dbriev_items.clone();

            let m_id = self.push_module(import.path(), &dbriev_path);
            let origins = vec![Some(m_id); dbriev_items.len()];
            self.loaded_modules.insert(
                cache_key,
                (
                    program_for_cache,
                    vec![],
                    origins.clone(),
                    PublicAliases::new(),
                ),
            );

            return Ok((dbriev_items, origins, PublicAliases::new()));
        }

        // 2026-09-22 (per-arch stdlib boot entries): `import "*.bad"` —
        // a .bad source is NOT Briev; record its resolved path and hand it
        // to the bad backend. Returns no Briev items (the bootstrap body
        // references the imported named raw blocks by symbol).
        if import.path().ends_with(".bad") {
            let bad_src_dir = source_file
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            // `import "std/bad/arch.bad"`: the stdlib root is `lib/`, so
            // strip the leading `std/` and join — `std/bad/x.bad` →
            // `lib/bad/x.bad`. The `.bv` stdlib lives at `lib/std/`; the
            // `.bad` stdlib at `std/bad/` is the repo-root sibling of the
            // stdlib root's parent. Search local paths AND the stdlib root.
            let bad_candidates = bad_import_candidates(
                &self.search_paths,
                &bad_src_dir,
                import.path(),
                self.resolve_stdlib_root(),
            );
            let bad_path = match first_existing_candidate(
                bad_candidates,
                &mut self.missing_candidates,
            ) {
                Some(path) => path,
                None => {
                    return Err(format!(
                        "bad file not found: {} (searched in lib/, imports/, ./ and source dir)",
                        import.path()
                    ));
                }
            };
            self.resolved_paths.push((
                import.path().to_string(),
                bad_path.to_string_lossy().to_string(),
            ));
            if !self.bad_imports.contains(&bad_path) {
                self.bad_imports.push(bad_path);
            }
            self.loaded_modules
                .insert(cache_key, (vec![], vec![], vec![], PublicAliases::new()));
            return Ok((vec![], vec![], PublicAliases::new()));
        }

        // Default: code-dialect module search (2026-09-25, interop Wave 1 C2).
        // An explicit known code extension (`.bv`, `.ebv`, `.rbv`, `.abv`,
        // `.sbv`) searches ONLY that extension; extension-less specifiers
        // search `.bv` then `.ebv` — the diagnostic's `{bv,ebv}` promise is
        // now true, and an electronics module becomes importable from `.bv`
        // (the real `.ebv` import candidate, item 3). `.abv`/`.sbv` are NOT
        // implicit candidates; their waves add them. Data (`.dbv`/`.dbvl`),
        // asset (`.css`/`.svg`), and `.bad` imports are handled by their own
        // arms above and never reach this search.
        let (raw_base, explicit_ext) = split_known_code_ext(import.path());
        let module_path = code_module_path(raw_base);
        // TypeScript-style import resolution:
        //   "./foo" or "../foo" → relative to importing file
        //   "foo/bar"           → relative to project root
        let is_relative = relative_code_path(import.path());
        let source_dir = if is_relative {
            source_file
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            self.root_path.clone()
        };

        let found_path = match explicit_ext {
            Some(ext) => self.search_module_file(&source_dir, &module_path, ext),
            None => ["bv", "ebv"].iter().find_map(|extension| {
                self.search_module_file(&source_dir, &module_path, &format!(".{}", extension))
            }),
        };

        let resolved_path = found_path.ok_or_else(|| {
            self.not_found_diagnostic(import.path(), &module_path, explicit_ext, &source_dir)
        })?;

        // 2026-08-09 (Phase 11, Slice 2): record the deterministic resolution
        // (specifier → canonical path) for reproducibility/diagnostics (SPEC
        // §7.1). The specifier is the ORIGINAL import path; a registry import
        // lands here after its literal re-entry, so the record uses the
        // import's current path (already rewritten to the resolved literal).
        self.resolved_paths.push((
            import.path().to_string(),
            resolved_path.to_string_lossy().to_string(),
        ));

        if classify(&resolved_path) == Some(SourceKind::Accelerator) {
            return self.resolve_accelerated_import(import, &resolved_path);
        }

        // 2026-12-18 (#307): the same physical module imported under two
        // specifier spellings (`std/x` and `std/x.bv`, or a relative spelling
        // and its canonical form) must have one origin identity. Reuse the
        // already-loaded module cache so its declarations remain identical
        // and a shared module state cannot split into two copies. The exact
        // specifier cache above remains the fast path; this catches aliases
        // after resolution has identified the file.
        let identity = resolved_path
            .canonicalize()
            .map_err(|error| format!("Cannot resolve {}: {error}", resolved_path.display()))?;
        self.canonical_policy_edge(&identity);
        if let Some((cached, sed_names, origins, aliases)) = self
            .canonical_modules
            .get(&identity)
            .and_then(|key| self.loaded_modules.get(key))
        {
            return self.filter_items_with_origins(
                cached,
                origins,
                sed_names,
                &import.symbols,
                importer_refs,
                aliases,
            );
        }

        // Aliases of an active file must also trigger cycle detection.
        if !self.in_progress.insert(identity.clone()) {
            return Err(format!(
                "Circular import detected: '{}' is already being resolved \
                 (direct or transitive self-import).",
                import.path()
            ));
        }

        let source = std::fs::read_to_string(&resolved_path)
            .map_err(|e| format!("Failed to read '{}': {}", resolved_path.display(), e))?;

        // Wave 1 C1: this module's id — EVERY item parsed below belongs to
        // it (including items its own nested imports splice in: their
        // inner origins are already `Some(id)` and pass through untouched).
        let m_id = self.push_module(import.path(), &resolved_path);

        // 2026-09-25 (Wave 1 C2): per-dialect source preparation after
        // `classify(&resolved_path)`. `.rbv` extracts its Briev remainder
        // (markup/style/view stay with the view pipeline; a logic-only
        // `.rbv` passes through unchanged). Briev and Electronics share the
        // parser — electronics syntax is lexer/AST-level on main. `.abv`/
        // `.sbv` (explicit extensions only) parse as Briev until their waves
        // land per-kind semantics; the shared parser accepts their
        // declarations today. Data kinds cannot reach here: the `.dbv`/
        // `.dbvl` arm above owns them (explicit data specifiers load typed
        // constants; implicit ones are the diagnostic-enrichment case).
        let resolved_str = resolved_path.to_string_lossy();
        let parse_source = match classify(&resolved_path) {
            Some(SourceKind::Rendered) => {
                crate::pipeline::preprocess_source_for_path(&resolved_str, &source)?.briev_source
            }
            _ => source,
        };

        let mut imported_program =
            self.parse_import_unit(&cache_key, m_id, &resolved_path, parse_source)?;
        self.run_module_prelude(import.path(), &resolved_str, &mut imported_program)?;
        // 2026-09-27 (interop Wave 2 C1 — the graft pattern, bridge design
        // record §"The graft pattern"): a `.sbv` module grafts its
        // file-scope declarations LIKE ANY MODULE (resolved below through
        // the ordinary path — fields as shared program state, types/defns
        // as declarations, its prelude-inserted std/electronics import
        // splicing transitively) PLUS the synthesized component typedef:
        // pins ≡ fields, identity not a bridge. Projection reads THIS
        // file's parsed items only — never the transitive splice — so it
        // runs on `imported_program` before the move. `classify` is
        // Silicon iff the extension is `.sbv` (explicit only — the
        // extension-less search never picks it, Wave 1 C2). The component
        // leads the graft (the board-facing surface), C4-gated with
        // everything else.
        // How to undo: drop this block with `project_sbv_component`.
        let sbv_component = if classify(&resolved_path) == Some(SourceKind::Silicon) {
            Some(project_sbv_component(import, &imported_program))
        } else {
            None
        };
        let module_len = imported_program.len();
        let (mut resolved, mut resolved_origins, mut resolved_aliases) = self
            .resolve_imports_inner(
                imported_program,
                vec![Some(m_id); module_len],
                &resolved_path,
            )?;
        if let Some(component) = sbv_component {
            let n = component.len();
            resolved.splice(0..0, component);
            resolved_origins.splice(0..0, vec![Some(m_id); n]);
        }
        Self::validate_exported_controller_surface(
            &resolved,
            &resolved_origins,
            m_id,
            import.path(),
        )?;

        // 2026-10-12 (daily-driver quick wins): a module's `export defn`/
        // `export let` items — the export marker publishes the item as the
        // module's public surface, but the IMPORTER wants the item, not the
        // wrapper. `export import` is the only re-export form (SPEC 7.3) and
        // keeps its wrapper (the re-export path matches on it); every other
        // Export inner unwraps 1:1 so origins stay aligned. Without this,
        // item_name() (no Export arm) dropped the wrapper from the filter's
        // keep-set and every exported defn vanished for importers — os/fs.bv
        // file_exists/read_file fell to the unknown-name Int fallback.
        let mut resolved = resolved;
        resolved = resolved
            .into_iter()
            .map(|item| match item {
                TopLevel::Export(e) => match e.inner.as_ref() {
                    TopLevel::Import(_) => TopLevel::Export(e),
                    _ => *e.inner,
                },
                other => other,
            })
            .collect();

        // Cache the fully resolved program (origins and alias provenance
        // ride along — a cache hit must attribute items to the SAME module
        // id and keep the same public alias mapping: diamond test).
        self.in_progress.remove(&identity);
        self.canonical_modules.insert(identity, cache_key.clone());
        // 2026-12-30: filtering borrows the complete module and returns
        // owned items. Move the originals into the cache once that borrow
        // ends. Keep the unfiltered module even on a projection error.
        let projection = self.filter_items_with_origins(
            &resolved,
            &resolved_origins,
            &[],
            &import.symbols,
            importer_refs,
            &resolved_aliases,
        );
        self.loaded_modules.insert(
            cache_key,
            (resolved, vec![], resolved_origins, resolved_aliases),
        );
        projection
    }

    fn resolve_accelerated_import(
        &mut self,
        import: &Import,
        path: &Path,
    ) -> Result<(Vec<TopLevel>, Vec<Option<u32>>, PublicAliases), String> {
        let Some(alias) = import
            .alias
            .as_deref()
            .filter(|_| import.symbols.is_empty())
        else {
            return Err(format!(
                "accelerated import '{}' requires a module alias; write `import gpu: \"{}\";`",
                import.path(),
                import.path()
            ));
        };
        let canonical = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some((prior, _)) = &self.accelerated_module {
            if *prior != canonical {
                return Err(format!(
                    "cannot import both '{}' and '{}'; a native program can link one accelerated module",
                    prior.display(),
                    path.display()
                ));
            }
        } else {
            let compile = self.compile_abv.as_ref().ok_or_else(|| {
                format!(
                    "accelerated import '{}' requires a native Briev compiler entry point",
                    import.path()
                )
            })?;
            self.accelerated_module = Some((canonical.clone(), compile(&canonical)?));
        }
        let (_, runner) = self
            .accelerated_module
            .as_ref()
            .ok_or("missing accelerated module")?;
        let items = crate::abv_import::project(path, alias, runner)?;
        let origin = self.push_module(import.path(), path);
        let origins = vec![Some(origin); items.len()];
        Ok((items, origins, PublicAliases::new()))
    }

    /// 2026-09-25 (Wave 1 C3): run a module's dialect prelude after parse
    /// and before nested resolution. The module's dialect plugins (scoped by
    /// `config/targets.dbvl` through the factory) run at Parsed on the freshly
    /// parsed program — same stage/order as a root file — so prelude-inserted
    /// `Import$` anchors resolve in the inner walk.
    /// std-skip: stdlib modules do NOT run it. `std/…` files are the prelude's
    /// CONTENT, not its consumer — the root prelude plus flat inlining already
    /// puts their names in scope — and running it would self-cycle: an std
    /// file's own prelude re-inserts the std bundle while its `std→std`
    /// imports are still in `in_progress`, which the cycle guard (2026-07-01)
    /// errors on. `std/electronics.bv` remains reachable from any `.ebv`
    /// module; it just parses plain. Fresh universe per module mirrors the
    /// root call sites, whose Parsed-stage universes are block-local and
    /// discarded — threading one through would diverge from that parity (C3
    /// plan deviation note).
    /// How to undo: drop this helper with the `plugin_factory` field and
    /// `pipeline::module_plugin_factory`.
    fn run_module_prelude(
        &self,
        specifier: &str,
        module_path: &str,
        program: &mut Vec<TopLevel>,
    ) -> Result<(), String> {
        if specifier.starts_with("std/") {
            return Ok(());
        }
        if let Some(ref factory) = self.plugin_factory {
            let mut pm = factory(module_path)?;
            pm.run_ast(
                StageKind::Parsed,
                program,
                &mut crate::type_universe::TypeUniverse::new(),
            )?;
        }
        Ok(())
    }

    /// 2026-09-25 (interop Wave 1 C1): `.css` asset import body, extracted
    /// from `resolve_import` (flat control flow / Praetor line budget).
    /// `Ok(None)` = file does not exist (fall through to later arms);
    /// `Ok(Some(..))` = loaded, cached, and registered as one module record.
    fn load_css_import(
        &mut self,
        import: &Import,
        source_file: &PathBuf,
    ) -> Result<Option<(Vec<TopLevel>, Vec<Option<u32>>)>, String> {
        let css_path = source_file
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
            .join(&import.path());
        if !css_path.exists() {
            return Ok(None);
        }
        let identity = css_path
            .canonicalize()
            .map_err(|e| format!("Cannot resolve CSS '{}': {}", css_path.display(), e))?;
        let cache_key = ModuleKey::new(import, source_file);
        if let Some((cached, _, cached_origins, _)) = self
            .canonical_modules
            .get(&identity)
            .and_then(|key| self.loaded_modules.get(key))
        {
            return Ok(Some((cached.clone(), cached_origins.clone())));
        }
        let css_content = std::fs::read_to_string(&css_path)
            .map_err(|e| format!("Failed to read CSS '{}': {}", css_path.display(), e))?;
        let css_for_cache = css_content.clone();
        let m_id = self.push_module(import.path(), &css_path);
        self.loaded_modules.insert(
            cache_key.clone(),
            (
                vec![TopLevel::Stylesheet(css_for_cache)],
                vec![],
                vec![Some(m_id)],
                PublicAliases::new(),
            ),
        );
        self.canonical_modules.insert(identity, cache_key);
        Ok(Some((
            vec![TopLevel::Stylesheet(css_content)],
            vec![Some(m_id)],
        )))
    }

    /// 2026-09-25 (interop Wave 1 C1): `.svg` component import body,
    /// extracted from `resolve_import` (same rationale as `load_css_import`).
    fn load_svg_import(
        &mut self,
        import: &Import,
        source_file: &PathBuf,
    ) -> Result<Option<(Vec<TopLevel>, Vec<Option<u32>>)>, String> {
        let svg_path = source_file
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."))
            .join(&import.path());
        if !svg_path.exists() {
            return Ok(None);
        }
        let svg_content = std::fs::read_to_string(&svg_path)
            .map_err(|e| format!("Failed to read SVG '{}': {}", svg_path.display(), e))?;
        let component_name = import
            .symbols
            .first()
            .map(|(local, _)| local.clone())
            .unwrap_or_else(|| {
                let file_name = if let Some(last_slash) = import.path().rfind('/') {
                    &import.path()[last_slash + 1..]
                } else {
                    &import.path()
                };
                let file_name = file_name.trim_end_matches(".svg");
                file_name
                    .split('-')
                    .map(|s| {
                        let mut chars = s.chars();
                        match chars.next() {
                            Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                            None => String::new(),
                        }
                    })
                    .collect::<String>()
            });
        let svg_for_cache = svg_content.clone();
        let m_id = self.push_module(import.path(), &svg_path);
        self.loaded_modules.insert(
            ModuleKey::new(import, source_file),
            (
                vec![TopLevel::SvgComponent {
                    name: component_name.clone(),
                    content: svg_for_cache,
                }],
                vec![],
                vec![Some(m_id)],
                PublicAliases::new(),
            ),
        );
        Ok(Some((
            vec![TopLevel::SvgComponent {
                name: component_name,
                content: svg_content,
            }],
            vec![Some(m_id)],
        )))
    }

    /// Build the reference rewrite map for one module import: public
    /// selected names keep their local bindings, while unrequested closure
    /// dependencies get origin-qualified private identities (#307). `always`
    /// items are passed through verbatim and must keep their declared names.
    fn private_dependency_renames(
        items: &[TopLevel],
        origins: &[Option<u32>],
        ctx: &PrivateRenameContext<'_>,
    ) -> HashMap<String, String> {
        let mut renames = ctx.rename.clone();
        for (item, origin) in items.iter().zip(origins) {
            if always_imported(item) {
                continue;
            }
            let Some(name) = Self::item_name(item) else {
                continue;
            };
            if !ctx.should_rename(name) {
                continue;
            }
            if let Some(module_id) = origin {
                let original = Self::original_item_name(name, Some(*module_id), ctx.source_aliases);
                renames.insert(name.to_string(), private_symbol_name(*module_id, &original));
            }
        }
        renames
    }

    /// 2026-12-30: selection grows monotonically. Each declaration's
    /// references are fixed until rewriting, so remove it from the pending
    /// list once scanned. Keep entries per declaration, not per spelling:
    /// a type and its impl may both contribute dependencies. Recompute if
    /// rewriting ever moves inside the closure.
    fn expand_selection(items: &[TopLevel], origins: &[Option<u32>], keep: &mut HashSet<String>) {
        let mut pending: Vec<_> = items
            .iter()
            .filter_map(|item| Self::item_name(item).map(|name| (name, item)))
            .collect();
        let has_traits = items.iter().any(|item| matches!(item, TopLevel::Trait(_)));
        let mut refs = HashSet::new();
        loop {
            // 2026-11-13 (stdlib constants): a kept trait's DEFAULT method
            // bodies reference the module's own imports (`& U8_MAX` inside
            // `put_u32_be`). Retain same-module traits BEFORE the ref walk so
            // their bodies join the closure — running retention only after
            // the loop dropped every constant (and transitively every name)
            // the defaults read: the trait item is reachable only through
            // `retain_module_traits`, never through `item_name(keep)`, so
            // its refs never entered the fixpoint and the typechecker saw
            // `undefined variable 'U8_MAX'` in every named-import unit.
            if has_traits {
                retain_module_traits(items, origins, keep);
            }
            refs.clear();
            pending.retain(|&(name, item)| {
                if !keep.contains(name) {
                    return true;
                }
                refs.extend(referenced_type_names(item));
                refs.extend(referenced_function_names(item));
                // Keep state read or written by a retained body at splice.
                refs.extend(referenced_state_names(item));
                false
            });
            let before = keep.len();
            for &(name, _) in &pending {
                if let Some(dependency) = refs.take(name) {
                    keep.insert(dependency);
                }
            }
            if keep.len() == before {
                break;
            }
        }
    }

    /// 2026-08-06 (Phase 11): filter imported items by the EXPORTED names and
    /// apply selective renames (`{ Local: Exported }`). Preserves the D3
    /// transitive-referenced-type closure and the file-private (sed) filter.
    /// 2026-09-25 (interop Wave 1 C1): provenance split — origins ride in
    /// lockstep; the final pass is the only place items are kept or dropped,
    /// so it zips `origins` there; alignment is enforced by
    /// `assert_origins_aligned` (hard-error, never silent truncation).
    fn filter_items_with_origins(
        &self,
        items: &[TopLevel],
        origins: &[Option<u32>],
        sed_names: &[String],
        symbols: &[(String, String)],
        importer_refs: &HashSet<String>,
        source_aliases: &PublicAliases,
    ) -> Result<(Vec<TopLevel>, Vec<Option<u32>>, PublicAliases), String> {
        assert_origins_aligned(items.len(), origins.len(), "filtering module items")?;
        let rename: HashMap<String, String> = symbols
            .iter()
            .filter(|(l, e)| l != e)
            .map(|(l, e)| (e.clone(), l.clone()))
            .collect();
        let exported_names: std::collections::HashSet<String> =
            symbols.iter().map(|(_, e)| e.clone()).collect();
        let keep_all = symbols.is_empty();

        let always = always_imported;
        let wanted = |n: &str| keep_all || exported_names.contains(n) || importer_refs.contains(n);

        let mut keep: std::collections::HashSet<String> = std::collections::HashSet::new();
        for item in items {
            if always(item) {
                continue;
            }
            if let Some(n) = Self::item_name(item) {
                if !sed_names.iter().any(|s| s == n) && wanted(n) {
                    keep.insert(n.to_string());
                }
            }
        }
        // 2026-08-01 (D3): a named import must ALSO bring the requested item's
        // transitive referenced types (List -> ListBuffer<T>).
        // 2026-08-16 (Phase 3c): and its referenced FUNCTIONS (iter_map ->
        // iter_map_loop) — a generic adapter body calls its `_loop` sibling,
        // which must be in scope or the call resolves to the raw-type
        // fallback and the body fails to typecheck.
        // 2026-12-30: an unrestricted path import already retains every
        // selectable name. Always-imported items survive independently.
        // Restore the walk if filtering gains another exclusion mechanism.
        if !keep_all || !sed_names.is_empty() {
            Self::expand_selection(items, origins, &mut keep);
        }
        retain_module_traits(items, origins, &mut keep);

        // 2026-12-18 (#307): items kept only because a public item refers to
        // them are module-private. Give them an origin-qualified identity
        // instead of letting equal-named helpers from two modules collide in
        // the importer's flat namespace. Public selections (including
        // `keep_all` path imports) retain their source names and therefore
        // keep the existing public-conflict diagnostic.
        let public_names: std::collections::HashSet<String> = if keep_all {
            items
                .iter()
                .filter_map(Self::item_name)
                .map(str::to_string)
                .collect()
        } else {
            let mut names = exported_names;
            names.extend(importer_refs.iter().cloned());
            names
        };
        let rename_ctx = PrivateRenameContext {
            keep: &keep,
            public_names: &public_names,
            sed_names,
            rename: &rename,
            source_aliases,
        };
        let reference_renames = Self::private_dependency_renames(items, origins, &rename_ctx);

        let mut out: Vec<TopLevel> = Vec::new();
        let mut out_origins: Vec<Option<u32>> = Vec::new();
        let mut out_aliases = PublicAliases::new();
        for (item, origin) in items.iter().zip(origins) {
            if always(item) {
                out.push(item.clone());
                out_origins.push(*origin);
                continue;
            }
            match Self::item_name(item) {
                Some(n) if keep.contains(n) => {
                    let original = Self::original_item_name(n, *origin, source_aliases);
                    let target = rename
                        .get(n)
                        .or_else(|| reference_renames.get(n))
                        .map(String::as_str);
                    let mut kept = match target {
                        Some(local) => Self::rename_item(item, local),
                        None => item.clone(),
                    };
                    rewrite_item_references(&mut kept, &reference_renames);
                    if let (Some(module_id), Some(out_name)) = (*origin, Self::item_name(&kept)) {
                        if !is_private_symbol(out_name) {
                            let key = (module_id, out_name.to_string());
                            if let Some(prior) = out_aliases.get(&key) {
                                if prior != &original {
                                    return Err(format!(
                                        "import name '{}' conflicts: it aliases both '{}' and \
                                         '{}' from {} — one shared root namespace cannot bind \
                                         one name to two declarations. Fix: give one side a \
                                         distinct local alias (`{{ Local: Exported }}`).",
                                        out_name,
                                        prior,
                                        original,
                                        Self::origin_side(&self.modules, Some(module_id)),
                                    ));
                                }
                            } else {
                                out_aliases.insert(key, original.clone());
                            }
                        }
                    }
                    out.push(kept);
                    out_origins.push(*origin);
                }
                _ => {}
            }
        }
        Ok((out, out_origins, out_aliases))
    }

    /// The unqualified name of a top-level item (import filtering + renames).
    fn item_name(item: &TopLevel) -> Option<&str> {
        match item {
            TopLevel::Definition(d) => Some(d.name.as_str()),
            TopLevel::Signature(s) => Some(s.name.as_str()),
            TopLevel::Statement(s) => match s.as_ref() {
                crate::ast::Statement::Let { name, .. } => Some(name.as_str()),
                _ => None,
            },
            TopLevel::ForeignBinding(fb) => Some(fb.effective_briev_name()),
            TopLevel::Transaction(t) => Some(t.name.as_str()),
            TopLevel::Constant(c) => Some(c.name.as_str()),
            TopLevel::Init(i) => Some(i.name.as_str()),
            TopLevel::Obj(s) => Some(s.name.as_str()),
            TopLevel::Enum(e) => Some(e.name.as_str()),
            TopLevel::Device(d) => Some(d.name.as_str()),
            TopLevel::Codec(c) => Some(c.name.as_str()),
            TopLevel::ResourceDecl(r) => Some(r.name.as_str()),
            TopLevel::Data(d) => Some(d.name.as_str()),
            TopLevel::RenderBlock(rb) => Some(rb.struct_name.as_str()),
            TopLevel::Trigger(trg) => Some(trg.name.as_str()),
            TopLevel::TriggerBinding { name, .. } => Some(name.as_str()),
            TopLevel::Cell(c) => Some(c.name.as_str()),
            TopLevel::StateDecl(s) => Some(s.name.as_str()),
            TopLevel::TypeDef(t) => Some(t.name.as_str()),
            TopLevel::Trait(t) => Some(t.name.as_str()),
            TopLevel::Impl(i) => Some(i.target.as_str()),
            TopLevel::ProtocolDef(p) => Some(p.name.as_str()),
            TopLevel::StaticStruct(s) => Some(s.name.as_str()),
            _ => None,
        }
    }

    /// The declaration's origin-stable name inside its source module. A
    /// compiler-private symbol embeds it; a selective public alias carries
    /// it in the enclosing scope's alias provenance; otherwise the current
    /// name is the source name.
    fn original_item_name(name: &str, origin: Option<u32>, aliases: &PublicAliases) -> String {
        if let Some((_, original)) = private_identity(name) {
            return original;
        }
        origin
            .and_then(|module_id| aliases.get(&(module_id, name.to_string())).cloned())
            .unwrap_or_else(|| name.to_string())
    }

    /// Apply a selective-import rename to a top-level item's name.
    fn rename_item(item: &TopLevel, local: &str) -> TopLevel {
        macro_rules! with_name {
            ($value:ident, $variant:ident, $field:ident) => {{
                let mut value = $value;
                value.$field = local.to_string();
                TopLevel::$variant(value)
            }};
        }
        match item.clone() {
            TopLevel::Definition(v) => with_name!(v, Definition, name),
            TopLevel::Signature(v) => with_name!(v, Signature, name),
            TopLevel::Constant(v) => with_name!(v, Constant, name),
            TopLevel::ForeignBinding(mut v) => {
                // The foreign linker symbol is an ABI contract; renaming the
                // Briev-visible identifier must not change it.
                v.briev_name = Some(local.to_string());
                TopLevel::ForeignBinding(v)
            }
            TopLevel::Init(v) => with_name!(v, Init, name),
            TopLevel::Obj(v) => with_name!(v, Obj, name),
            TopLevel::Transaction(v) => with_name!(v, Transaction, name),
            TopLevel::Trigger(v) => with_name!(v, Trigger, name),
            TopLevel::Cell(v) => with_name!(v, Cell, name),
            TopLevel::StateDecl(v) => with_name!(v, StateDecl, name),
            TopLevel::TypeDef(v) => with_name!(v, TypeDef, name),
            TopLevel::Trait(v) => with_name!(v, Trait, name),
            TopLevel::StaticStruct(v) => with_name!(v, StaticStruct, name),
            TopLevel::Enum(v) => with_name!(v, Enum, name),
            TopLevel::ProtocolDef(v) => with_name!(v, ProtocolDef, name),
            TopLevel::Impl(v) => with_name!(v, Impl, target),
            TopLevel::Device(v) => with_name!(v, Device, name),
            TopLevel::Codec(v) => with_name!(v, Codec, name),
            TopLevel::ResourceDecl(v) => with_name!(v, ResourceDecl, name),
            TopLevel::Data(v) => with_name!(v, Data, name),
            // 2026-09-27 (Wave 2 C1 — the graft pattern): top-level state
            // renames. A die field colliding with a board let needs the C4
            // rename escape like any other named item; this previously fell
            // to `other` (silent no-op) — the item kept its exported name
            // and the collision was unescapable. A single-name let renames
            // `names` in lockstep (its one element IS the binding); a
            // renamed tuple destructure keeps its element names (the local
            // name binds only the head).
            TopLevel::Statement(mut s) => {
                if let crate::ast::Statement::Let { name, names, .. } = s.as_mut() {
                    *name = local.to_string();
                    if names.len() == 1 {
                        names[0] = local.to_string();
                    }
                }
                TopLevel::Statement(s)
            }
            other => other,
        }
    }

    // 2026-12-22: stdlib code goes through the normal search, prelude,
    // cycle and provenance paths. The unused second loader silently
    // converted parser errors into empty modules.
}

fn code_module_path(raw_base: &str) -> String {
    // 2026-10-21: relative imports are filesystem paths, not dotted
    // module names. Preserve ./, ../ and filename dots; replacing them
    // turned ../examples into ///examples. Keep namespace expansion for
    // bare specifiers; remove this distinction only with a new path grammar.
    if relative_code_path(raw_base) {
        return raw_base.to_string();
    }
    raw_base.replace('.', "/")
}

/// 2026-09-25 (Wave 1 C2): split a known CODE-dialect extension off an
/// import specifier — `(base, Some(".bv"))` for explicit extensions,
/// `(spec, None)` for extension-less. Callers use code_module_path to preserve
/// relative filesystem paths and expand dots in bare namespace specifiers.
/// Data (`.dbv`/`.dbvl`), asset (`.css`/`.svg`), and `.bad` are not code
/// dialects: their dedicated arms in `resolve_import` run first, so they
/// never reach this split. `.bv` first in the list matters only for
/// documentation — the suffixes do not overlap (`x.ebv` does not end in
/// `.bv`).
fn split_known_code_ext(spec: &str) -> (&str, Option<&'static str>) {
    const CODE_EXTS: [&str; 5] = [".bv", ".ebv", ".rbv", ".abv", ".sbv"];
    for ext in CODE_EXTS {
        if spec.len() > ext.len() && spec.ends_with(ext) {
            return (&spec[..spec.len() - ext.len()], Some(ext));
        }
    }
    (spec, None)
}

/// 2026-09-27 (interop Wave 2 C1, bridge design record Layer 0): project a
/// parsed `.sbv` module into the component it grafts onto a board.
///
/// One rule, no selection logic: every file-scope bare `let` (the parser's
/// `Statement::Let` with `expr: None`; an initialized top-level `let` is
/// runtime state, not a boundary pin — BEAST/analysis `StateDecl` is the
/// same bare shape) becomes a pin named exactly after the field. `Io[8]`
/// expands element-wise exactly like the parser's own `pin gpio[8]: Io`
/// (E11 eager expansion): one `PinDecl` per element, shared class
/// ascription, numbers continuing the high-water rule across fields — the
/// netlist and emitter stay array-blind either way. Multi-dim fields
/// flatten row-major (`name[i][j]`), same array-blind contract.
///
/// Encapsulation is structural (design record): nested items never project,
/// and ONLY the component grafts — the die's other file-scope declarations
/// (types, defns) are its internal machinery, flat v1. A field typed by a
/// die-internal type still projects (one rule, no projection-time
/// judgment) and fails honestly at the board's typecheck — the leak signal
/// is the board's ordinary not-in-scope diagnostic.
///
/// Class ascription resolves in the CONSUMER: `IoOd`/`Power`/… are
/// fundamentals of the board's own `std/electronics.bv` prelude, so a
/// plain-`.bv` board that imports a die without electronics in scope gets
/// the ordinary not-in-scope error.
///
/// `reference` stays `None`: analysis derives the designator prefix from
/// the type name (analysis/electronics.rs) — the projection invents no
/// designator knowledge (Rule 15: no knowledge of specific types).
fn project_sbv_component(import: &Import, program: &[TopLevel]) -> Vec<TopLevel> {
    let mut pins = Vec::new();
    let mut high_water: u64 = 0;
    for item in program {
        // The boundary-field forms: the parser's bare top-level
        // `let name: Ty;` (Statement::Let, expr None — an initialized let
        // is runtime state, not a boundary pin) and the BEAST/analysis
        // StateDecl, which carries the same bare shape.
        let (names, ty) = match item {
            TopLevel::StateDecl(sd) => (vec![sd.name.clone()], &sd.ty),
            TopLevel::Statement(s) => match s.as_ref() {
                crate::ast::Statement::Let {
                    names,
                    ty: Some(ty),
                    expr: None,
                    ..
                } => (names.clone(), ty),
                _ => continue,
            },
            _ => continue,
        };
        sbv_field_pins(&mut pins, &mut high_water, &names, ty);
    }
    vec![TopLevel::TypeDef(Box::new(crate::ast::top::TypeDef {
        name: sbv_component_name(import.path()),
        type_params: vec![],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: vec![],
        ports_out: vec![],
        seq: false,
        span: None,
        body: crate::ast::top::TypeDefBody {
            slots: vec![],
            pins,
            reference: None,
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![],
            hold_laws: vec![],
            modes: vec![],
            span: None,
        },
    }))]
}

/// The projected component's intrinsic name: PascalCase file stem
/// (`sensor_die.sbv` → `SensorDie`) — mirrors `load_svg_import`, with `_`
/// also split (Briev file stems use underscores). Symbols do NOT name it:
/// `filter_items_with_origins` keeps by EXPORTED name then applies the
/// exported→local rename, so the intrinsic name must survive the
/// keep-check — `import { D: SensorDie }` renames AFTER the check. (The
/// svg loader names by local symbol, which drops a renamed import; not
/// mirrored deliberately.) `alias` records provenance only — instance
/// binding is Wave 2b (bridge design record §"Syntax decision").
fn sbv_component_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.trim_end_matches(".sbv")
        .split(['-', '_'])
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// The pin-class ascription base name and flattened dimensions of a
/// boundary field's type. Only a NAMED type carries an ascription (the pin
/// grammar is ident-only — `pin x: Type;`); `Bits(8)` and other compiler
/// constructs project as an unclassed pin (`pin x;`), which the board's
/// analysis resolves honestly.
fn pin_shape(ty: &Type) -> (Option<String>, Vec<crate::ast::Dimension>) {
    match ty {
        Type::Vector(inner, dims) => {
            let (base, mut all) = pin_shape(inner);
            all.extend(dims.iter().cloned());
            (base, all)
        }
        Type::Custom(n) => (Some(n.clone()), vec![]),
        Type::Applied(n, _) => (Some(n.clone()), vec![]),
        _ => (None, vec![]),
    }
}

/// Row-major element name for one flattened array pin: `gpio[3]`,
/// `tile[1][2]`. Called only when every dimension is ≥ 1 (a zero-length
/// dimension yields a zero-count element loop — an empty array is zero
/// pins, honestly).
fn sbv_pin_element(base: &str, sizes: &[usize], flat: usize) -> String {
    let mut rest = flat;
    let mut idxs = vec![0usize; sizes.len()];
    for (k, &s) in sizes.iter().enumerate().rev() {
        idxs[k] = rest % s;
        rest /= s;
    }
    let mut name = base.to_string();
    for i in idxs {
        name.push_str(&format!("[{i}]"));
    }
    name
}

/// The pins of ONE boundary field: element-wise expansion across all
/// dimensions (E11 — the netlist stays array-blind), numbers continuing
/// the shared high-water rule. One flat loop over (field, element) pairs —
/// field-major, identical order to nested loops, and no O(n²) shape for
/// Praetor. Empty dims → product of nothing = 1: the scalar case.
fn sbv_field_pins(
    pins: &mut Vec<crate::ast::top::PinDecl>,
    high_water: &mut u64,
    names: &[String],
    ty: &Type,
) {
    let (class_ref, dims) = pin_shape(ty);
    let sizes: Vec<usize> = dims.iter().map(|d| d.extent()).collect();
    let count = sizes.iter().product::<usize>();
    let total = count * names.len();
    for i in 0..total {
        let field = &names[i / count];
        let flat = i % count;
        *high_water += 1;
        pins.push(crate::ast::top::PinDecl {
            name: sbv_pin_element(field, &sizes, flat),
            number: *high_water,
            class_ref: class_ref.clone(),
            // 2026-09-28 (E4 merge): die pins have no symbol unit — the type's
            // single default unit.
            unit: None,
            span: None,
        });
    }
}

fn item_key(item: &TopLevel) -> Option<(&'static str, &str)> {
    // 2026-08-28: name-only keys — the typechecker holds ONE signature per
    // callable name (fn_param_types/fn_return_types are name-keyed), so
    // same-name defns cannot coexist in one module; keeping both would also
    // emit duplicate @symbols in LLVM. Combined with last-wins dedup below,
    // the LOCAL (later) definition shadows the imported one — lexical-scope
    // semantics. Overloads per se are a language-feature track (would need
    // call-site signature resolution + backend name mangling).
    match item {
        TopLevel::Definition(d) => Some(("def", &d.name)),
        TopLevel::Transaction(t) => Some(("txn", &t.name)),
        TopLevel::StateDecl(s) => Some(("state", &s.name)),
        TopLevel::Trigger(trg) => Some(("trigger", &trg.name)),
        TopLevel::TriggerBinding { name, .. } => Some(("trg_binding", name)),
        TopLevel::Cell(c) => Some(("cell", &c.name)),
        TopLevel::Constant(c) => Some(("const", &c.name)),
        TopLevel::Signature(s) => Some(("sig", &s.name)),
        TopLevel::ForeignBinding(fb) => Some(("frgn", &fb.foreign_name)),
        TopLevel::Obj(s) => Some(("struct", &s.name)),
        TopLevel::Enum(e) => Some(("enum", &e.name)),
        TopLevel::TypeDef(t) => Some(("typedef", &t.name)),
        TopLevel::Trait(t) => Some(("trait", &t.name)),
        TopLevel::Impl(i) => Some(("impl", &i.target)),
        TopLevel::RenderBlock(r) => Some(("render", &r.struct_name)),
        TopLevel::LinkDependency(l) => Some(("link", &l.path)),
        TopLevel::ResourceDecl(r) => Some(("rsrc", &r.name)),
        _ => None,
    }
}

/// 2026-09-26 (Wave 1 C4): the unqualified-import namespace key (SPEC 7.2)
/// for collision checking. `item_key` where dedup has one — the check guards
/// exactly the pairs dedup would collapse to a last-wins winner — plus a
/// name-only fallback for items that carry a name but no dedup key (top-level
/// `let`, `init`) so the retired `record_imported_names`' protection for
/// those names is not lost.
fn collision_key(item: &TopLevel) -> Option<(&'static str, &str)> {
    if let Some(key) = item_key(item) {
        return Some(key);
    }
    item_name(item).map(|n| ("named", n))
}

/// Keep the LAST occurrence of each named top-level item — local/recent
/// definitions shadow imported ones, matching lexical-scope semantics.
/// Diamond-import dedup still works because identical items from the same
/// module collapse to one copy regardless of which is "last."
/// 2026-09-25 (interop Wave 1 C1): the origins/items alignment invariant,
/// shared by `filter_items_with_origins` and `dedup_items_with_origins` —
/// every caller aligns the vectors, so a length mismatch is an INTERNAL
/// invariant violation (an origins/items desync would misattribute C4
/// collisions) and hard-errors rather than silently truncating items.
fn assert_origins_aligned(
    items_len: usize,
    origins_len: usize,
    context: &str,
) -> Result<(), String> {
    if items_len == origins_len {
        return Ok(());
    }
    Err(format!(
        "internal: origins desync — {} items vs {} origins while {}",
        items_len, origins_len, context
    ))
}

/// 2026-06-13: dedup items (last occurrence wins — lexical shadowing).
/// 2026-09-25 (interop Wave 1 C1): survivors keep their origins; alignment
/// enforced by `assert_origins_aligned` (same contract as filtering).
fn dedup_items_with_origins(
    items: Vec<TopLevel>,
    origins: Vec<Option<u32>>,
) -> Result<(Vec<TopLevel>, Vec<Option<u32>>), String> {
    assert_origins_aligned(items.len(), origins.len(), "deduplicating")?;
    // 2026-12-30: first seen in reverse is the last lexical occurrence.
    // Keep unkeyed items and move both vectors together only on a duplicate.
    let mut seen = HashSet::new();
    let mut keep = vec![true; items.len()];
    for (i, item) in items.iter().enumerate().rev() {
        if let Some(key) = item_key(item) {
            keep[i] = seen.insert(key);
        }
    }
    if !keep.contains(&false) {
        return Ok((items, origins));
    }
    let mut result = Vec::with_capacity(items.len());
    let mut result_origins = Vec::with_capacity(origins.len());
    for ((item, origin), keep) in items.into_iter().zip(origins).zip(keep) {
        if keep {
            result.push(item);
            result_origins.push(origin);
        }
    }
    Ok((result, result_origins))
}

impl Default for ImportResolver {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::*;
    use std::fs;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn import_program(path: &str, symbols: Vec<String>) -> Vec<TopLevel> {
        let symbols: Vec<(String, String)> = symbols.into_iter().map(|s| (s.clone(), s)).collect();
        vec![TopLevel::Import(Import::literal(path.to_string(), symbols))]
    }

    /// 2026-09-25 (Wave 1 C3): symlink the repo `lib/` into the fixture dir
    /// so prelude-inserted `std/…` imports resolve — round-1 search probes
    /// `lib/` under the source dir, which a bare TempDir lacks. Tests that
    /// never trigger a prelude don't call it.
    fn link_repo_lib(dir: &TempDir) {
        let repo_lib = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("lib");
        std::os::unix::fs::symlink(repo_lib, dir.path().join("lib"))
            .expect("symlink repo lib into fixture");
    }

    /// 2026-09-25 (Wave 1 C3): the production factory the compile/check
    /// call sites install (`pipeline::module_plugin_factory`), default opts.
    fn default_factory() -> Box<dyn Fn(&str) -> Result<crate::plugin::PluginManager, String>> {
        crate::pipeline::module_plugin_factory(&crate::pipeline::BuildOptions::default(), "main.bv")
    }

    #[test]
    fn test_resolve_empty_import() {
        let items = import_program("", vec![]);
        let mut resolver = ImportResolver::new();
        let result = resolver
            .resolve_imports(items, &PathBuf::from("main.bv"))
            .unwrap();
        assert_eq!(result.len(), 0);
    }

    #[test]
    fn test_resolve_bv_file() {
        let dir = TempDir::new().unwrap();
        let bv_path = dir.path().join("test_module.bv");
        fs::write(&bv_path, "defn hello -> Int { term 42; };").unwrap();

        let items = import_program("test_module", vec![]);
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let result = resolver.resolve_imports(items, &src).unwrap();
        let defns: Vec<&TopLevel> = result
            .iter()
            .filter(|i| matches!(i, TopLevel::Definition(_)))
            .collect();
        assert_eq!(defns.len(), 1);
    }

    #[test]
    fn relative_code_imports_preserve_filesystem_components() {
        let dir = TempDir::new().unwrap();
        let nested = dir.path().join("nested");
        fs::create_dir(&nested).unwrap();
        fs::write(
            dir.path().join("value.bv"),
            "defn value -> Int { term 42; };",
        )
        .unwrap();
        fs::write(
            nested.join("value.part.bv"),
            "defn dotted -> Int { term 7; };",
        )
        .unwrap();
        let src = nested.join("main.bv");
        fs::write(&src, "").unwrap();

        for specifier in [
            "../value.bv",
            "../value",
            "./value.part.bv",
            "./../value.bv",
        ] {
            let mut resolver = ImportResolver::new();
            let items = import_program(specifier, vec![]);
            let result = resolver
                .resolve_imports(items, &src)
                .unwrap_or_else(|error| panic!("{specifier}: {error}"));
            let count = result
                .iter()
                .filter(|item| matches!(item, TopLevel::Definition(_)))
                .count();
            assert_eq!(count, 1, "{specifier} must load the requested definition");
        }
    }

    #[test]
    fn bare_dotted_code_import_still_expands_namespace() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("package")).unwrap();
        fs::write(
            dir.path().join("package/value.bv"),
            "defn value -> Int { term 42; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver
            .resolve_imports(import_program("package.value", vec![]), &src)
            .unwrap();
        assert_eq!(
            result
                .iter()
                .filter(|item| matches!(item, TopLevel::Definition(_)))
                .count(),
            1
        );
    }

    #[test]
    fn sibling_relative_imports_keep_distinct_origins() {
        let dir = TempDir::new().unwrap();
        let mut items = Vec::new();
        for side in ["left", "right"] {
            let folder = dir.path().join(side);
            fs::create_dir(&folder).unwrap();
            fs::write(
                folder.join("entry.bv"),
                "import \"./helper\"; import \"theme.css\";",
            )
            .unwrap();
            fs::write(
                folder.join("helper.bv"),
                format!("defn {side} -> Int {{ term 1; }};"),
            )
            .unwrap();
            fs::write(folder.join("theme.css"), side).unwrap();
            items.extend(import_program(&format!("{side}/entry"), vec![]));
        }
        let mut resolver = ImportResolver::new();
        let output = resolver
            .resolve_imports(items, &dir.path().join("main.bv"))
            .unwrap();
        for side in ["right", "left"] {
            let origin = definition_origin(&output, &resolver.item_origins, side)
                .flatten()
                .expect(side);
            assert!(
                resolver.modules[origin as usize]
                    .source_path
                    .ends_with(format!("{side}/helper.bv"))
            );
            assert!(
                resolver
                    .modules
                    .iter()
                    .any(|record| record.source_path.ends_with(format!("{side}/theme.css")))
            );
        }
        assert_eq!(resolver.modules.len(), 6);
        for side in ["left", "right"] {
            assert!(
                output
                    .iter()
                    .any(|item| matches!(item, TopLevel::Stylesheet(css) if css == side))
            );
        }
    }

    #[test]
    fn new_root_rechecks_nested_stdlib_dependencies_and_cycles() {
        let dir = TempDir::new().unwrap();
        let std = dir.path().join("lib/std");
        fs::create_dir_all(&std).unwrap();
        let root = dir.path().join("main.bv");
        let nested = std.join("dependency.bv");
        fs::write(std.join("entry.bv"), "import \"./dependency\";").unwrap();
        let mut resolver = ImportResolver::new();
        fs::write(&nested, "import \"../std/entry.bv\";").unwrap();
        let load = |resolver: &mut ImportResolver| {
            resolver.resolve_imports(import_program("std/entry", vec![]), &root)
        };
        assert!(load(&mut resolver).unwrap_err().contains("Circular import"));
        for name in ["previous", "current"] {
            fs::write(&nested, format!("defn {name} -> Int {{ term 1; }};")).unwrap();
            let result = load(&mut resolver).unwrap();
            assert!(
                definition_origin(&result, &resolver.item_origins, name)
                    .flatten()
                    .is_some()
            );
            assert_eq!(resolver.modules.len(), 2);
        }
    }

    #[test]
    fn repeated_asset_imports_preserve_projection_and_origin() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("icon.svg"), "<svg/>").unwrap();
        let mut resolver = ImportResolver::new();
        let root = dir.path().join("main.bv");
        for name in ["First", "Second", "First"] {
            let import = Import::literal("icon.svg", vec![(name.to_owned(), "icon".into())]);
            let (items, origins, _) = resolver
                .resolve_import(&import, &root, &HashSet::new())
                .unwrap();
            assert!(
                matches!(items.as_slice(), [TopLevel::SvgComponent { name: actual, .. }] if actual == name)
            );
            assert_eq!(origins, [Some(u32::from(name == "Second"))]);
        }
    }

    #[test]
    fn test_resolve_checked_cached_modules() {
        let dir = TempDir::new().unwrap();
        let bv_path = dir.path().join("cache_test.bv");
        fs::write(&bv_path, "defn cached -> Int { term 1; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("cache_test", vec![]);
        resolver.resolve_imports(items, &src).unwrap();
        assert_eq!(resolver.modules.len(), 1);
        assert_eq!(resolver.modules[0].specifier, "cache_test");
    }

    #[test]
    fn repeated_root_rechecks_missing_candidates_and_source() {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let src = root.join("main.bv");
        let fallback = root.join("helper.bv");
        let preferred = root.join("imports/helper.bv");
        fs::write(&src, "").unwrap();
        fs::write(&fallback, "defn first() -> Int { term 1; };").unwrap();
        fs::create_dir(root.join("imports")).unwrap();
        let mut reused = ImportResolver::new();
        let resolve = |resolver: &mut ImportResolver| {
            let items = resolver
                .resolve_imports(import_program("helper", vec![]), &src)
                .unwrap();
            crate::ast::format_program(&items)
        };
        resolve(&mut reused);
        assert!(reused.missing_candidates.contains(&preferred));
        for name in ["second", "third"] {
            fs::write(&preferred, format!("defn {name}() -> Int {{ term 2; }};")).unwrap();
            let items = resolve(&mut reused);
            assert!(items.contains(name), "{items}");
            assert_eq!(items, resolve(&mut ImportResolver::new()));
            assert!(!reused.missing_candidates.contains(&preferred));
        }
        fs::remove_file(&preferred).unwrap();
        assert_eq!(resolve(&mut reused), resolve(&mut ImportResolver::new()));
        assert!(reused.missing_candidates.contains(&preferred));
    }

    #[test]
    fn test_import_css_file() {
        let dir = TempDir::new().unwrap();
        let css_path = dir.path().join("styles.m.css");
        fs::write(&css_path, "body { color: red; }").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = import_program("styles.m.css", vec![]);
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(result.iter().any(|i| matches!(i, TopLevel::Stylesheet(_))));
    }

    #[test]
    fn test_css_alias_imports_share_one_module_origin() {
        let dir = TempDir::new().unwrap();
        let css_path = dir.path().join("styles.css");
        fs::write(&css_path, "body { color: red; }").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = vec![
            TopLevel::Import(Import::literal("styles.css".to_string(), vec![])),
            TopLevel::Import(Import::literal("./styles.css".to_string(), vec![])),
        ];
        let mut resolver = ImportResolver::new();
        let result = resolver.resolve_imports(items, &src).unwrap();
        let stylesheet_origins: Vec<_> = result
            .iter()
            .zip(&resolver.item_origins)
            .filter_map(|(item, origin)| matches!(item, TopLevel::Stylesheet(_)).then_some(*origin))
            .collect();

        assert_eq!(stylesheet_origins, vec![Some(0), Some(0)]);
        assert_eq!(resolver.modules.len(), 1);
    }

    #[test]
    fn test_filter_items_by_name() {
        let dir = TempDir::new().unwrap();
        let bv_path = dir.path().join("filter_mod.bv");
        fs::write(
            &bv_path,
            "defn keep -> Int { term 1; };\ndefn discard -> Int { term 2; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("filter_mod", vec!["keep".into()]);
        let result = resolver.resolve_imports(items, &src).unwrap();
        let names: Vec<&str> = result
            .iter()
            .filter_map(|i| match i {
                TopLevel::Definition(d) => Some(d.name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, vec!["keep"]);
    }

    #[test]
    fn test_filter_items_empty() {
        let dir = TempDir::new().unwrap();
        let bv_path = dir.path().join("full_mod.bv");
        fs::write(
            &bv_path,
            "defn a -> Int { term 0; }; defn b -> Int { term 0; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("full_mod", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();
        let count = result
            .iter()
            .filter(|i| matches!(i, TopLevel::Definition(_)))
            .count();
        assert_eq!(count, 2);
    }

    #[test]
    fn test_resolve_module_not_found() {
        let items = import_program("nonexistent_mod", vec![]);
        let mut resolver = ImportResolver::new();
        let src = PathBuf::from("/tmp/main.bv");
        let result = resolver.resolve_imports(items, &src);
        assert!(result.is_err());
    }

    #[test]
    fn test_glob_path_import_is_rejected() {
        // 2026-08-22 (Phase 1a): directory-glob paths are invalid (SPEC §7.2).
        // The old resolver expanded "std/core/*" into per-file imports; the
        // spec forbids globs outright, so any `*` in the path is now an error.
        let dir = TempDir::new().unwrap();
        let stdlib_root = dir.path().join("lib");
        let core_dir = stdlib_root.join("std").join("core");
        fs::create_dir_all(&core_dir).unwrap();
        fs::write(core_dir.join("a.bv"), "defn a_fn -> Int { term 1; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        for pattern in ["std/core/*", "./**"] {
            let items = vec![TopLevel::Import(Import::literal(pattern, vec![]))];
            let mut resolver = ImportResolver::new();
            resolver.add_search_path(stdlib_root.clone());
            let result = resolver.resolve_imports(items, &src);
            assert!(result.is_err(), "glob path '{}' must be rejected", pattern);
            assert!(
                result.err().unwrap().contains("glob"),
                "rejection must name the glob rule"
            );
        }
    }

    #[test]
    fn test_auto_core_injection() {
        let dir = TempDir::new().unwrap();
        let stdlib_root = dir.path().join("lib");
        let core_dir = stdlib_root.join("std").join("core");
        let types_dir = stdlib_root.join("std").join("types");
        fs::create_dir_all(&core_dir).unwrap();
        fs::create_dir_all(&types_dir).unwrap();
        fs::write(core_dir.join("ptr.bv"), "defn p_fn -> Int { term 0; };").unwrap();
        fs::write(
            core_dir.join("string_builder.bv"),
            "defn s_fn -> Int { term 0; };",
        )
        .unwrap();
        // 2026-09-01: canonical spellings (BUGS.md "Bits tripwire") — `spec
        // MaxBits: N;` metadata, not the legacy `maxbits <~ N;` grammar.
        fs::write(
            types_dir.join("bootstrap.bv"),
            "type Int : Bits { spec MaxBits: 64; }; type Float : Bits { spec MaxBits: 32; };",
        )
        .unwrap();
        let os_dir = stdlib_root.join("std").join("os");
        fs::create_dir_all(&os_dir).unwrap();
        for module in &[
            "fs.bv",
            "net.bv",
            "signal.bv",
            "ipc.bv",
            "thread.bv",
            "dir.bv",
            "process.bv",
            "tty.bv",
            "user.bv",
            "time.bv",
            "mem.bv",
            "rand.bv",
            "sched.bv",
            "resource.bv",
            "sysinfo.bv",
            "temp.bv",
            "dynlib.bv",
            "debug.bv",
            "ring.bv",
            "atomic.bv",
            "io.bv",
        ] {
            fs::write(os_dir.join(module), "").unwrap();
        }
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = import_program("", vec![]);
        let mut resolver = ImportResolver::new().with_stdlib_path(Some(stdlib_root));
        let result = resolver.resolve_imports(items, &src).unwrap();
        let defns: Vec<&TopLevel> = result
            .iter()
            .filter(|i| matches!(i, TopLevel::Definition(_)))
            .collect();
        // Prelude injection is now handled by the plugin system, not the resolver.
        // Definitions come from explicit imports, not auto-injection.
        // This test is preserved as a smoke test that resolve_imports doesn't crash.
        assert!(true);
    }

    #[test]
    fn test_import_target_board_directory() {
        // 2026-08-03 (Phase 2): `import "target"` reads the board directory
        // (map.dbv + addresses.dbvl + registers.dbvl) and flattens constants.
        let dir = TempDir::new().unwrap();
        let board_dir = dir.path().join("lib").join("boards").join("stm32f407");
        fs::create_dir_all(&board_dir).unwrap();
        fs::write(
            board_dir.join("map.dbv"),
            "schema Device { base_addr: String; size: Int; };\n",
        )
        .unwrap();
        fs::write(
            board_dir.join("addresses.dbvl"),
            ">schema Device from \"map.dbv\"\nUART1: 0x40011000; 0x18;\nGPIOA: 0x40020000; 0x400;\n",
        )
        .unwrap();
        fs::write(
            board_dir.join("registers.dbvl"),
            ">schema Device from \"map.dbv\"\nUART1_DR: 0x00; 9; rw;\n",
        )
        .unwrap();

        let items = import_program("target", vec![]);
        let mut resolver = ImportResolver::new();
        resolver.search_paths = vec![dir.path().join("lib")];
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let result = resolver.resolve_imports(items, &src).unwrap();

        // The board directory loads without error and emits the address
        // constant; set_active_board ran (address resolver sees UART1).
        assert!(result.len() > 0);
        let constant_names: Vec<String> = result
            .iter()
            .filter_map(|i| match i {
                TopLevel::Constant(c) => Some(c.name.clone()),
                _ => None,
            })
            .collect();
        assert!(
            constant_names.iter().any(|n| n.contains("UART1")),
            "expected UART1-derived constants, got {constant_names:?}"
        );
        assert_eq!(
            crate::address_resolver::resolve_address("uart1"),
            0x40011000
        );
        for name in ["addresses.dbvl", "map.dbv", "registers.dbvl"] {
            assert!(
                resolver.input_files.iter().any(|path| path.ends_with(name)),
                "missing recorded board input {name}: {:?}",
                resolver.input_files
            );
        }
        assert!(
            resolver
                .missing_candidates
                .iter()
                .any(|path| path.ends_with("interrupts.dbvl")),
            "absent optional board file must be tracked: {:?}",
            resolver.missing_candidates
        );
    }

    #[test]
    fn data_and_bad_imports_record_missing_higher_priority_candidates() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("data.dbv"), "").unwrap();
        fs::write(dir.path().join("arch.bad"), "").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("data.dbv".to_string(), vec![])),
            TopLevel::Import(Import::literal("arch.bad".to_string(), vec![])),
        ];
        let mut resolver = ImportResolver::new();
        resolver.resolve_imports(items, &src).unwrap();
        for (dirname, name) in [
            ("lib", "data.dbv"),
            ("imports", "data.dbv"),
            ("lib", "arch.bad"),
            ("imports", "arch.bad"),
        ] {
            let candidate = dir.path().join(dirname).join(name);
            assert!(
                resolver.missing_candidates.contains(&candidate),
                "missing higher-priority candidate {candidate:?}: {:?}",
                resolver.missing_candidates
            );
        }
        assert_eq!(resolver.bad_imports.len(), 1);
    }

    #[test]
    fn test_selective_rename_binds_local_name() {
        // import { Local: Exported } — the module's `Exported` is bound as `Local`.
        let dir = TempDir::new().unwrap();
        let bv = dir.path().join("rename_mod.bv");
        fs::write(&bv, "defn Exported -> Int { term 7; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![TopLevel::Import(Import::literal(
            "rename_mod.bv".to_string(),
            vec![("Local".to_string(), "Exported".to_string())],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Definition(d) if d.name == "Local")),
            "the imported defn must be renamed to Local; got: {:?}",
            result
                .iter()
                .map(|i| item_name(i).unwrap_or("?"))
                .collect::<Vec<_>>()
        );
        assert!(
            !result
                .iter()
                .any(|i| matches!(i, TopLevel::Definition(d) if d.name == "Exported")),
            "the original exported name must not leak"
        );
    }

    #[test]
    fn test_import_collision_is_an_error() {
        // Two different modules both exporting `foo` is a hard error (SPEC 7.2).
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("m2.bv"), "defn foo -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("m1.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal("m2.bv".to_string(), vec![])),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let err = resolver.resolve_imports(items, &src).unwrap_err();
        assert!(
            err.contains("conflicts"),
            "expected a collision error, got: {err}"
        );
    }

    #[test]
    fn test_rename_resolves_collision() {
        // Renaming one import resolves the collision.
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("m2.bv"), "defn foo -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("m1.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal(
                "m2.bv".to_string(),
                vec![("renamed".to_string(), "foo".to_string())],
            )),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Definition(d) if d.name == "renamed"))
        );
    }

    #[test]
    fn test_glob_import_is_rejected() {
        // import * from "x" is invalid (SPEC 7.2).
        let src = r#"import * from "m.bv";"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        assert!(p.parse_program().is_err(), "glob imports must be rejected");
    }

    #[test]
    fn test_export_import_propagates() {
        // A module that re-exports (export import) provides the names to importers.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("internal.bv"),
            "defn pub -> Int { term 5; };",
        )
        .unwrap();
        fs::write(
            dir.path().join("facade.bv"),
            "export import { pub } from \"internal.bv\";",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![TopLevel::Import(Import::literal(
            "facade.bv".to_string(),
            vec![],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Definition(d) if d.name == "pub")),
            "the re-exported defn must be visible to importers"
        );
    }

    #[test]
    fn test_identical_duplicate_imports_do_not_conflict() {
        // Two modules declaring the SAME constant (e.g. SYS_WRITE in fs.bv +
        // net.bv) are a benign duplicate, not a collision.
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("d1.bv"), "const SYS_WRITE: Int = 4;").unwrap();
        fs::write(dir.path().join("d2.bv"), "const SYS_WRITE: Int = 4;").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("d1.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal("d2.bv".to_string(), vec![])),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        assert!(
            resolver.resolve_imports(items, &src).is_ok(),
            "identical duplicate definitions must not conflict"
        );
    }

    /// 2026-08-16 (Phase 3c): a named import must ALSO bring the requested defn's
    /// transitive referenced FUNCTIONS — `import { iter_map } from "iterator.bv"`
    /// pulls `iter_map_loop` (the helper txn iter_map's body calls). Before this
    /// fix the closure only pulled referenced TYPE names, so the helper was
    /// dropped, the call resolved to the raw-type fallback (return became Int),
    /// and the generic adapter body failed to typecheck.
    #[test]
    fn test_named_import_pulls_transitive_function_deps() {
        let dir = TempDir::new().unwrap();
        fs::write(
        dir.path().join("mod.bv"),
        "txn helper_loop(list: List<Int>, acc: Int, i: Int) [i < list.Count#()][i == list.Count#()] -> Int {\n\
             let _ = acc;\n\
             term i;\n\
         };\n\
         defn use_helper(list: List<Int>) -> Int {\n\
             term helper_loop(list, 0, 0);\n\
         };\n",
    )
    .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![TopLevel::Import(Import::literal(
            "mod.bv".to_string(),
            vec![("use_helper".to_string(), "use_helper".to_string())],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Transaction(t) if t.name.contains("helper_loop"))),
            "importing a defn must pull the helper txn it calls (transitive function dep); got: {:?}",
            result
                .iter()
                .filter_map(|i| match i {
                    TopLevel::Definition(d) => Some(d.name.clone()),
                    TopLevel::Transaction(t) => Some(t.name.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
    }

    /// 2026-09-09 (parity spike): a helper called ONLY from a `when` GUARD
    /// position must still be pulled by the transitive import closure. Before
    /// this fix `referenced_function_names` recursed into Guarded bodies but not
    /// the guard CONDITION, so `when value_ge_10(acc, b) { ... }` dropped the
    /// helper and the backend emitted an undefined `@value_ge_10`.
    #[test]
    fn test_named_import_pulls_guard_condition_deps() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod.bv"),
            "defn helper(x: Int) [x >= 0][term == true || term == false] -> Bool {\n\
             term x > 0;\n\
         };\n\
         defn use_helper(x: Int) -> Int {\n\
             when helper(x) {\n\
                 term 1;\n\
             };\n\
             term 0;\n\
         };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![TopLevel::Import(Import::literal(
            "mod.bv".to_string(),
            vec![("use_helper".to_string(), "use_helper".to_string())],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Definition(d) if d.name.contains("helper"))),
            "a defn called only from a when-guard condition must be pulled by the import closure; got: {:?}",
            result
                .iter()
                .filter_map(|i| match i {
                    TopLevel::Definition(d) => Some(d.name.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
    }

    /// 2026-08-09 (Phase 11, Slice 2): an `impl T` extends the type `T` — it does
    /// NOT declare it. `type Point` in a.bv + `impl Point` in b.bv, both imported,
    /// is a VALID cross-module coherence pair (§17.2); the impl must not collide
    /// with the type it targets.
    #[test]
    fn test_cross_module_impl_does_not_collide_with_target_type() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("ty.bv"), "type Point: Int;").unwrap();
        fs::write(
            dir.path().join("impl.bv"),
            "impl Point { defn origin() -> Int { term 0; }; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("ty.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal("impl.bv".to_string(), vec![])),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::Impl(imp) if imp.target == "Point")),
            "the impl must survive import (coherence pair)"
        );
        assert!(
            result
                .iter()
                .any(|i| matches!(i, TopLevel::TypeDef(t) if t.name == "Point")),
            "the type must survive import"
        );
    }

    /// 2026-08-09 (Phase 11, Slice 2): a `:` module alias resolves a name collision
    /// between two DIFFERENT modules exporting the same symbol (SPEC §7.2).
    /// 2026-09-26 (Wave 1 C4): RETIRED as a collision escape — the alias tag never
    /// renamed the inlined items ("no qualified access"), so differing aliases
    /// only silenced the old record while dedup silently dropped one `foo`
    /// (order-dependent winner — exactly the trap C4 closes; SPEC §7.2's escape
    /// list updated in the same commit). The escape that is real: selective
    /// rename (`{ Local: Exported }`) or an identical definition.
    #[test]
    fn test_module_alias_is_no_longer_a_collision_escape() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("m2.bv"), "defn foo -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        // `import a: "m1.bv"; import b: "m2.bv";` — both export `foo`; the tags
        // differ but the inlined names do not, so the collision is real.
        let mut a = Import::literal("m1.bv".to_string(), vec![]);
        a.alias = Some("a".to_string());
        let mut b = Import::literal("m2.bv".to_string(), vec![]);
        b.alias = Some("b".to_string());
        let items = vec![TopLevel::Import(a), TopLevel::Import(b)];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let err = resolver.resolve_imports(items, &src).unwrap_err();
        assert!(
            err.contains("conflicts") && err.contains("selective import"),
            "differing module aliases must not mask the collision: {err}"
        );
    }

    // ── Wave 1 C4: the pre-dedup collision gate (2026-09-26) ──────────

    /// Parse a root program — for tests whose ROOT items collide with
    /// imports, the pair class the retired `record_imported_names` never saw.
    fn parse_root(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("test root lexes");
        let mut p = crate::parser::Parser::new(tokens, src);
        p.parse_program().expect("test root parses")
    }

    #[test]
    fn module_provenance_requires_one_origin_per_item() {
        assert!(assert_origins_aligned(2, 2, "applying module provenance").is_ok());
        for lengths in [(1, 2), (2, 1)] {
            let error = assert_origins_aligned(lengths.0, lengths.1, "applying module provenance")
                .unwrap_err();
            assert!(error.contains("applying module provenance"));
        }
    }

    #[test]
    fn dedup_preserves_unkeyed_items_and_last_origins_in_source_order() {
        let items = parse_root(
            "const a: Int = 1; let x: Int = 2; const b: Int = 3; \
             const a: Int = 4; let x: Int = 5; const a: Int = 6;",
        );
        let origins = (0..6).map(Some).collect();
        let (items, origins) = dedup_items_with_origins(items, origins).unwrap();
        assert_eq!(origins, [Some(1), Some(2), Some(4), Some(5)]);
        let names: Vec<_> = items.iter().map(ImportResolver::item_name).collect();
        assert_eq!(names, [Some("x"), Some("b"), Some("x"), Some("a")]);
    }

    #[test]
    fn cached_identical_imports_still_conflict_after_one_source_changes() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("main.bv");
        let text = "const shared: Int = 4;";
        fs::write(dir.path().join("first.bv"), text).unwrap();
        let second = dir.path().join("second.bv");
        fs::write(&second, text).unwrap();
        let input = || parse_root("import \"./first.bv\"; import \"./second.bv\";");
        let mut cached = ImportResolver::new().with_parse_cache();
        for hits in [0, 2] {
            let items = cached.resolve_imports(input(), &root).unwrap();
            assert_eq!(cached.reused_modules(), hits);
            assert_eq!(
                items.iter().filter_map(item_name).collect::<Vec<_>>(),
                ["shared"]
            );
        }
        fs::write(second, "const shared: Int = 5;").unwrap();
        let error = cached.resolve_imports(input(), &root).unwrap_err();
        let fresh = ImportResolver::new()
            .resolve_imports(input(), &root)
            .unwrap_err();
        assert_eq!(error, fresh);
        assert!(
            error.contains("'shared' conflicts")
                && error.contains("first.bv")
                && error.contains("second.bv"),
            "{error}"
        );
    }

    /// Positional root-shadows-import is retired: a root defn and an
    /// imported defn sharing a key would have an order-dependent winner
    /// (SPEC 7.2: import order never changes meaning) — now a hard error
    /// naming both sides.
    #[test]
    fn test_root_import_collision_is_error() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        let root_src = "defn foo -> Int { term 9; };";
        let src = dir.path().join("main.bv");
        fs::write(&src, root_src).unwrap();
        let mut items = parse_root(root_src);
        items.push(TopLevel::Import(Import::literal(
            "m1.bv".to_string(),
            vec![],
        )));

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let err = resolver.resolve_imports(items, &src).unwrap_err();
        assert!(
            err.contains("conflicts") && err.contains("main file") && err.contains("'m1.bv'"),
            "the root-vs-import error must name both sides: {err}"
        );
    }

    /// The same rule spans dialects: a `.bv` and an `.ebv` module both
    /// exporting `foo` collide — origins differ, so the winner would depend
    /// on import order.
    #[test]
    fn test_collision_across_dialects_is_error() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("m2.ebv"), "defn foo -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("m1.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal("m2.ebv".to_string(), vec![])),
        ];

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let err = resolver.resolve_imports(items, &src).unwrap_err();
        assert!(
            err.contains("conflicts") && err.contains("'m1.bv'") && err.contains("'m2.ebv'"),
            "the cross-dialect error must name both modules: {err}"
        );
    }

    /// Identical definitions are the benign-duplicate escape: a root defn
    /// byte-identical to the imported one is not an order-dependent winner.
    #[test]
    fn test_identical_defs_benign() {
        let dir = TempDir::new().unwrap();
        let body = "defn foo -> Int { term 1; };";
        fs::write(dir.path().join("m1.bv"), body).unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, body).unwrap();
        let mut items = parse_root(body);
        items.push(TopLevel::Import(Import::literal(
            "m1.bv".to_string(),
            vec![],
        )));

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        let foos = result
            .iter()
            .filter(|t| matches!(t, TopLevel::Definition(d) if d.name == "foo"))
            .count();
        assert_eq!(
            foos, 1,
            "identical duplicates collapse to one: {} copies",
            foos
        );
    }

    /// A diamond (the same module imported twice) shares one origin — the
    /// gate must not mistake it for a conflict.
    #[test]
    fn test_diamond_import_benign() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal("m1.bv".to_string(), vec![])),
            TopLevel::Import(Import::literal("m1.bv".to_string(), vec![])),
        ];

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert_eq!(
            resolver
                .modules
                .iter()
                .filter(|m| m.specifier == "m1.bv")
                .count(),
            1,
            "one load, one record"
        );
        let foos = result
            .iter()
            .filter(|t| matches!(t, TopLevel::Definition(d) if d.name == "foo"))
            .count();
        assert_eq!(
            foos, 1,
            "the diamond collapses to one copy: {} copies",
            foos
        );
    }

    /// Selective rename is THE escape: moving the import's `foo` to a
    /// different local key removes the collision with the root defn.
    #[test]
    fn test_alias_resolves_collision() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        let root_src = "defn foo -> Int { term 9; };";
        let src = dir.path().join("main.bv");
        fs::write(&src, root_src).unwrap();
        let mut items = parse_root(root_src);
        items.push(TopLevel::Import(Import::literal(
            "m1.bv".to_string(),
            vec![("foo_local".to_string(), "foo".to_string())],
        )));

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|t| matches!(t, TopLevel::Definition(d) if d.name == "foo")),
            "the root defn survives"
        );
        assert!(
            result
                .iter()
                .any(|t| matches!(t, TopLevel::Definition(d) if d.name == "foo_local")),
            "the renamed import coexists"
        );
    }

    /// `impl` stays exempt: an impl EXTENDS its target type, it does not
    /// declare it (SPEC §17.2 coherence) — a root type + a module impl is a
    /// valid pair, not a collision.
    #[test]
    fn test_impls_stay_exempt() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("impl.bv"),
            "impl Point { defn origin() -> Int { term 0; }; };",
        )
        .unwrap();
        let root_src = "type Point: Int;";
        let src = dir.path().join("main.bv");
        fs::write(&src, root_src).unwrap();
        let mut items = parse_root(root_src);
        items.push(TopLevel::Import(Import::literal(
            "impl.bv".to_string(),
            vec![],
        )));

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        assert!(
            result
                .iter()
                .any(|t| matches!(t, TopLevel::TypeDef(td) if td.name == "Point")),
            "the root type survives"
        );
        assert!(
            result
                .iter()
                .any(|t| matches!(t, TopLevel::Impl(imp) if imp.target == "Point")),
            "the module impl coheres with it"
        );
    }

    /// 2026-08-09 (Phase 11, Slice 2): same-alias imports of the same exported
    /// name from DIFFERENT modules STILL collide (the alias is per-import).
    #[test]
    fn test_same_alias_still_collides() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m1.bv"), "defn foo -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("m2.bv"), "defn foo -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let mut a = Import::literal("m1.bv".to_string(), vec![]);
        a.alias = Some("a".to_string());
        let mut b = Import::literal("m2.bv".to_string(), vec![]);
        b.alias = Some("a".to_string()); // same tag → still a collision
        let items = vec![TopLevel::Import(a), TopLevel::Import(b)];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        assert!(
            resolver.resolve_imports(items, &src).is_err(),
            "two imports with the SAME alias must still collide"
        );
    }

    /// 2026-08-09 (Phase 11, Slice 2): resolution records the deterministic
    /// (specifier → resolved path) map (SPEC §7.1).
    #[test]
    fn test_resolved_paths_are_recorded() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("m.bv"), "defn foo -> Int { term 1; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![TopLevel::Import(Import::literal(
            "m.bv".to_string(),
            vec![],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        resolver.resolve_imports(items, &src).unwrap();
        assert_eq!(resolver.resolved_paths.len(), 1);
        assert_eq!(resolver.resolved_paths[0].0, "m.bv");
        assert!(
            resolver.resolved_paths[0].1.ends_with("m.bv"),
            "the record must map the specifier to its canonical path: {:?}",
            resolver.resolved_paths
        );
    }

    // ── Wave 1 C1: provenance tests (2026-09-25) ─────────────────────────

    /// Helper: the origin recorded for the named `defn` in the resolved items.
    fn definition_origin(
        items: &[TopLevel],
        origins: &[Option<u32>],
        name: &str,
    ) -> Option<Option<u32>> {
        items
            .iter()
            .zip(origins)
            .find(|(item, _)| matches!(item, TopLevel::Definition(d) if d.name == name))
            .map(|(_, origin)| *origin)
    }

    /// A→B→C: C's items must carry C's module id, not B's — provenance
    /// survives the two-level splice chain (each `resolve_imports_inner`
    /// level returns its own aligned origins that the parent splices).
    #[test]
    fn test_provenance_survives_two_level_chain() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod_c.bv"),
            "defn from_c -> Int { term 3; };",
        )
        .unwrap();
        fs::write(
            dir.path().join("mod_b.bv"),
            "import \"mod_c\";\ndefn from_b -> Int { term 2; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("mod_b", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();
        let origins = &resolver.item_origins;

        assert_eq!(result.len(), origins.len(), "origins must align with items");

        let origin_c = definition_origin(&result, origins, "from_c")
            .expect("from_c must be spliced into the result");
        let origin_b = definition_origin(&result, origins, "from_b")
            .expect("from_b must be spliced into the result");
        let id_c = origin_c.expect("imported items must carry a module id");
        let id_b = origin_b.expect("imported items must carry a module id");
        assert_ne!(id_c, id_b, "C's items must not be attributed to B");
        assert_eq!(resolver.modules[id_c as usize].specifier, "mod_c");
        assert!(
            resolver.modules[id_c as usize]
                .source_path
                .file_name()
                .unwrap()
                .eq("mod_c.bv"),
            "record points at C's file: {:?}",
            resolver.modules[id_c as usize].source_path
        );
        assert_eq!(resolver.modules[id_b as usize].specifier, "mod_b");
        assert_eq!(
            resolver.modules.len(),
            2,
            "root file is not a module; exactly B and C register"
        );
    }

    /// Root-file items carry `None` — provenance distinguishes "written here"
    /// from "imported from module id".
    #[test]
    fn test_provenance_root_items_are_none() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod_m.bv"),
            "defn imported_fn -> Int { term 1; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let root_src = "defn root_fn -> Int { term 0; };";
        let tokens = crate::lexer::tokenize(root_src).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root_src);
        let mut root_items = parser.parse_program().unwrap();
        root_items.push(TopLevel::Import(Import::literal(
            "mod_m".to_string(),
            vec![],
        )));

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(root_items, &src).unwrap();
        let origins = &resolver.item_origins;

        assert_eq!(
            definition_origin(&result, origins, "root_fn"),
            Some(None),
            "root-file items carry no module id"
        );
        let imported = definition_origin(&result, origins, "imported_fn")
            .expect("imported_fn must be spliced")
            .expect("imported items must carry a module id");
        assert_eq!(resolver.modules[imported as usize].specifier, "mod_m");
    }

    /// Diamond (X and Y both import C): the cached C loads ONCE (one module
    /// record) and both splice sites carry the SAME id. `let` statements have
    /// no dedup key, so both site copies survive into the final items — the
    /// only shape where "both sites, same id" is observable after dedup.
    #[test]
    fn test_provenance_cache_shared_origins() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod_c.bv"),
            "let shared_val: Int = 7;\ndefn from_c -> Int { term 3; };",
        )
        .unwrap();
        fs::write(
            dir.path().join("mod_x.bv"),
            "import \"mod_c\";\ndefn from_x -> Int { term 1; };",
        )
        .unwrap();
        fs::write(
            dir.path().join("mod_y.bv"),
            "import \"mod_c\";\ndefn from_y -> Int { term 2; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = vec![
            TopLevel::Import(Import::literal("mod_x".to_string(), vec![])),
            TopLevel::Import(Import::literal("mod_y".to_string(), vec![])),
        ];
        let result = resolver.resolve_imports(items, &src).unwrap();
        let origins = &resolver.item_origins;
        assert_eq!(result.len(), origins.len(), "origins must align with items");

        let shared_ids: Vec<u32> = result
        .iter()
        .zip(origins)
        .filter(|(item, _)| {
            matches!(item, TopLevel::Statement(s) if matches!(s.as_ref(), crate::ast::Statement::Let { name, .. } if name == "shared_val"))
        })
        .map(|(_, origin)| origin.expect("imported let must carry a module id"))
        .collect();
        assert_eq!(
            shared_ids.len(),
            2,
            "both diamond splice sites survive dedup (no dedup key for lets)"
        );
        assert_eq!(
            shared_ids[0], shared_ids[1],
            "cache hit must reuse the SAME module id at both sites"
        );

        let c_records = resolver
            .modules
            .iter()
            .filter(|m| m.specifier == "mod_c")
            .count();
        assert_eq!(c_records, 1, "cached module must register exactly once");

        let origin_c = definition_origin(&result, origins, "from_c")
            .expect("from_c spliced")
            .expect("imported defn carries id");
        assert_eq!(
            resolver.modules[origin_c as usize].specifier, "mod_c",
            "shared id must point at C"
        );
    }

    // ── Wave 1 C2: extension dispatch tests (2026-09-25) ─────────────────

    /// The real `.ebv` import candidate (item 3): an extension-less specifier
    /// resolves an `.ebv` file when no `.bv` sibling exists, and the module
    /// record classifies it as Electronics.
    #[test]
    fn test_ebv_module_imports() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("elec_mod.ebv"),
            "defn ebv_fn -> Int { term 1; };",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("elec_mod", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();

        assert!(
            definition_origin(&result, &resolver.item_origins, "ebv_fn").is_some(),
            "the .ebv module's defn must be spliced: {:?}",
            result
        );
        let record = resolver
            .modules
            .iter()
            .find(|m| m.specifier == "elec_mod")
            .expect("elec_mod registers a module record");
        assert_eq!(
            record.kind,
            Some(SourceKind::Electronics),
            "record classifies by resolved path: {:?}",
            record.source_path
        );
        assert!(
            record.source_path.ends_with("elec_mod.ebv"),
            "record points at the .ebv file: {:?}",
            record.source_path
        );
    }

    /// The diagnostic's promise is truthful (item 1): it names ONLY the
    /// extensions the search actually probes (`.bv`, `.ebv`) — no `.abv`,
    /// `.rbv`, or `.sbv` — and carries the concrete fix (house style).
    #[test]
    fn test_diagnostic_names_only_searched_exts() {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("ghost_mod", vec![]);
        let err = resolver.resolve_imports(items, &src).unwrap_err();

        assert!(
            err.contains(".{bv,ebv}") && err.contains("ghost_mod"),
            "error must name the searched extension set: {}",
            err
        );
        for unsearched in [".abv", ".rbv", ".sbv"] {
            assert!(
                !err.contains(unsearched),
                "error must not promise unsearched ext {}: {}",
                unsearched,
                err
            );
        }
        assert!(err.contains("Fix:"), "error must carry the fix: {}", err);
    }

    /// An explicit `.rbv` specifier imports the file, and only its Briev
    /// remainder parses — markup and style stay with the view pipeline.
    #[test]
    fn test_rbv_module_imports_briev_remainder() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("views.rbv"),
            "<view><div>ok</div></view>\n<style>.a{color:red;}</style>\n\
         defn rbv_fn -> Int { term 2; };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = vec![TopLevel::Import(Import::literal(
            "views.rbv".to_string(),
            vec![],
        ))];
        let result = resolver.resolve_imports(items, &src).unwrap();

        assert!(
            definition_origin(&result, &resolver.item_origins, "rbv_fn").is_some(),
            "the .rbv remainder's defn must be spliced: {:?}",
            result
        );
        let record = resolver
            .modules
            .iter()
            .find(|m| m.specifier == "views.rbv")
            .expect("views.rbv registers a module record");
        assert_eq!(record.kind, Some(SourceKind::Rendered));
    }

    /// Data dialects are not code imports (item 3's contract): an implicit
    /// specifier over a `.dbv` file is rejected with the explanation and the
    /// explicit-specifier fix (the `x.dbv` arm still loads data constants).
    #[test]
    fn test_dbv_import_rejected() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("registry_data.dbv"),
            "entry { kind: \"probe\" }",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("registry_data", vec![]);
        let err = resolver.resolve_imports(items, &src).unwrap_err();

        assert!(
            err.contains("data dialects are not code imports"),
            "error must state the data-dialect refusal: {}",
            err
        );
        assert!(
            err.contains("registry_data.dbv"),
            "error must point at the data file it found: {}",
            err
        );
        assert!(
            err.contains("import { name } from"),
            "error must carry the explicit data-import fix: {}",
            err
        );
    }

    // ── Wave 1 C3: per-module dialect preludes ─────────────────────────

    /// An imported `.ebv` module runs the electronics prelude (the
    /// `config/targets.dbvl` row `.ebv → prelude-electronics`): its
    /// prelude-inserted `Import$("std/electronics.bv")` resolves and splices,
    /// proven by the stdlib module record, a spliced typedef, and the typedef's
    /// origin attributing to that record.
    #[test]
    fn test_ebv_import_gets_electronics_prelude() {
        let dir = TempDir::new().unwrap();
        link_repo_lib(&dir);
        // Typedef anchor — prelude-electronics' no-import fallback (E14a gate).
        fs::write(dir.path().join("elec_mod.ebv"), "type Probe { x: Int };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        resolver.plugin_factory = Some(default_factory());
        let items = import_program("elec_mod", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();

        let std_id = resolver
            .modules
            .iter()
            .position(|m| m.specifier == "std/electronics.bv")
            .unwrap_or_else(|| {
                panic!(
                    "module prelude must load std/electronics.bv: {:?}",
                    resolver
                        .modules
                        .iter()
                        .map(|m| &m.specifier)
                        .collect::<Vec<_>>()
                )
            }) as u32;
        assert!(
            resolver.modules[std_id as usize].kind.is_some(),
            "the stdlib record is file-backed and classifies: {:?}",
            resolver.modules[std_id as usize].source_path
        );
        let volt = result
            .iter()
            .position(|t| matches!(t, TopLevel::TypeDef(td) if td.name == "Volt"))
            .expect("std/electronics.bv items must splice into the program");
        assert_eq!(
            resolver.item_origins[volt],
            Some(std_id),
            "the spliced typedef carries the stdlib module's origin"
        );
    }

    /// An imported `.bv` module runs the native prelude (targets.dbvl
    /// `.bv → prelude-native …`): its import anchor triggers the std bundle
    /// splice — proven by the `std/io.bv` module record — while the module's
    /// OWN import still resolves.
    #[test]
    fn test_bv_import_gets_native_prelude() {
        let dir = TempDir::new().unwrap();
        link_repo_lib(&dir);
        fs::write(dir.path().join("dep.bv"), "defn dep_fn -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("mod.bv"), "import \"dep\";").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new().with_parse_cache();
        resolver.add_search_path(dir.path().to_path_buf());
        resolver
            .resolve_imports(import_program("mod", vec![]), &src)
            .unwrap();
        assert_eq!(resolver.modules.len(), 2);
        resolver.plugin_factory = Some(default_factory());
        let items = import_program("mod", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();

        assert_eq!(resolver.reused_modules(), 2);
        assert!(
            resolver.modules.iter().any(|m| m.specifier == "std/io.bv"),
            "native prelude's std bundle must load: {:?}",
            resolver
                .modules
                .iter()
                .map(|m| &m.specifier)
                .collect::<Vec<_>>()
        );
        assert!(
            definition_origin(&result, &resolver.item_origins, "dep_fn").is_some(),
            "the module's own import must still resolve: {:?}",
            result
        );
    }

    /// Diamond safety: two `.ebv` modules each trigger the electronics
    /// prelude — the stdlib module loads ONCE (one record, cache-shared) and
    /// its items survive dedup exactly once; both modules' own typedefs stay.
    #[test]
    fn test_prelude_not_double_spliced() {
        let dir = TempDir::new().unwrap();
        link_repo_lib(&dir);
        fs::write(dir.path().join("elec_a.ebv"), "type FooA { x: Int };").unwrap();
        fs::write(dir.path().join("elec_b.ebv"), "type FooB { x: Int };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        resolver.plugin_factory = Some(default_factory());
        let items = vec![
            TopLevel::Import(Import::literal("elec_a", vec![])),
            TopLevel::Import(Import::literal("elec_b", vec![])),
        ];
        let result = resolver.resolve_imports(items, &src).unwrap();

        let std_recs = resolver
            .modules
            .iter()
            .filter(|m| m.specifier == "std/electronics.bv")
            .count();
        assert_eq!(std_recs, 1, "one load, one record: {:?}", resolver.modules);
        let volts = result
            .iter()
            .filter(|t| matches!(t, TopLevel::TypeDef(td) if td.name == "Volt"))
            .count();
        assert_eq!(
            volts, 1,
            "std items dedup to a single copy: {} copies",
            volts
        );
        for name in ["FooA", "FooB"] {
            assert!(
                result
                    .iter()
                    .any(|t| matches!(t, TopLevel::TypeDef(td) if td.name == name)),
                "module {}'s own typedef must survive: {:?}",
                name,
                result
            );
        }
    }

    /// Regression guard for the C3 gate: with NO factory (library mode,
    /// pre-C3 callers) an `.ebv` module parses plain — no stdlib record, no
    /// spliced stdlib items — while its own items still splice.
    #[test]
    fn test_no_plugin_factory_is_todays_behavior() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("elec_mod.ebv"), "type Probe { x: Int };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let items = import_program("elec_mod", vec![]);
        let result = resolver.resolve_imports(items, &src).unwrap();

        assert!(
            !resolver
                .modules
                .iter()
                .any(|m| m.specifier.starts_with("std/")),
            "no prelude ran without a factory: {:?}",
            resolver.modules
        );
        assert!(
            result
                .iter()
                .any(|t| matches!(t, TopLevel::TypeDef(td) if td.name == "Probe")),
            "the module's own typedef must splice: {:?}",
            result
        );
    }

    // ── Wave 1 C5: the .rbv → .bv declared edge ───────────────────────

    /// The `.rbv` → `.bv` edge (interop plan row 1) is DECLARED, not derived:
    /// a view is a binding surface onto the .bv spine. The corpus example
    /// (`examples/view-bind-edge.rbv`) exercises both directions — a READ
    /// binding (`b-text` observes the root signal) and a WRITE-routed
    /// binding (`b-bind` routes to the unique user-writer txn) — and must
    /// pass the same frontend check the conformance sweep runs: the .rbv's
    /// Briev remainder parses, the write binding's target stays live for the
    /// txn's write + flush, and the single-writer route resolves.
    #[test]
    fn test_rbv_edge_declared_surface() {
        let example = "examples/view-bind-edge.rbv";
        let src = std::fs::read_to_string(example)
            .unwrap_or_else(|e| panic!("missing corpus example {example}: {e}"));
        crate::pipeline::check_source_for(example, &src, None)
            .unwrap_or_else(|e| panic!("{example} failed the declared-edge check: {e}"));
    }

    // ── Wave 2 C0: the die substrate ──────────────────────────────────

    /// The `.sbv` substrate (bridge design record, Layer 0): a die's
    /// file-scope bare `let`s ARE the boundary pins, typed by the stdlib
    /// pin classes. Two things must hold: the `.sbv` prelude provides
    /// `std/electronics.bv` WITHOUT an explicit import (the prelude's
    /// state-anchored fallback — the pre-2026-09-27 anchor referenced
    /// `std/hardware.bv`, a file that has never existed, so every `.sbv`
    /// with an import failed resolution), and bare pin-class fields
    /// typecheck as ordinary state declarations.
    #[test]
    fn test_sbv_die_boundary_fields_check() {
        let example = "examples/silicon/sensor_die.sbv";
        let src = std::fs::read_to_string(example)
            .unwrap_or_else(|e| panic!("missing corpus example {example}: {e}"));
        crate::pipeline::check_source_for(example, &src, None)
            .unwrap_or_else(|e| panic!("{example} failed the die-substrate check: {e}"));
    }

    // ── Wave 2 C1: Layer 0 projection ─────────────────────────────────

    /// The graft pattern (bridge design record §"The graft pattern", user
    /// decision 2026-09-27): an imported `.sbv` grafts its file-scope
    /// declarations LIKE ANY MODULE — the boundary fields splice as shared
    /// program state — PLUS the synthesized component whose pins are those
    /// same fields (identity, not a bridge). For the fixture: one
    /// `SensorDie` component (12 pins: sda, scl, gpio[0..7], vdd, gnd —
    /// E11 element-wise expansion, consecutive high-water numbers) and the
    /// five fields as bare state. Resolver-level tests run without the
    /// plugin factory, so the die's prelude is inert here; in a real board
    /// it splices `std/electronics.bv` transitively (the graft pattern's
    /// free consequence).
    #[test]
    fn test_sbv_import_projects_component() {
        let dir = TempDir::new().unwrap();
        let fixture = std::fs::read_to_string("examples/silicon/sensor_die.sbv")
            .expect("die fixture present");
        fs::write(dir.path().join("sensor_die.sbv"), fixture).unwrap();
        let src = dir.path().join("main.ebv");
        fs::write(&src, "").unwrap();

        let items = import_program("sensor_die.sbv", vec![]);
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();

        let mut field_names: Vec<&str> = result
            .iter()
            .filter_map(|i| match i {
                TopLevel::Statement(s) => match s.as_ref() {
                    crate::ast::Statement::Let { name, .. } => Some(name.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        field_names.sort_unstable();
        assert_eq!(
            field_names,
            ["gnd", "gpio", "scl", "sda", "vdd"],
            "boundary fields splice as shared program state (Layer 1)"
        );
        let components: Vec<&crate::ast::top::TypeDef> = result
            .iter()
            .filter_map(|i| match i {
                TopLevel::TypeDef(t) if t.name == "SensorDie" => Some(t.as_ref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            components.len(),
            1,
            "exactly one projected component: {:?}",
            result
                .iter()
                .filter_map(ImportResolver::item_name)
                .collect::<Vec<_>>()
        );
        let pins: Vec<(String, u64, Option<&str>)> = components[0]
            .body
            .pins
            .iter()
            .map(|p| (p.name.clone(), p.number, p.class_ref.as_deref()))
            .collect();
        let mut expected: Vec<(String, u64, Option<&str>)> = vec![
            ("sda".into(), 1, Some("IoOd")),
            ("scl".into(), 2, Some("Out")),
        ];
        for i in 0..8u64 {
            expected.push((format!("gpio[{i}]"), 3 + i, Some("Io")));
        }
        expected.push(("vdd".into(), 11, Some("Power")));
        expected.push(("gnd".into(), 12, Some("Ground")));
        assert_eq!(pins, expected, "pins = fields, E11 expansion, classes kept");
        assert_eq!(
            result.len(),
            6,
            "the fixture grafts exactly its component + five fields: {:?}",
            result
                .iter()
                .filter_map(ImportResolver::item_name)
                .collect::<Vec<_>>()
        );
    }

    /// Structural encapsulation (design record; graft pattern): file-scope
    /// = package boundary — everything at file scope grafts (component,
    /// fields, types, defns, containers); anything NESTED is internal
    /// hierarchy and never projects as a pin. Requires member `let` to
    /// parse (obj bodies accept it since this wave). Also root-checks the
    /// die: a nested-let die must pass the ordinary die check (the
    /// typechecker ignores non-callable members).
    #[test]
    fn test_die_internal_items_never_project() {
        let dir = TempDir::new().unwrap();
        let die = "type Internal : Bits { spec MaxBits: 8; };\n\
                   defn helper -> Int { term 1; };\n\
                   let sda: IoOd;\n\
                   obj DieInner {\n\
                       let scratch: Int;\n\
                       defn hidden -> Int { term 1; };\n\
                   };\n";
        fs::write(dir.path().join("inner_die.sbv"), die).unwrap();
        let src = dir.path().join("main.ebv");
        fs::write(&src, "").unwrap();

        let items = import_program("inner_die.sbv", vec![]);
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();

        let names: Vec<&str> = result
            .iter()
            .filter_map(ImportResolver::item_name)
            .collect();
        for grafted in ["InnerDie", "Internal", "helper", "sda", "DieInner"] {
            assert!(
                names.contains(&grafted),
                "file-scope '{grafted}' grafts (package boundary): {names:?}"
            );
        }
        for internal in ["scratch", "hidden"] {
            assert!(
                !names.contains(&internal),
                "nested '{internal}' never reaches the board: {names:?}"
            );
        }
        let obj = result
            .iter()
            .find_map(|i| match i {
                TopLevel::TypeDef(t) if t.name == "DieInner" => Some(t.as_ref()),
                _ => None,
            })
            .expect("DieInner grafts as a container");
        assert!(
            obj.body.members.iter().any(|m| matches!(
                m,
                TopLevel::Statement(s) if matches!(s.as_ref(), crate::ast::Statement::Let { name, .. } if name == "scratch")
            )),
            "the internal net lives in the container body, parseable"
        );
        let component = result
            .iter()
            .find_map(|i| match i {
                TopLevel::TypeDef(t) if t.name == "InnerDie" => Some(t.as_ref()),
                _ => None,
            })
            .unwrap();
        let pin_names: Vec<&str> = component
            .body
            .pins
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(pin_names, ["sda"], "only the file-scope field projects");

        // Root check: the same die as a standalone file passes the ordinary
        // die check with its nested-let internals (typechecker-safe). The
        // root prelude resolves std/electronics.bv through lib/ under the
        // source dir — symlink the repo lib/ into the fixture dir.
        link_repo_lib(&dir);
        crate::pipeline::check_source_for(
            &dir.path().join("inner_die.sbv").to_string_lossy(),
            die,
            None,
        )
        .unwrap_or_else(|e| panic!("nested-let die failed the root check: {e}"));
    }

    /// The C4 rename escape works for STATE items (graft pattern
    /// prerequisite): `import { Local: Exported }` on a top-level let
    /// renames the spliced binding. `rename_item` silently no-opped
    /// Statement items before this wave, leaving a die-field/board-let
    /// collision unescapable.
    #[test]
    fn test_rename_top_level_state_item() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("state_mod.bv"), "let counter: Int;\n").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = vec![TopLevel::Import(Import::literal(
            "state_mod.bv",
            vec![("c2".to_string(), "counter".to_string())],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();

        let names: Vec<&str> = result
            .iter()
            .filter_map(ImportResolver::item_name)
            .collect();
        assert!(
            names.contains(&"c2") && !names.contains(&"counter"),
            "renamed state binds the local name: {names:?}"
        );
    }

    #[test]
    fn named_import_keeps_module_state_read_by_kept_defn() {
        // 2026-10-15 (state closure): a module's top-level `let` that a KEPT
        // `out defn` reads must survive the import filter, else the defn body
        // loses the variable at splice ("undefined variable"). This is the
        // rand.bv shape: `let rand_state` read/written by seed_rand/rand_u64,
        // imported by name.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("stateful.bv"),
            "let count: Int = 0;\nout defn get() -> Int { term count; };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = import_program("stateful.bv", vec!["get".to_string()]);
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();

        let names: Vec<&str> = result
            .iter()
            .filter_map(ImportResolver::item_name)
            .collect();
        assert!(
            names.contains(&"get"),
            "the named import keeps the defn: {names:?}"
        );
        assert!(
            names.iter().any(|name| name.contains("count")),
            "module state read by a kept defn must be pulled in by the \
             state-closure pass: {names:?}"
        );
    }

    #[test]
    fn newly_reached_module_contributes_trait_default_dependencies() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("inner.bv"),
            "trait Tag { defn tag(s: Self) -> Int { term tagValue(); }; };
             defn tagValue() -> Int { term 42; };
             defn helper() -> Int { term 0; };",
        )
        .unwrap();
        fs::write(
            dir.path().join("outer.bv"),
            "import \"./inner.bv\"; defn exposed() -> Int { term helper(); };",
        )
        .unwrap();
        let mut resolver = ImportResolver::new();
        let input = import_program("./outer.bv", vec!["exposed".into()]);
        let items = resolver
            .resolve_imports(input, &dir.path().join("main.bv"))
            .unwrap();
        let names = source_names(&items);
        assert_eq!(names, ["Tag", "tagValue", "helper", "exposed"]);
        let origins = &resolver.item_origins;
        assert!(origins[0].is_some());
        assert_eq!(origins[..3], [origins[0]; 3]);
        assert_ne!(origins[0], origins[3]);
    }

    fn source_names(items: &[TopLevel]) -> Vec<String> {
        let aliases = PublicAliases::new();
        items
            .iter()
            .filter_map(ImportResolver::item_name)
            .map(|name| ImportResolver::original_item_name(name, None, &aliases))
            .collect()
    }

    #[test]
    fn selective_cycle_keeps_late_state_and_excludes_unrelated_declarations() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("main.bv");
        fs::write(
            dir.path().join("cycle.bv"),
            "const terminalValue: Int = 7;
             defn unrelated() -> Int { term 8; };
             defn rightSide() -> Int { term leftSide() + terminalValue; };
             defn leftSide() -> Int { term rightSide(); };
             defn exposed() -> Int { term leftSide(); };",
        )
        .unwrap();
        let mut resolver = ImportResolver::new().with_parse_cache();
        for hits in [0, 1] {
            let input = import_program("./cycle.bv", vec!["exposed".into()]);
            let items = resolver.resolve_imports(input, &root).unwrap();
            assert_eq!(resolver.reused_modules(), hits);
            let names = source_names(&items);
            assert_eq!(names, ["terminalValue", "rightSide", "leftSide", "exposed"]);
            assert_eq!(resolver.item_origins, [Some(0); 4]);
        }
    }

    #[test]
    fn named_import_keeps_consts_read_by_kept_trait_defaults() {
        // 2026-11-13 (stdlib constants): a trait DEFAULT body reads the
        // module's own const import (`& U8_MAX` inside `put_u32_be`). The
        // trait item is reachable only through `retain_module_traits`, so
        // retention must run inside the closure fixpoint — running it after
        // the loop dropped the const and the typechecker saw
        // `undefined variable 'U8_MAX'` in every named-import unit.
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("wire.bv"),
            "import { U8_MAX } from \"./dep.bv\";\n\
             const LIMIT: Int = 100;\n\
             trait Sink { defn put(s: Self, v: Int) -> Self { term put_raw(s, v & U8_MAX); }; };\n\
             defn put_raw(s: Int, v: Int) -> Int { term v; };\n",
        )
        .unwrap();
        fs::write(dir.path().join("dep.bv"), "const U8_MAX: Int = 255;\n").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();

        let items = vec![TopLevel::Import(Import::literal(
            "wire.bv",
            vec![("put_raw".to_string(), "put_raw".to_string())],
        ))];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();

        let names: Vec<&str> = result
            .iter()
            .filter_map(ImportResolver::item_name)
            .collect();
        assert!(
            names.contains(&"put_raw"),
            "the named defn is kept: {names:?}"
        );
        assert!(
            names.iter().any(|name| name.contains("U8_MAX")),
            "a const read by a retained trait default must ride the closure: {names:?}"
        );
    }

    /// C5 module scope: an unselected module state cell receives a
    /// distinct, compiler-private owner identity, while exported controller
    /// transactions keep their public names. The importer can call the
    /// controllers but cannot name either module's private state.
    #[test]
    fn module_private_state_is_owner_qualified_and_controller_public() {
        let dir = TempDir::new().unwrap();
        let module = |name: &str| {
            format!(
                "let count: Int = 0;\n                 txn bump(next: Int) [true][count == next] {{ count = next; term; }};\n                 defn read_{name}() -> Int [true][term == count] {{ term count; }};\n"
            )
        };
        fs::write(dir.path().join("a.bv"), module("a")).unwrap();
        fs::write(dir.path().join("b.bv"), module("b")).unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { bump, read_a } from \"./a.bv\";\n                    import { bump_b: bump, read_b } from \"./b.bv\";\n                    test module_controllers { expect read_a() == 0 && read_b() == 0; };\n";
        fs::write(&src, root).unwrap();

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let root_items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(root_items, &src).unwrap();

        let names: Vec<String> = result
            .iter()
            .filter_map(|item| ImportResolver::item_name(item).map(str::to_string))
            .collect();
        let state_names: Vec<&String> =
            names.iter().filter(|name| name.contains("count")).collect();
        assert_eq!(
            state_names.len(),
            2,
            "each module keeps its own count state: {names:?}"
        );
        assert!(
            state_names.iter().all(|name| is_private_symbol(name)),
            "unselected module state must be compiler-private: {state_names:?}"
        );
        assert_ne!(
            state_names[0], state_names[1],
            "module owners must not collide"
        );
        assert!(
            !names.iter().any(|name| name == "count"),
            "private state must not leak publicly"
        );
        assert!(
            names.iter().any(|name| name == "bump"),
            "module A controller stays public"
        );
        assert!(
            names.iter().any(|name| name == "bump_b"),
            "module B controller is renamed"
        );
        assert!(
            names.iter().any(|name| name == "read_a"),
            "module A reader stays public"
        );
        assert!(
            names.iter().any(|name| name == "read_b"),
            "module B reader stays public"
        );
    }

    fn resolve_temp_module(
        dir: &TempDir,
        module_source: &str,
        root_source: &str,
    ) -> Result<Vec<TopLevel>, String> {
        let module_path = dir.path().join("a.bv");
        fs::write(&module_path, module_source).unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, root_source).unwrap();
        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root_source).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root_source);
        let root_items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        resolver.resolve_imports(root_items, &src)
    }

    #[test]
    fn module_exported_controllers_must_be_unique_per_private_state() {
        let dir = TempDir::new().unwrap();
        let module = "let count: Int = 0;\n\
                      export txn bump_a(next: Int) [true][count == next] { count = next; term; };\n\
                      export txn bump_b(next: Int) [true][count == next] { count = next; term; };\n";
        let root = "import { bump_a } from \"./a.bv\";\n\
                    test module_controller { expect bump_a(1) == 0; };\n";
        let err = resolve_temp_module(&dir, module, root)
            .expect_err("two exported controllers over one private state must fail");
        assert!(err.contains("module './a.bv'"), "{err}");
        assert!(err.contains("private state 'count'"), "{err}");
        assert!(err.contains("bump_a") && err.contains("bump_b"), "{err}");
    }

    #[test]
    fn exported_controllers_may_manage_distinct_private_states_or_exported_state() {
        let dir = TempDir::new().unwrap();
        let module = "let left: Int = 0;\n\
                      let right: Int = 0;\n\
                      export txn set_left(next: Int) [true][left == next] { left = next; term; };\n\
                      export txn set_right(next: Int) [true][right == next] { right = next; term; };\n";
        let root = "import { set_left, set_right } from \"./a.bv\";\n\
                    test module_controllers { expect set_left(1) == 0 && set_right(2) == 0; };\n";
        resolve_temp_module(&dir, module, root)
            .expect("one controller per private state is allowed");

        let dir = TempDir::new().unwrap();
        let shared = "export let count: Int = 0;\n\
                      export txn bump_a(next: Int) [true][count == next] { count = next; term; };\n\
                      export txn bump_b(next: Int) [true][count == next] { count = next; term; };\n";
        let root = "import { bump_a, bump_b } from \"./a.bv\";\n\
                    test shared_cell { expect bump_a(1) == 0 && bump_b(2) == 0; };\n";
        resolve_temp_module(&dir, shared, root)
            .expect("explicitly exported shared state is not a private controller cell");
    }

    /// 2026-12-18 (#307): two modules may each keep a private helper with the
    /// same source name. Selective imports request only the public callers;
    /// the helpers receive different origin-qualified identities and each
    /// caller is rewritten to its own helper.
    #[test]
    fn private_helpers_with_same_name_get_distinct_module_identities() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("a.bv"),
            "defn oneError(value: Int) -> Int { term value + 1; };\n\
             defn useA() -> Int { term oneError(1); };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("b.bv"),
            "defn oneError(value: Int) -> Int { term value + 2; };\n\
             defn useB() -> Int { term oneError(1); };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { useA } from \"./a.bv\";\n\
                    import { useB } from \"./b.bv\";\n\
                    test shared_root { expect useA() == 2 && useB() == 3; };\n";
        fs::write(&src, root).unwrap();

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let root_items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(root_items, &src).unwrap();

        let helper_names: Vec<&str> = result
            .iter()
            .filter_map(|item| match item {
                TopLevel::Definition(d) if d.name.contains("oneError") => Some(d.name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            helper_names.len(),
            2,
            "both private helpers must survive with distinct identities: {helper_names:?}"
        );
        assert_ne!(helper_names[0], helper_names[1]);

        fn first_call(defn: &crate::ast::Definition) -> Option<&str> {
            let crate::ast::Statement::Term(Some(crate::ast::Expr::Call(name, _, _))) =
                defn.body.first()?
            else {
                return None;
            };
            Some(name.as_str())
        }
        fn add_constant(defn: &crate::ast::Definition) -> Option<i64> {
            let crate::ast::Statement::Term(Some(crate::ast::Expr::BinaryOp(
                crate::ast::BinaryOpKind::Add,
                _,
                rhs,
            ))) = defn.body.first()?
            else {
                return None;
            };
            match rhs.as_ref() {
                crate::ast::Expr::Decimal(value) => Some(*value),
                _ => None,
            }
        }
        let defn = |name: &str| {
            result
                .iter()
                .find_map(|item| match item {
                    TopLevel::Definition(d) if d.name == name => Some(d),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{name} must survive the selective import"))
        };
        let call_a = first_call(defn("useA")).expect("useA calls a helper");
        let call_b = first_call(defn("useB")).expect("useB calls a helper");
        assert_ne!(
            call_a, call_b,
            "each caller must use its own private helper"
        );
        assert_eq!(
            add_constant(defn(call_a)),
            Some(1),
            "useA reaches a.bv's helper"
        );
        assert_eq!(
            add_constant(defn(call_b)),
            Some(2),
            "useB reaches b.bv's helper"
        );
    }

    /// 2026-12-18 (#307): explicit public imports of the same name still use
    /// the existing conflict rule. Private identity must not hide a real
    /// ambiguity the author asked for.
    #[test]
    fn public_imports_with_same_name_still_conflict() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a.bv"), "defn shared() -> Int { term 1; };").unwrap();
        fs::write(dir.path().join("b.bv"), "defn shared() -> Int { term 2; };").unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal(
                "a.bv".to_string(),
                vec![("shared".to_string(), "shared".to_string())],
            )),
            TopLevel::Import(Import::literal(
                "b.bv".to_string(),
                vec![("shared".to_string(), "shared".to_string())],
            )),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let err = resolver.resolve_imports(items, &src).unwrap_err();
        assert!(
            err.contains("conflicts") && err.contains("selective import"),
            "public same-name imports must still conflict: {err}"
        );
    }

    /// 2026-12-18 (#307): two callers pulling the same shared dependency from
    /// one origin must converge on one private identity (and dedup to one
    /// declaration), so module state cannot silently split.
    #[test]
    fn shared_private_dependency_converges_across_importers() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("c.bv"),
            "defn shared(value: Int) -> Int { term value + 1; };\n",
        )
        .unwrap();
        for (name, call) in [("a.bv", "useA"), ("b.bv", "useB")] {
            fs::write(
                dir.path().join(name),
                format!(
                    "import {{ shared }} from \"./c.bv\";\n\
                     defn {call}() -> Int {{ term shared(1); }};\n"
                ),
            )
            .unwrap();
        }
        let src = dir.path().join("main.bv");
        let root = "import { useA } from \"./a.bv\";\n\
                    import { useB } from \"./b.bv\";\n\
                    test shared_dep { expect useA() == 2 && useB() == 2; };\n";
        fs::write(&src, root).unwrap();

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        let shared: Vec<&str> = result
            .iter()
            .filter_map(|item| match item {
                TopLevel::Definition(d) if d.name.contains("shared") => Some(d.name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            shared.len(),
            1,
            "same-origin private dependency must dedup to one declaration: {shared:?}"
        );
        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("shared private dependency must typecheck: {e}"));
    }

    /// A parameter or local with the same spelling as a private dependency is
    /// a shadowing binding and must not be alpha-renamed.
    #[test]
    fn private_rewrite_respects_local_shadowing() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod.bv"),
            "defn helper(value: Int) -> Int { term value; };\n\
             defn call(helper: Int) -> Int { let local: Int = helper; term local; };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { call } from \"./mod.bv\";\ntest shadow { expect call(7) == 7; };\n";
        fs::write(&src, root).unwrap();
        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("shadowed private name must typecheck: {e}"));
    }

    /// Private dependencies are not limited to callables: a private type and
    /// constant pulled by a selected function receive the same origin-local
    /// identity and every use site in the selected item is rewritten.
    #[test]
    fn private_type_and_constant_are_rewritten_with_the_helper_closure() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("mod.bv"),
            "struct Hidden { v: Int; };\n\
             const OFFSET: Int = 10;\n\
             defn useH(x: Int) -> Int {\n\
                 let h: Hidden = Hidden { v: x };\n\
                 term h.v + OFFSET;\n\
             };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { useH } from \"./mod.bv\";\ntest hidden { expect useH(2) == 12; };\n";
        fs::write(&src, root).unwrap();
        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("private type/constant must typecheck: {e}"));

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let resolved = resolver.resolve_imports(items, &src).unwrap();
        assert!(resolved.iter().any(
            |i| matches!(i, TopLevel::StaticStruct(s) if s.name.starts_with("BrievPrivateM"))
        ));
        assert!(resolved.iter().any(|i| matches!(
            i,
            TopLevel::Constant(c)
                if c.name.starts_with("__briev_private_m")
                    || c.name.starts_with("BrievPrivateM")
        )));
    }

    /// Import order changes module ids but must not change which helper each
    /// caller reaches.
    #[test]
    fn private_helper_binding_is_import_order_independent() {
        fn resolve_reversed(reversed: bool) -> ((String, i64), (String, i64)) {
            let dir = TempDir::new().unwrap();
            fs::write(
                dir.path().join("a.bv"),
                "defn oneError(value: Int) -> Int { term value + 1; };\n\
                 defn useA() -> Int { term oneError(1); };\n",
            )
            .unwrap();
            fs::write(
                dir.path().join("b.bv"),
                "defn oneError(value: Int) -> Int { term value + 2; };\n\
                 defn useB() -> Int { term oneError(1); };\n",
            )
            .unwrap();
            let src = dir.path().join("main.bv");
            let root_a = "import { useA } from \"./a.bv\";";
            let root_b = "import { useB } from \"./b.bv\";";
            let root = if reversed {
                format!("{root_b}\n{root_a}\n")
            } else {
                format!("{root_a}\n{root_b}\n")
            };
            fs::write(&src, &root).unwrap();
            let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), &root).unwrap();
            let mut parser = crate::parser::Parser::new(tokens, &root);
            let items = parser.parse_program().unwrap();
            let mut resolver = ImportResolver::new();
            resolver.add_search_path(dir.path().to_path_buf());
            let result = resolver.resolve_imports(items, &src).unwrap();
            let defn = |name: &str| {
                result
                    .iter()
                    .find_map(|item| match item {
                        TopLevel::Definition(d) if d.name == name => Some(d),
                        _ => None,
                    })
                    .unwrap()
            };
            let call = |caller: &str| match defn(caller).body.first() {
                Some(crate::ast::Statement::Term(Some(crate::ast::Expr::Call(n, _, _)))) => {
                    n.clone()
                }
                _ => panic!("{caller} must call a helper"),
            };
            let constant = |helper: &str| match defn(helper).body.first() {
                Some(crate::ast::Statement::Term(Some(crate::ast::Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    _,
                    rhs,
                )))) => match rhs.as_ref() {
                    crate::ast::Expr::Decimal(v) => *v,
                    _ => panic!("helper must add a literal"),
                },
                _ => panic!("{helper} must add a literal"),
            };
            let a = call("useA");
            let b = call("useB");
            ((a.clone(), constant(&a)), (b.clone(), constant(&b)))
        }

        for reversed in [false, true] {
            let ((a_name, a_const), (b_name, b_const)) = resolve_reversed(reversed);
            assert_ne!(a_name, b_name);
            assert_eq!(
                a_const, 1,
                "useA must reach a.bv's helper (reversed={reversed})"
            );
            assert_eq!(
                b_const, 2,
                "useB must reach b.bv's helper (reversed={reversed})"
            );
        }
    }

    /// A dependency both publicly imported by the root and privately pulled by
    /// another module must coalesce back to one declaration, so module state
    /// has exactly one copy.
    #[test]
    fn public_and_private_copies_of_same_origin_coalesce() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("c.bv"),
            "let shared_state: Int = 10;\n\
             defn bump() -> Int { shared_state = shared_state + 1; term shared_state; };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("a.bv"),
            "import { bump } from \"./c.bv\";\n\
             defn useBump() -> Int { term bump(); };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { bump, shared_state } from \"./c.bv\";\n\
                    import { useBump } from \"./a.bv\";\n\
                    test one_state { expect bump() == 11 && shared_state == 11 && useBump() == 12; };\n";
        fs::write(&src, root).unwrap();

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        let count_named = |wanted: &str| {
            result
                .iter()
                .filter(|item| ImportResolver::item_name(item) == Some(wanted))
                .count()
        };
        assert_eq!(count_named("shared_state"), 1, "state must not split");
        assert_eq!(count_named("bump"), 1, "public helper must not duplicate");
        let use_bump = result
            .iter()
            .find_map(|item| match item {
                TopLevel::Definition(d) if d.name == "useBump" => Some(d),
                _ => None,
            })
            .expect("useBump");
        match use_bump.body.first() {
            Some(crate::ast::Statement::Term(Some(crate::ast::Expr::Call(name, _, _)))) => {
                assert_eq!(
                    name, "bump",
                    "the private call must coalesce to the public name"
                );
            }
            other => panic!("expected useBump call, got {other:?}"),
        }
    }

    /// Selective public renames still share one identity with the private
    /// copy pulled through another module.
    #[test]
    fn aliased_public_import_coalesces_with_private_dependency() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("c.bv"),
            "let shared_state: Int = 10;\n\
             defn bump() -> Int { shared_state = shared_state + 1; term shared_state; };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("a.bv"),
            "import { bump } from \"./c.bv\";\n\
             defn useBump() -> Int { term bump(); };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { MyBump: bump, MyState: shared_state } from \"./c.bv\";\n\
                    import { useBump } from \"./a.bv\";\n";
        fs::write(&src, root).unwrap();

        let tokens = crate::pipeline::lex_for_path(&src.to_string_lossy(), root).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, root);
        let items = parser.parse_program().unwrap();
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver.resolve_imports(items, &src).unwrap();
        let count_named = |wanted: &str| {
            result
                .iter()
                .filter(|item| ImportResolver::item_name(item) == Some(wanted))
                .count()
        };
        assert_eq!(count_named("MyState"), 1);
        assert_eq!(count_named("MyBump"), 1);
        assert_eq!(
            result
                .iter()
                .filter(|item| ImportResolver::item_name(item).map_or(false, is_private_symbol))
                .count(),
            0,
            "the aliased public declarations must coalesce away the private copies"
        );
        let use_bump = result
            .iter()
            .find_map(|item| match item {
                TopLevel::Definition(d) if d.name == "useBump" => Some(d),
                _ => None,
            })
            .expect("useBump");
        match use_bump.body.first() {
            Some(crate::ast::Statement::Term(Some(crate::ast::Expr::Call(name, _, _)))) => {
                assert_eq!(name, "MyBump");
            }
            other => panic!("expected useBump call, got {other:?}"),
        }
    }

    #[test]
    fn adjacent_imports_project_independent_selections_in_place() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("main.bv");
        fs::write(dir.path().join("empty.bv"), "").unwrap();
        fs::write(
            dir.path().join("values.bv"),
            "defn first -> Int { term 1; }; defn second -> Int { term 2; };",
        )
        .unwrap();
        let input = || {
            let mut items = parse_root("const startValue: Int = 0;");
            items.extend(import_program("./empty.bv", vec![]));
            items.push(TopLevel::Import(Import::literal(
                "./values.bv",
                vec![("renamed".into(), "first".into())],
            )));
            items.extend(import_program("./values.bv", vec!["second".into()]));
            items.extend(import_program("./values", vec!["first".into()]));
            items.extend(parse_root("const endValue: Int = 3;"));
            items
        };
        let mut resolver = ImportResolver::new().with_parse_cache();
        for hits in [0, 2] {
            let items = resolver.resolve_imports(input(), &root).unwrap();
            assert_eq!(resolver.reused_modules(), hits);
            let names: Vec<_> = items.iter().filter_map(item_name).collect();
            assert_eq!(
                names,
                ["startValue", "renamed", "second", "first", "endValue"]
            );
            let id = definition_origin(&items, &resolver.item_origins, "first")
                .flatten()
                .expect("first retains the physical module origin");
            assert_eq!(
                resolver.item_origins,
                [None, Some(id), Some(id), Some(id), None]
            );
            assert_eq!(
                resolver.modules[id as usize].source_path,
                dir.path().join("values.bv")
            );
        }
    }

    /// The same physical module reached through two specifier spellings must
    /// share one origin; otherwise its public declarations can differ by
    /// which dependencies each spelling selected.
    #[test]
    fn same_file_under_two_specifiers_shares_one_origin() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("m.bv"),
            "defn helper(value: Int) -> Int { term value + 1; };\n\
             defn exposed() -> Int { term helper(1); };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        fs::write(&src, "").unwrap();
        let items = vec![
            TopLevel::Import(Import::literal(
                "./m.bv".to_string(),
                vec![("exposed".to_string(), "exposed".to_string())],
            )),
            TopLevel::Import(Import::literal(
                "./m".to_string(),
                vec![
                    ("exposed".to_string(), "exposed".to_string()),
                    ("helper".to_string(), "helper".to_string()),
                ],
            )),
        ];
        let mut resolver = ImportResolver::new();
        resolver.add_search_path(dir.path().to_path_buf());
        let result = resolver
            .resolve_imports(items, &src)
            .unwrap_or_else(|e| panic!("same physical module must not conflict: {e}"));
        assert_eq!(
            result
                .iter()
                .filter(|i| matches!(i, TopLevel::Definition(d) if d.name == "exposed"))
                .count(),
            1,
            "same-origin duplicate public declarations must dedup"
        );
    }

    /// The exact multi-file reproduction from #307 must pass the real check
    /// pipeline, not only produce distinct AST names.
    #[test]
    fn issue_307_private_helpers_typecheck_end_to_end() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("a.bv"),
            "defn oneError(value: Int) -> Int { term value + 1; };\n\
             defn useA() -> Int { term oneError(1); };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("b.bv"),
            "defn oneError(value: Int) -> Int { term value + 2; };\n\
             defn useB() -> Int { term oneError(1); };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { useA } from \"./a.bv\";\n\
                    import { useB } from \"./b.bv\";\n\
                    test shared_root { expect useA() == 2 && useB() == 3; };\n";
        fs::write(&src, root).unwrap();

        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("#307 reproduction must typecheck: {e}"));
    }

    /// #315: a selective alias for `oneFault` bound to `memoryFault` must not
    /// rewrite the public same-origin `memoryFault` that `map` calls.
    #[test]
    fn issue_315_selective_alias_does_not_corrupt_public_type() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("memory.bv"),
            "defn memoryFault() -> Int { term 1; };\n\
             defn oneFault() -> List<Int> { term [memoryFault()]; };\n\
             defn map() -> List<Int> { term oneFault(); };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("academy.bv"),
            "import { memoryFault: oneFault, map } from \"./memory.bv\";\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { map } from \"./academy.bv\";\n\n\
                    test shared_root { expect map()[0] == 1; };\n";
        fs::write(&src, root).unwrap();

        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("#315 alias must not corrupt types: {e}"));
    }

    /// When the aliased declaration is itself imported by name downstream,
    /// the alias must keep its own type while the original same-origin public
    /// declaration keeps its own private identity.
    #[test]
    fn issue_315_alias_and_original_keep_distinct_types_downstream() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("memory.bv"),
            "defn memoryFault() -> Int { term 1; };\n\
             defn oneFault() -> List<Int> { term [memoryFault()]; };\n\
             defn map() -> List<Int> { term oneFault(); };\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("academy.bv"),
            "import { memoryFault: oneFault, map } from \"./memory.bv\";\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { memoryFault, map } from \"./academy.bv\";\n\n\
                    test shared_root { expect map()[0] == 1 && memoryFault()[0] == 1; };\n";
        fs::write(&src, root).unwrap();

        crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .unwrap_or_else(|e| panic!("#315 downstream alias import failed: {e}"));
    }

    /// Binding two different exported declarations to the same local name in
    /// one scope is a genuine collision: report it instead of letting one
    /// alias silently overwrite the other.
    #[test]
    fn issue_315_two_exports_aliased_to_one_name_are_diagnosed() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("memory.bv"),
            "defn memoryFault() -> Int { term 1; };\n\
             defn oneFault() -> Int { term 2; };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import { shared: memoryFault } from \"./memory.bv\";\n\
                    import { shared: oneFault } from \"./memory.bv\";\n";
        fs::write(&src, root).unwrap();

        let err = crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .expect_err("two originals under one local name must conflict");
        assert!(
            err.contains("import name 'shared' conflicts"),
            "expected an alias-collision diagnostic, got: {err}"
        );
    }

    /// A selective alias colliding with a path import of the same module is
    /// also a genuine collision, never a silent shadow.
    #[test]
    fn issue_315_alias_colliding_with_public_import_is_diagnosed() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("memory.bv"),
            "defn memoryFault() -> Int { term 1; };\n\
             defn oneFault() -> Int { term 2; };\n",
        )
        .unwrap();
        let src = dir.path().join("main.bv");
        let root = "import \"./memory.bv\";\n\
                    import { memoryFault: oneFault } from \"./memory.bv\";\n";
        fs::write(&src, root).unwrap();

        let err = crate::pipeline::check_source_for(&src.to_string_lossy(), root, None)
            .expect_err("alias shadowing a public import must conflict");
        assert!(
            err.contains("import name 'memoryFault' conflicts"),
            "expected an alias-collision diagnostic, got: {err}"
        );
    }
}

/// Origin attribution accessor (2026-11-17, skip-origin reporting).
#[cfg(test)]
mod origin_accessor_tests {
    use super::*;

    /// The accessor must report exactly the names the prover reports on —
    /// defn/txn, wrappers unwrapped — not every named item. A wider set would let
    /// an imported type name claim a defn entry and hide the file's own work.
    #[test]
    fn collects_only_reportable_module_declarations() {
        let (items, _universe) = crate::library::parse_and_check(
            "<module>",
            r#"
defn from_module(a: Int) [a >= 0][term == a] { term a; };
txn from_module_txn(a: Int) [a >= 0][term == a] { term a; };
obj Shape { w: Int; };
"#,
        )
        .expect("parse_and_check");

        let mut resolver = ImportResolver::new();
        resolver.loaded_modules.insert(
            ModuleKey::new(&Import::literal("helper.bv", vec![]), Path::new("root.bv")),
            (items, vec![], vec![], PublicAliases::new()),
        );

        let names = resolver.imported_decl_names();
        assert!(names.contains("from_module"), "{names:?}");
        assert!(names.contains("from_module_txn"), "{names:?}");
        assert!(
            !names.contains("Shape"),
            "a type is not a report entry: {names:?}"
        );
    }

    /// A resolver that loaded nothing must claim nothing, so attribution falls
    /// back to `own` rather than labelling every entry as imported.
    #[test]
    fn empty_resolver_claims_no_names() {
        assert!(ImportResolver::new().imported_decl_names().is_empty());
    }
}
