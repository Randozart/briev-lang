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

//! Opt-in static publication for `brievc web` (issue #268).
//!
//! The compiler's web module owns page identities (`[web.pages]`); this module
//! is the deployment tool that turns a project into a deterministic publish
//! directory. It never changes route policy: source links must name the
//! declared public output paths, and the generated navigation uses those paths.
//!
//! Publication is staged in a sibling directory, validated, and only then
//! swapped over the previous publish directory. That ordering gives two
//! properties for free: failed builds preserve the prior site, and stale files
//! from removed pages disappear on every successful rebuild.

use crate::manifest::Manifest;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A page to compile, with its declared public destination.
#[derive(Debug, Clone)]
pub struct PublishPage {
    /// Page identity from `[web.pages]`.
    pub key: String,
    /// Source path resolved against the project directory.
    pub source: PathBuf,
    /// Compiled artifact stem derived from the source file name.
    pub source_stem: String,
    /// Normalized public output path, relative to the publish directory.
    pub output: String,
}

/// Summary of a completed publication.
#[derive(Debug, Clone)]
pub struct PublishReport {
    pub publish_dir: PathBuf,
    pub pages: usize,
    pub files: usize,
}

/// Build a declared static site and replace its publish directory only after
/// every page has compiled and every local reference has validated.
///
/// `compile_page(page, out_dir)` must compile the page and leave its output
/// artifacts directly in `out_dir` using the same naming contract as
/// `brievc build <source>.rbv --out <out_dir>`. The publisher reads only the
/// outputs it owns (the page HTML and, in split mode, its `.css`, `.mjs` and
/// `.wasm` siblings); source files and compiler intermediates never leak into
/// the publish tree.
pub fn publish_site<F>(
    project_root: &Path,
    manifest: &Manifest,
    split: bool,
    mut compile_page: F,
) -> Result<PublishReport, String>
where
    F: FnMut(&PublishPage, &Path) -> Result<(), String>,
{
    let config = manifest
        .web
        .publish
        .as_ref()
        .ok_or_else(|| "no [web.publish] section configured".to_string())?;
    let project_root = fs::canonicalize(project_root).map_err(|e| {
        format!(
            "cannot resolve project directory '{}': {e}",
            project_root.display()
        )
    })?;
    let mut plan = build_plan(&project_root, manifest, config)?;
    let suffix = unique_suffix("publish");
    let build_root =
        DirGuard::create_strict(&std::env::temp_dir().join(format!("brievc-web-build-{suffix}")))?;
    let publish_parent = plan
        .publish_dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(&project_root);
    fs::create_dir_all(publish_parent).map_err(|e| {
        format!(
            "cannot create publish parent '{}': {}",
            publish_parent.display(),
            e
        )
    })?;
    let publish_name = plan
        .publish_dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            format!(
                "publish directory '{}' has no usable final component",
                plan.publish_dir.display()
            )
        })?;
    let staging_path = publish_parent.join(format!(".{publish_name}.staging-{suffix}"));
    let mut staging = DirGuard::create_strict(&staging_path)?;
    let mut errors = BTreeSet::new();

    for (index, page) in plan.pages.iter().enumerate() {
        let page_build = build_root.path().join(format!("page-{index}"));
        fs::create_dir_all(&page_build).map_err(|e| {
            format!(
                "cannot create build directory '{}': {}",
                page_build.display(),
                e
            )
        })?;
        if let Err(error) = compile_page(page, &page_build) {
            errors.insert(format!("page '{}': {}", page.key, error));
            continue;
        }
        match stage_page_artifacts(page, &page_build, split, staging.path(), &mut plan.registry) {
            Ok(_) => {}
            Err(error) => {
                errors.insert(format!("page '{}': {}", page.key, error));
            }
        }
    }
    errors.extend(plan.registry.errors.iter().cloned());
    if !errors.is_empty() {
        return Err(failure(errors));
    }

    stage_declared_files(&plan.assets, staging.path(), &mut plan.registry, "asset")?;
    stage_declared_files(
        &plan.downloads,
        staging.path(),
        &mut plan.registry,
        "download",
    )?;
    if !plan.registry.errors.is_empty() {
        return Err(failure(plan.registry.errors));
    }

    write_navigation(staging.path(), &plan.pages)?;
    let link_errors = validate_staged_links(staging.path(), &plan.pages)?;
    if !link_errors.is_empty() {
        return Err(failure(link_errors));
    }
    let file_count = count_files(staging.path())?;
    replace_publish_dir(staging.path(), &plan.publish_dir)?;
    staging.disarm();
    Ok(PublishReport {
        publish_dir: plan.publish_dir,
        pages: plan.pages.len(),
        files: file_count,
    })
}

fn failure(errors: impl IntoIterator<Item = String>) -> String {
    let mut unique = BTreeSet::new();
    for error in errors {
        unique.insert(error);
    }
    format!(
        "static publication failed; existing publish directory left unchanged:\n  {}",
        unique.into_iter().collect::<Vec<_>>().join("\n  ")
    )
}

#[derive(Debug, Clone)]
struct FileCopy {
    output: String,
    source: PathBuf,
    source_label: String,
}

#[derive(Debug)]
struct SitePlan {
    publish_dir: PathBuf,
    pages: Vec<PublishPage>,
    assets: Vec<FileCopy>,
    downloads: Vec<FileCopy>,
    registry: OutputRegistry,
}

fn build_plan(
    project_root: &Path,
    manifest: &Manifest,
    config: &crate::manifest::WebPublishConfig,
) -> Result<SitePlan, String> {
    let mut errors = BTreeSet::new();
    let mut planning = OutputRegistry::default();
    let publish_dir_rel = match normalize_public_path(&config.dir, "publish directory") {
        Ok(path) => path,
        Err(error) => return Err(failure([error])),
    };
    let publish_dir = project_root.join(&publish_dir_rel);
    let pages = plan_pages(project_root, manifest, config, &mut planning, &mut errors);

    for reserved in ["nav.json", "nav.html"] {
        planning.add(reserved, format!("generated '{reserved}'"));
    }
    let assets = plan_file_map(
        project_root,
        &config.assets,
        "asset",
        &mut planning,
        &mut errors,
    );
    let downloads = plan_file_map(
        project_root,
        &config.downloads,
        "download",
        &mut planning,
        &mut errors,
    );
    if manifest.web.pages.is_empty() {
        errors.insert("no [web.pages] pages are declared".to_string());
    }
    reject_publish_overlap(&publish_dir, &pages, &assets, &downloads, &mut errors);
    errors.extend(planning.errors.into_iter());
    if !errors.is_empty() {
        return Err(failure(errors));
    }
    // The planning registry proved the declared tree collision-free. Staging
    // uses a fresh registry so each written file is recorded once, while the
    // generated navigation names stay reserved against split runtime siblings.
    let mut registry = OutputRegistry::default();
    for reserved in ["nav.json", "nav.html"] {
        registry.add(reserved, format!("generated '{reserved}'"));
    }
    Ok(SitePlan {
        publish_dir,
        pages,
        assets,
        downloads,
        registry,
    })
}

fn reject_publish_overlap(
    publish_dir: &Path,
    pages: &[PublishPage],
    assets: &[FileCopy],
    downloads: &[FileCopy],
    errors: &mut BTreeSet<String>,
) {
    let publish_resolved = resolve_destination(publish_dir);
    let sources = pages
        .iter()
        .map(|page| (&page.source, format!("page '{}'", page.key)))
        .chain(
            assets
                .iter()
                .map(|file| (&file.source, format!("asset '{}'", file.output))),
        )
        .chain(
            downloads
                .iter()
                .map(|file| (&file.source, format!("download '{}'", file.output))),
        );
    for (source, owner) in sources {
        if !source.exists() {
            continue;
        }
        let Ok(resolved) = fs::canonicalize(source) else {
            continue;
        };
        if resolved.starts_with(&publish_resolved) {
            errors.insert(format!(
                "publish directory '{}' contains declared input {owner} ('{}'); choose a separate publish directory",
                publish_dir.display(),
                source.display()
            ));
        }
    }
}

fn resolve_destination(path: &Path) -> PathBuf {
    let mut suffix = Vec::new();
    let mut cursor = path.to_path_buf();
    while !cursor.exists() {
        let Some(name) = cursor.file_name().map(PathBuf::from) else {
            break;
        };
        let Some(parent) = cursor.parent().map(Path::to_path_buf) else {
            break;
        };
        suffix.push(name);
        cursor = parent;
    }
    let mut resolved = fs::canonicalize(&cursor).unwrap_or(cursor);
    for part in suffix.into_iter().rev() {
        resolved.push(part);
    }
    resolved
}

fn plan_pages(
    project_root: &Path,
    manifest: &Manifest,
    config: &crate::manifest::WebPublishConfig,
    registry: &mut OutputRegistry,
    errors: &mut BTreeSet<String>,
) -> Vec<PublishPage> {
    let mut pages = Vec::new();
    for (key, source_rel) in sorted_pairs(&manifest.web.pages) {
        let Some(output_raw) = config.pages.get(&key) else {
            errors.insert(format!(
                "page '{key}' has no output in [web.publish.pages]; add {key} = \"<output>.html\""
            ));
            continue;
        };
        let output = match normalize_public_path(output_raw, "page output") {
            Ok(path) => path,
            Err(error) => {
                errors.insert(format!("page '{key}': {error}"));
                continue;
            }
        };
        let source = project_root.join(&source_rel);
        let Some(source_stem) = Path::new(&source_rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(str::to_string)
        else {
            errors.insert(format!(
                "page '{key}': cannot derive an output stem from source '{source_rel}'"
            ));
            continue;
        };
        if registry.add(&output, format!("page '{key}'")) {
            pages.push(PublishPage {
                key,
                source,
                source_stem,
                output,
            });
        }
    }
    for key in sorted_keys(&config.pages) {
        if !manifest.web.pages.contains_key(&key) {
            errors.insert(format!(
                "[web.publish.pages] names '{key}', which is not present in [web.pages]"
            ));
        }
    }
    pages
}

fn plan_file_map(
    project_root: &Path,
    map: &std::collections::HashMap<String, String>,
    noun: &str,
    registry: &mut OutputRegistry,
    errors: &mut BTreeSet<String>,
) -> Vec<FileCopy> {
    let mut files = Vec::new();
    for (output_raw, source_rel) in sorted_pairs(map) {
        let output = match normalize_public_path(&output_raw, &format!("{noun} output")) {
            Ok(path) => path,
            Err(error) => {
                errors.insert(error);
                continue;
            }
        };
        let source = project_root.join(&source_rel);
        if !source.is_file() {
            errors.insert(format!(
                "{noun} '{output}' (from '{source_rel}') does not exist as a file"
            ));
            continue;
        }
        let owner = format!("{noun} '{output}' from '{source_rel}'");
        if registry.add(&output, owner) {
            files.push(FileCopy {
                output,
                source,
                source_label: source_rel,
            });
        }
    }
    files
}

fn sorted_pairs(map: &std::collections::HashMap<String, String>) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = map
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    pairs.sort_by(|left, right| left.0.cmp(&right.0));
    pairs
}

fn sorted_keys(map: &std::collections::HashMap<String, String>) -> Vec<String> {
    let mut keys: Vec<String> = map.keys().cloned().collect();
    keys.sort();
    keys
}

/// Public paths are portable, relative POSIX paths. The publish directory is
/// destructive on success, so absolute paths and parent traversal are refused
/// rather than interpreted against the current working directory.
fn normalize_public_path(raw: &str, noun: &str) -> Result<String, String> {
    reject_public_path_form(raw, noun)?;
    if let Some(segment) = raw
        .split('/')
        .find(|segment| segment.is_empty() || *segment == "." || *segment == "..")
    {
        let _ = segment;
        return Err(format!(
            "{noun} '{raw}' must not contain empty, '.' or '..' path segments"
        ));
    }
    Ok(raw.to_string())
}

fn reject_public_path_form(raw: &str, noun: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Err(format!("{noun} cannot be empty"));
    }
    if raw.starts_with('/') || Path::new(raw).is_absolute() {
        return Err(format!(
            "{noun} '{raw}' must be relative to the publish root"
        ));
    }
    if raw.contains('\\') {
        return Err(format!("{noun} '{raw}' must use '/' path separators"));
    }
    if raw
        .chars()
        .any(|c| c.is_control() || matches!(c, '?' | '#' | '%' | ':'))
    {
        return Err(format!(
            "{noun} '{raw}' must not contain URL delimiters ('?', '#', '%', ':') or control characters"
        ));
    }
    Ok(())
}

#[derive(Debug, Default)]
struct OutputRegistry {
    files: BTreeMap<String, String>,
    errors: BTreeSet<String>,
}

impl OutputRegistry {
    fn add(&mut self, path: &str, owner: String) -> bool {
        if let Some(previous) = self.files.get(path) {
            self.errors.insert(format!(
                "output collision at '{path}': {previous} and {owner}"
            ));
            return false;
        }
        if let Some(blocking) = self.file_blocking_directory(path) {
            self.errors.insert(format!(
                "output collision: file '{blocking}' ({}) blocks directory needed by '{path}' ({owner})",
                self.files[&blocking]
            ));
            return false;
        }
        if let Some((existing, existing_owner)) = self.directory_blocking_file(path) {
            self.errors.insert(format!(
                "output collision: '{path}' ({owner}) is a file but blocks directory for '{existing}' ({existing_owner})"
            ));
            return false;
        }
        self.files.insert(path.to_string(), owner);
        true
    }

    fn file_blocking_directory(&self, path: &str) -> Option<String> {
        let mut end = path.len();
        while let Some(slash) = path[..end].rfind('/') {
            let prefix = &path[..slash];
            if self.files.contains_key(prefix) {
                return Some(prefix.to_string());
            }
            end = slash;
        }
        None
    }

    fn directory_blocking_file(&self, path: &str) -> Option<(String, String)> {
        let prefix = format!("{path}/");
        self.files
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .next()
            .map(|(key, owner)| (key.clone(), owner.clone()))
    }
}

fn stage_page_artifacts(
    page: &PublishPage,
    build_dir: &Path,
    split: bool,
    staging: &Path,
    registry: &mut OutputRegistry,
) -> Result<usize, String> {
    let html_name = format!("{}.html", page.source_stem);
    let html_source = build_dir.join(&html_name);
    if !html_source.is_file() {
        return Err(format!(
            "compiler did not produce expected page HTML '{}'",
            html_source.display()
        ));
    }
    let mut count = 0usize;
    if stage_file(
        staging,
        &page.output,
        &html_source,
        registry,
        format!("page '{}'", page.key),
    )? {
        count += 1;
    }
    if !split {
        return Ok(count);
    }
    let destination_dir = page.output.rsplit_once('/').map(|(dir, _)| dir.to_string());
    for extension in ["css", "mjs", "wasm"] {
        let source = build_dir.join(format!("{}.{extension}", page.source_stem));
        if !source.is_file() {
            continue;
        }
        let file_name = format!("{}.{extension}", page.source_stem);
        let output = match &destination_dir {
            Some(dir) => format!("{dir}/{file_name}"),
            None => file_name,
        };
        if stage_file(
            staging,
            &output,
            &source,
            registry,
            format!("split runtime asset for page '{}'", page.key),
        )? {
            count += 1;
        }
    }
    Ok(count)
}

fn stage_declared_files(
    files: &[FileCopy],
    staging: &Path,
    registry: &mut OutputRegistry,
    noun: &str,
) -> Result<(), String> {
    for file in files {
        let owner = format!("{noun} '{}' from '{}'", file.output, file.source_label);
        stage_file(staging, &file.output, &file.source, registry, owner)?;
    }
    Ok(())
}

fn stage_file(
    staging: &Path,
    public: &str,
    source: &Path,
    registry: &mut OutputRegistry,
    owner: String,
) -> Result<bool, String> {
    if !registry.add(public, owner) {
        return Ok(false);
    }
    let destination = staging.join(public);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "cannot create output directory '{}': {}",
                parent.display(),
                e
            )
        })?;
    }
    fs::copy(source, &destination).map_err(|e| {
        format!(
            "cannot publish '{}' to '{}': {}",
            source.display(),
            destination.display(),
            e
        )
    })?;
    Ok(true)
}

fn write_navigation(staging: &Path, pages: &[PublishPage]) -> Result<(), String> {
    let mut json_entries = Vec::with_capacity(pages.len());
    let mut links = Vec::with_capacity(pages.len());
    for page in pages {
        let key_json = serde_json::to_string(&page.key)
            .map_err(|e| format!("cannot encode navigation key: {e}"))?;
        let href_json = serde_json::to_string(&page.output)
            .map_err(|e| format!("cannot encode navigation path: {e}"))?;
        json_entries.push(format!("  {{\"key\": {key_json}, \"html\": {href_json}}}"));
        links.push(format!(
            "<a href=\"{}\">{}</a>",
            escape_html_attr(&page.output),
            escape_html_text(&page.key)
        ));
    }
    let nav_json = format!("[\n{}\n]\n", json_entries.join(",\n"));
    let nav_html = format!(
        "<nav class=\"briev-pages\">\n{}\n</nav>\n",
        links.join("\n")
    );
    fs::write(staging.join("nav.json"), nav_json)
        .map_err(|e| format!("cannot write staged nav.json: {e}"))?;
    fs::write(staging.join("nav.html"), nav_html)
        .map_err(|e| format!("cannot write staged nav.html: {e}"))?;
    Ok(())
}

fn escape_html_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn escape_html_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn validate_staged_links(
    staging: &Path,
    pages: &[PublishPage],
) -> Result<BTreeSet<String>, String> {
    let files = list_public_files(staging)?;
    let mut html_ids: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for path in &files {
        if !path.ends_with(".html") {
            continue;
        }
        let html = fs::read_to_string(staging.join(path))
            .map_err(|e| format!("cannot read staged HTML '{path}': {e}"))?;
        html_ids.insert(path.clone(), parse_html_document(&html).ids);
    }
    let mut checker = LinkChecker::new(&files, &html_ids);
    for page in pages {
        let html = fs::read_to_string(staging.join(&page.output))
            .map_err(|e| format!("cannot read staged page '{}': {e}", page.output))?;
        let parsed = parse_html_document(&html);
        let referrer = format!("page '{}' ({})", page.key, page.output);
        checker.validate(&parsed.refs, &page.output, &referrer);
    }
    for path in &files {
        if !path.ends_with(".css") {
            continue;
        }
        let css = fs::read_to_string(staging.join(path))
            .map_err(|e| format!("cannot read staged CSS '{path}': {e}"))?;
        let refs: Vec<ExtractedRef> = extract_css_references(&css)
            .into_iter()
            .map(|raw| ExtractedRef {
                raw,
                kind: RefKind::Asset,
            })
            .collect();
        checker.validate(&refs, path, &format!("asset '{path}'"));
    }
    Ok(checker.into_errors())
}

fn list_public_files(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut files = BTreeSet::new();
    walk_public_files(root, "", &mut files)?;
    Ok(files)
}

fn walk_public_files(
    root: &Path,
    prefix: &str,
    files: &mut BTreeSet<String>,
) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(root) else {
        return Err(format!("cannot list staged directory '{}'", root.display()));
    };
    let mut entries: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let relative = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            walk_public_files(&path, &relative, files)?;
        } else if path.is_file() {
            files.insert(relative);
        }
    }
    Ok(())
}

fn count_files(root: &Path) -> Result<usize, String> {
    Ok(list_public_files(root)?.len())
}

fn replace_publish_dir(staging: &Path, target: &Path) -> Result<(), String> {
    if !target.exists() {
        return fs::rename(staging, target).map_err(|e| {
            format!(
                "cannot move staged site '{}' into '{}': {}",
                staging.display(),
                target.display(),
                e
            )
        });
    }
    if !target.is_dir() {
        return Err(format!(
            "publish destination '{}' exists and is not a directory",
            target.display()
        ));
    }
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("publish");
    let backup = parent.join(format!(".{name}.previous-{}", unique_suffix("backup")));
    fs::rename(target, &backup).map_err(|e| {
        format!(
            "cannot move previous publish directory '{}' aside: {}",
            target.display(),
            e
        )
    })?;
    if let Err(error) = fs::rename(staging, target) {
        return restore_previous_publish(target, &backup, error);
    }
    fs::remove_dir_all(&backup).map_err(|e| {
        format!(
            "published '{}' but could not remove previous copy '{}': {}",
            target.display(),
            backup.display(),
            e
        )
    })
}

fn restore_previous_publish(
    target: &Path,
    backup: &Path,
    publish_error: std::io::Error,
) -> Result<(), String> {
    match fs::rename(backup, target) {
        Ok(()) => Err(format!(
            "cannot move staged site into '{}' (previous site restored): {publish_error}",
            target.display()
        )),
        Err(restore_error) => Err(format!(
            "cannot move staged site into '{}' ({publish_error}); previous site remains at '{}' because restore failed ({restore_error})",
            target.display(),
            backup.display()
        )),
    }
}

struct DirGuard {
    path: PathBuf,
    armed: bool,
}

impl DirGuard {
    fn create(path: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&path).map_err(|e| {
            format!(
                "cannot create temporary directory '{}': {e}",
                path.display()
            )
        })?;
        Ok(Self { path, armed: true })
    }

    fn create_strict(path: &Path) -> Result<Self, String> {
        fs::create_dir(path)
            .map_err(|e| format!("cannot create staging directory '{}': {e}", path.display()))?;
        Ok(Self {
            path: path.to_path_buf(),
            armed: true,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

static UNIQUE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn unique_suffix(kind: &str) -> String {
    let count = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{kind}-{}-{nanos}-{count}", std::process::id())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefKind {
    Page,
    Asset,
}

#[derive(Debug, Clone)]
struct ExtractedRef {
    raw: String,
    kind: RefKind,
}

#[derive(Debug, Default)]
struct ParsedHtml {
    refs: Vec<ExtractedRef>,
    ids: BTreeSet<String>,
}

fn parse_html_document(html: &str) -> ParsedHtml {
    let mut parsed = ParsedHtml::default();
    let mut index = 0usize;
    while let Some(start) = find_next_markup(html, index) {
        if let Some(next) = skip_non_element_markup(html, start) {
            index = next;
            continue;
        }
        let Some((tag, attrs, after_tag)) = parse_open_tag(html, start) else {
            index = start + 1;
            continue;
        };
        process_html_attributes(&tag, &attrs, &mut parsed);
        index = consume_element_body(html, after_tag, &tag, &mut parsed);
    }
    parsed
}

fn find_next_markup(html: &str, from: usize) -> Option<usize> {
    html.get(from..)?.find('<').map(|offset| from + offset)
}

fn skip_non_element_markup(html: &str, index: usize) -> Option<usize> {
    let rest = &html[index..];
    if rest.starts_with("<!--") {
        return Some(skip_past(html, index + 4, "-->"));
    }
    if rest.starts_with("<!") || rest.starts_with("<?") {
        return Some(skip_past(html, index + 2, ">"));
    }
    if rest.starts_with("</") {
        return Some(skip_past(html, index + 2, ">"));
    }
    None
}

fn parse_open_tag(html: &str, index: usize) -> Option<(String, Vec<(String, String)>, usize)> {
    let name_start = index + 1;
    let name_end = scan_tag_name(html.as_bytes(), name_start);
    if name_end == name_start {
        return None;
    }
    let tag = html[name_start..name_end].to_ascii_lowercase();
    let (attrs, after_tag) = parse_attributes(html, name_end);
    Some((tag, attrs, after_tag))
}

fn consume_element_body(html: &str, index: usize, tag: &str, parsed: &mut ParsedHtml) -> usize {
    if matches!(
        tag,
        "script" | "title" | "textarea" | "xmp" | "noembed" | "noframes"
    ) {
        return skip_raw_element(html, index, tag);
    }
    if tag == "plaintext" {
        return html.len();
    }
    if tag != "style" {
        return index;
    }
    let (content, after_style) = take_raw_element(html, index, "style");
    append_css_references(parsed, content);
    after_style
}

fn append_css_references(parsed: &mut ParsedHtml, css: &str) {
    for raw in extract_css_references(css) {
        parsed.refs.push(ExtractedRef {
            raw,
            kind: RefKind::Asset,
        });
    }
}

fn scan_tag_name(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b':' | b'_')) {
            break;
        }
        index += 1;
    }
    index
}

fn parse_attributes(html: &str, mut index: usize) -> (Vec<(String, String)>, usize) {
    let bytes = html.as_bytes();
    let mut attrs = Vec::new();
    while index < bytes.len() {
        index = skip_attribute_separators(bytes, index);
        if index >= bytes.len() {
            return (attrs, index);
        }
        if bytes[index] == b'>' {
            return (attrs, (index + 1).min(bytes.len()));
        }
        let name_start = index;
        index = scan_attribute_name(bytes, index);
        let name = html[name_start..index].to_ascii_lowercase();
        index = skip_ascii_whitespace(bytes, index);
        if bytes.get(index) != Some(&b'=') {
            attrs.push((name, String::new()));
            continue;
        }
        index = skip_ascii_whitespace(bytes, index + 1);
        let value = parse_attribute_value(html, &mut index);
        attrs.push((name, decode_html_entities(&value)));
    }
    (attrs, index)
}

fn skip_attribute_separators(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
        index += 1;
    }
    index
}

fn scan_attribute_name(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b'=' | b'/' | b'>')
    {
        index += 1;
    }
    index
}

fn parse_attribute_value(html: &str, index: &mut usize) -> String {
    let bytes = html.as_bytes();
    let quote = bytes.get(*index).copied();
    if let Some(quote @ (b'"' | b'\'')) = quote {
        *index += 1;
        let start = *index;
        while *index < bytes.len() && bytes[*index] != quote {
            *index += 1;
        }
        let value = html[start..*index].to_string();
        if *index < bytes.len() {
            *index += 1;
        }
        return value;
    }
    let start = *index;
    while *index < bytes.len() && !bytes[*index].is_ascii_whitespace() && bytes[*index] != b'>' {
        *index += 1;
    }
    html[start..*index].to_string()
}

fn process_html_attributes(tag: &str, attrs: &[(String, String)], parsed: &mut ParsedHtml) {
    let meta_image = is_meta_image_tag(tag, attrs);
    for (name, value) in attrs {
        process_html_attribute(tag, name, value, parsed);
    }
    if meta_image {
        append_meta_image(attrs, parsed);
    }
}

fn is_meta_image_tag(tag: &str, attrs: &[(String, String)]) -> bool {
    tag == "meta"
        && attrs.iter().any(|(name, value)| {
            (name == "property" && value.eq_ignore_ascii_case("og:image"))
                || (name == "name" && value.eq_ignore_ascii_case("twitter:image"))
        })
}

fn process_html_attribute(tag: &str, name: &str, value: &str, parsed: &mut ParsedHtml) {
    match name {
        "id" => {
            parsed.ids.insert(value.to_string());
        }
        "name" if tag == "a" => {
            parsed.ids.insert(value.to_string());
        }
        "href" | "src" | "xlink:href" | "poster" => {
            parsed.refs.push(ExtractedRef {
                raw: value.to_string(),
                kind: html_ref_kind(tag, name),
            });
        }
        "data" if tag == "object" => {
            parsed.refs.push(ExtractedRef {
                raw: value.to_string(),
                kind: RefKind::Asset,
            });
        }
        "srcset" => append_srcset_references(parsed, value),
        "style" => append_css_references(parsed, value),
        _ => {}
    }
}

fn append_srcset_references(parsed: &mut ParsedHtml, value: &str) {
    for raw in parse_srcset(value) {
        parsed.refs.push(ExtractedRef {
            raw,
            kind: RefKind::Asset,
        });
    }
}

fn append_meta_image(attrs: &[(String, String)], parsed: &mut ParsedHtml) {
    if let Some((_, content)) = attrs.iter().find(|(name, _)| name == "content") {
        parsed.refs.push(ExtractedRef {
            raw: content.clone(),
            kind: RefKind::Asset,
        });
    }
}

fn html_ref_kind(tag: &str, attr: &str) -> RefKind {
    if attr == "href" && matches!(tag, "a" | "area") {
        return RefKind::Page;
    }
    if attr == "src" && matches!(tag, "iframe" | "frame") {
        return RefKind::Page;
    }
    RefKind::Asset
}

fn parse_srcset(value: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut index = 0usize;
    while let Some((url, next)) = next_srcset_candidate(value, index) {
        if let Some(url) = url {
            urls.push(url);
        }
        index = next;
    }
    urls
}

fn next_srcset_candidate(value: &str, mut index: usize) -> Option<(Option<String>, usize)> {
    let bytes = value.as_bytes();
    index = skip_srcset_separators(bytes, index);
    if index >= bytes.len() {
        return None;
    }
    let start = index;
    let is_data = starts_ascii_case_insensitive(bytes, index, b"data:");
    let url_end = scan_srcset_url(bytes, index, is_data);
    let url = (!is_data && start < url_end).then(|| value[start..url_end].to_string());
    let mut cursor = skip_srcset_descriptor(bytes, url_end);
    if cursor < bytes.len() && bytes[cursor] == b',' {
        cursor += 1;
    }
    Some((url, cursor))
}

fn skip_srcset_separators(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b',') {
        index += 1;
    }
    index
}

fn scan_srcset_url(bytes: &[u8], mut index: usize, is_data: bool) -> usize {
    while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
        if !is_data && bytes[index] == b',' {
            break;
        }
        index += 1;
    }
    index
}

fn skip_srcset_descriptor(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index] != b',' {
        index += 1;
    }
    index
}

fn skip_raw_element(html: &str, from: usize, tag: &str) -> usize {
    let closing = format!("</{tag}");
    match find_ascii_case_insensitive(html, &closing, from) {
        Some(position) => skip_past(html, position + closing.len(), ">"),
        None => html.len(),
    }
}

fn take_raw_element<'a>(html: &'a str, from: usize, tag: &str) -> (&'a str, usize) {
    let closing = format!("</{tag}");
    match find_ascii_case_insensitive(html, &closing, from) {
        Some(position) => (
            &html[from..position],
            skip_past(html, position + closing.len(), ">"),
        ),
        None => (&html[from..], html.len()),
    }
}

fn skip_past(html: &str, from: usize, needle: &str) -> usize {
    html[from..]
        .find(needle)
        .map(|offset| from + offset + needle.len())
        .unwrap_or(html.len())
}

fn find_ascii_case_insensitive(html: &str, needle: &str, from: usize) -> Option<usize> {
    let haystack = html.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || from >= haystack.len() || needle.len() > haystack.len() - from {
        return None;
    }
    (from..=haystack.len() - needle.len()).find(|&index| {
        haystack[index..index + needle.len()]
            .iter()
            .zip(needle)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    })
}

fn decode_html_entities(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        output.push_str(&rest[..position]);
        let after = &rest[position + 1..];
        let Some(semicolon) = after.find(';') else {
            output.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semicolon];
        if let Some(decoded) = decode_entity(entity) {
            output.push(decoded);
            rest = &after[semicolon + 1..];
        } else {
            output.push('&');
            rest = after;
        }
    }
    output.push_str(rest);
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00a0}'),
        _ if entity.starts_with("#x") || entity.starts_with("#X") => {
            u32::from_str_radix(&entity[2..], 16)
                .ok()
                .and_then(char::from_u32)
        }
        _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

fn extract_css_references(css: &str) -> Vec<String> {
    let bytes = css.as_bytes();
    let mut refs = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if let Some(next) = skip_css_comment_at(css, index) {
            index = next;
            continue;
        }
        if let Some(next) = skip_css_string_at(bytes, index) {
            index = next;
            continue;
        }
        if let Some((maybe_url, next)) = read_css_import_at(css, index) {
            if let Some(url) = maybe_url.filter(|url| !url.is_empty()) {
                refs.push(url);
            }
            index = next;
            continue;
        }
        if let Some((url, next)) = read_css_url_at(css, index) {
            if !url.is_empty() {
                refs.push(url);
            }
            index = next;
            continue;
        }
        index += 1;
    }
    refs
}

fn skip_css_comment_at(css: &str, index: usize) -> Option<usize> {
    let bytes = css.as_bytes();
    (bytes.get(index) == Some(&b'/') && bytes.get(index + 1) == Some(&b'*'))
        .then(|| skip_past(css, index + 2, "*/"))
}

fn skip_css_string_at(bytes: &[u8], index: usize) -> Option<usize> {
    let byte = *bytes.get(index)?;
    matches!(byte, b'"' | b'\'').then(|| skip_css_string(bytes, index))
}

fn read_css_import_at(css: &str, index: usize) -> Option<(Option<String>, usize)> {
    let bytes = css.as_bytes();
    if bytes.get(index) != Some(&b'@')
        || !starts_ascii_case_insensitive(bytes, index + 1, b"import")
    {
        return None;
    }
    let cursor = skip_ascii_whitespace(bytes, index + 7);
    let Some(&quote @ (b'"' | b'\'')) = bytes.get(cursor) else {
        return Some((None, cursor));
    };
    let (value, next) = read_css_string(css, cursor, quote);
    Some((Some(value), next))
}

fn read_css_url_at(css: &str, index: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    if !starts_ascii_case_insensitive(bytes, index, b"url(")
        || is_css_ident_byte(bytes.get(index.wrapping_sub(1)).copied())
    {
        return None;
    }
    read_css_url(css, index + 4)
}

fn is_css_ident_byte(byte: Option<u8>) -> bool {
    matches!(byte, Some(b) if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn skip_css_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            return index + 1;
        }
        index += 1;
    }
    bytes.len()
}

fn read_css_string(css: &str, start: usize, quote: u8) -> (String, usize) {
    let bytes = css.as_bytes();
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            return (css[start + 1..index].to_string(), index + 1);
        }
        index += 1;
    }
    (css[start + 1..].to_string(), bytes.len())
}

fn read_css_url(css: &str, start: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    let mut cursor = skip_ascii_whitespace(bytes, start);
    if let Some(&quote @ (b'"' | b'\'')) = bytes.get(cursor) {
        let (value, after) = read_css_string(css, cursor, quote);
        let close = skip_ascii_whitespace(bytes, after);
        if bytes.get(close) == Some(&b')') {
            return Some((value, close + 1));
        }
        return Some((value, after));
    }
    let value_start = cursor;
    while cursor < bytes.len() && bytes[cursor] != b')' {
        cursor += 1;
    }
    let value = css[value_start..cursor].trim().to_string();
    Some((value, (cursor + 1).min(bytes.len())))
}

fn skip_ascii_whitespace(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    index
}

fn starts_ascii_case_insensitive(haystack: &[u8], start: usize, needle: &[u8]) -> bool {
    haystack
        .get(start..start + needle.len())
        .is_some_and(|slice| {
            slice
                .iter()
                .zip(needle)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        })
}

#[derive(Debug)]
enum Lookup {
    External,
    Found { target: String, fragment: String },
    Missing { logical: String },
    Escapes { reason: String },
    Invalid { reason: String },
}

struct LinkChecker<'a> {
    files: &'a BTreeSet<String>,
    html_ids: &'a BTreeMap<String, BTreeSet<String>>,
    errors: BTreeSet<String>,
}

impl<'a> LinkChecker<'a> {
    fn new(files: &'a BTreeSet<String>, html_ids: &'a BTreeMap<String, BTreeSet<String>>) -> Self {
        Self {
            files,
            html_ids,
            errors: BTreeSet::new(),
        }
    }

    fn validate(&mut self, refs: &[ExtractedRef], base_file: &str, referrer: &str) {
        for reference in refs {
            self.validate_one(reference, base_file, referrer);
        }
    }

    fn validate_one(&mut self, reference: &ExtractedRef, base_file: &str, referrer: &str) {
        match resolve_reference(&reference.raw, base_file, self.files) {
            Lookup::External => {}
            Lookup::Escapes { reason } => {
                self.errors.insert(format!(
                    "{referrer} has local reference '{}' that {reason}",
                    reference.raw
                ));
            }
            Lookup::Invalid { reason } => {
                self.errors.insert(format!(
                    "{referrer} has invalid local reference '{}': {reason}",
                    reference.raw
                ));
            }
            Lookup::Missing { logical } => {
                let noun = missing_reference_noun(reference.kind, &reference.raw, &logical);
                let action = if noun == "page" {
                    "links to"
                } else {
                    "references"
                };
                self.errors.insert(format!(
                    "{referrer} {action} missing local {noun} '{}'",
                    reference.raw
                ));
            }
            Lookup::Found { target, fragment } => {
                self.validate_fragment(referrer, &reference.raw, &target, &fragment);
            }
        }
    }

    fn validate_fragment(&mut self, referrer: &str, raw: &str, target: &str, fragment: &str) {
        if fragment.is_empty()
            || fragment.eq_ignore_ascii_case("top")
            || fragment.starts_with(":~:")
        {
            return;
        }
        let Some(ids) = self.html_ids.get(target) else {
            return;
        };
        if !ids.contains(fragment) {
            self.errors.insert(format!(
                "{referrer} links to missing fragment '#{fragment}' in '{target}' (from '{raw}')"
            ));
        }
    }

    fn into_errors(self) -> BTreeSet<String> {
        self.errors
    }
}

fn missing_reference_noun(kind: RefKind, raw: &str, logical: &str) -> &'static str {
    if kind == RefKind::Asset {
        return "asset";
    }
    let path = raw.split('#').next().unwrap_or(raw);
    let path = path.split('?').next().unwrap_or(path);
    let last = path.rsplit('/').next().unwrap_or(path);
    if path.is_empty() || path.ends_with('/') || Path::new(last).extension().is_none() {
        return "page";
    }
    if last.ends_with(".html") || last.ends_with(".htm") || logical.ends_with(".html") {
        return "page";
    }
    "asset"
}

fn resolve_reference(raw: &str, base_file: &str, files: &BTreeSet<String>) -> Lookup {
    let value = raw.trim();
    if value.is_empty() {
        return Lookup::Found {
            target: base_file.to_string(),
            fragment: String::new(),
        };
    }
    if is_external_reference(value) {
        return Lookup::External;
    }
    let (before_fragment, raw_fragment) = value.split_once('#').unwrap_or((value, ""));
    let fragment = match percent_decode(raw_fragment) {
        Ok(decoded) => decoded,
        Err(reason) => return Lookup::Invalid { reason },
    };
    let raw_path = before_fragment
        .split_once('?')
        .map(|(p, _)| p)
        .unwrap_or(before_fragment);
    if raw_path.is_empty() {
        return Lookup::Found {
            target: base_file.to_string(),
            fragment,
        };
    }
    let decoded_path = match percent_decode(raw_path) {
        Ok(decoded) => decoded,
        Err(reason) => return Lookup::Invalid { reason },
    };
    let root_relative = decoded_path.starts_with('/');
    let trailing_slash = decoded_path.ends_with('/');
    let normalized = match normalize_url_path(base_file, &decoded_path, root_relative) {
        Ok(path) => path,
        Err(reason) => return Lookup::Escapes { reason },
    };
    let candidates = reference_candidates(&normalized, trailing_slash);
    for candidate in &candidates {
        if files.contains(candidate) {
            return Lookup::Found {
                target: candidate.clone(),
                fragment,
            };
        }
    }
    Lookup::Missing {
        logical: candidates.last().cloned().unwrap_or(normalized),
    }
}

fn reference_candidates(normalized: &str, trailing_slash: bool) -> Vec<String> {
    let mut candidates = Vec::new();
    if normalized.is_empty() {
        candidates.push("index.html".to_string());
        return candidates;
    }
    if trailing_slash {
        candidates.push(format!("{normalized}/index.html"));
        return candidates;
    }
    candidates.push(normalized.to_string());
    candidates.push(format!("{normalized}/index.html"));
    if !normalized.ends_with(".html") && !normalized.ends_with(".htm") {
        candidates.push(format!("{normalized}.html"));
    }
    candidates
}

fn normalize_url_path(
    base_file: &str,
    raw_path: &str,
    root_relative: bool,
) -> Result<String, String> {
    let mut segments: Vec<&str> = if root_relative {
        Vec::new()
    } else {
        base_file
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').collect())
            .unwrap_or_default()
    };
    for segment in raw_path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    return Err("escapes the publish directory".to_string());
                }
            }
            other => segments.push(other),
        }
    }
    Ok(segments.join("/"))
}

fn is_external_reference(value: &str) -> bool {
    if value.starts_with("//") {
        return true;
    }
    let Some(colon) = value.find(':') else {
        return false;
    };
    let scheme = &value[..colon];
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn percent_decode(value: &str) -> Result<String, String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                decoded.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).map_err(|_| "percent-decoding did not produce UTF-8".to_string())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

impl fmt::Display for PublishPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} -> {}", self.key, self.output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;
    use tempfile::TempDir;

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn manifest(publish_toml: &str) -> Manifest {
        let content = format!(
            "[project]\nname = \"site\"\nversion = \"0.1.0\"\nentry = \"home.rbv\"\n\n\
             [web.pages]\nhome = \"home.rbv\"\nabout = \"about.rbv\"\n\n{publish_toml}"
        );
        Manifest::parse(&content).unwrap()
    }

    fn fake_compile(page: &PublishPage, out: &Path) -> Result<(), String> {
        let html = format!(
            "<!DOCTYPE html><html><body data-briev-page=\"{}\"><h1 id=\"top\">{} \
             <a href=\"about/index.html#team\">About</a></h1></body></html>",
            page.key, page.key
        );
        fs::write(out.join(format!("{}.html", page.source_stem)), html).unwrap();
        fs::write(out.join(format!("{}.ll", page.source_stem)), "intermediate").unwrap();
        fs::write(
            out.join(format!("{}.d.ts", page.source_stem)),
            "intermediate",
        )
        .unwrap();
        fs::write(out.join(format!("{}.page.json", page.source_stem)), "{}").unwrap();
        if page.source_stem == "home" {
            fs::write(
                out.join("home.html"),
                "<!DOCTYPE html><html><body><h1 id=\"top\">home</h1>\
                 <a href=\"about/index.html#team\">About</a>\
                 <img src=\"assets/logo.svg\"><a href=\"https://example.invalid/never\">external</a></body></html>",
            )
            .unwrap();
        }
        if page.source_stem == "about" {
            fs::write(
                out.join("about.html"),
                "<!DOCTYPE html><html><body><h1 id=\"team\">about</h1>\
                 <a href=\"../index.html#top\">Home</a></body></html>",
            )
            .unwrap();
        }
        Ok(())
    }

    fn publish_toml() -> &'static str {
        r#"
[web.publish]
dir = "dist"

[web.publish.pages]
home = "index.html"
about = "about/index.html"

[web.publish.assets]
"assets/logo.svg" = "static/logo.svg"

[web.publish.downloads]
"downloads/home.rbv" = "home.rbv"
"#
    }

    #[test]
    fn bundles_assets_and_downloads_deterministically_and_removes_stale_files() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        write(&tmp.path().join("static/logo.svg"), "<svg/>");
        write(&tmp.path().join("private.txt"), "do not publish");
        let manifest = manifest(publish_toml());
        let report = publish_site(tmp.path(), &manifest, false, fake_compile).unwrap();
        assert_eq!(report.pages, 2);
        let first = snapshot(&tmp.path().join("dist"));
        assert!(first.contains_key("index.html"));
        assert!(first.contains_key("about/index.html"));
        assert!(first.contains_key("assets/logo.svg"));
        assert!(first.contains_key("downloads/home.rbv"));
        assert!(first.contains_key("nav.html"));
        assert!(first.contains_key("nav.json"));
        assert!(!first.contains_key("private.txt"));
        assert!(!first.contains_key("home.ll"));
        assert!(
            first
                .keys()
                .all(|path| !path.ends_with(".rbv") || path.starts_with("downloads/"))
        );

        write(&tmp.path().join("dist/stale.html"), "stale");
        publish_site(tmp.path(), &manifest, false, fake_compile).unwrap();
        assert_eq!(first, snapshot(&tmp.path().join("dist")));
    }

    #[test]
    fn split_mode_publishes_runtime_siblings_only() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        write(&tmp.path().join("static/logo.svg"), "<svg/>");
        let manifest = manifest(publish_toml());
        let builder = |page: &PublishPage, out: &Path| {
            fake_compile(page, out)?;
            fs::write(out.join(format!("{}.mjs", page.source_stem)), "mjs").unwrap();
            fs::write(out.join(format!("{}.wasm", page.source_stem)), "wasm").unwrap();
            fs::write(out.join(format!("{}.css", page.source_stem)), "css").unwrap();
            Ok(())
        };
        publish_site(tmp.path(), &manifest, true, builder).unwrap();
        let files = snapshot(&tmp.path().join("dist"));
        assert!(files.contains_key("home.mjs"));
        assert!(files.contains_key("home.wasm"));
        assert!(files.contains_key("home.css"));
        assert!(files.contains_key("about/about.mjs"));
        assert!(!files.keys().any(|path| path.ends_with(".ll")
            || path.ends_with(".d.ts")
            || path.ends_with(".page.json")));
    }

    #[test]
    fn collisions_name_both_referring_pages() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        let config = r#"
[web.publish]
dir = "dist"
[web.publish.pages]
home = "index.html"
about = "index.html"
"#;
        let manifest = manifest(config);
        let error = publish_site(tmp.path(), &manifest, false, fake_compile).unwrap_err();
        assert!(error.contains("output collision at 'index.html'"));
        assert!(error.contains("page 'about'"));
        assert!(error.contains("page 'home'"));
    }

    #[test]
    fn split_runtime_collisions_name_the_referring_pages() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("x/page.rbv"), "home");
        write(&tmp.path().join("y/page.rbv"), "about");
        let source = r#"
[project]
name = "site"
version = "0.1.0"
entry = "x/page.rbv"
[web.pages]
home = "x/page.rbv"
about = "y/page.rbv"
[web.publish]
dir = "dist"
[web.publish.pages]
home = "a/first.html"
about = "a/second.html"
"#;
        let manifest = Manifest::parse(source).unwrap();
        let builder = |page: &PublishPage, out: &Path| {
            fake_compile(page, out)?;
            fs::write(out.join("page.mjs"), "runtime").unwrap();
            Ok(())
        };
        let error = publish_site(tmp.path(), &manifest, true, builder).unwrap_err();
        assert!(
            error.contains("split runtime asset for page 'about'"),
            "{error}"
        );
        assert!(
            error.contains("split runtime asset for page 'home'"),
            "{error}"
        );
    }

    #[test]
    fn missing_page_fragment_and_asset_report_the_referring_page() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        write(&tmp.path().join("static/logo.svg"), "<svg/>");
        write(
            &tmp.path().join("static/site.css"),
            ".hero { background: url(missing-from-css.png); }",
        );
        let config = r#"
[web.publish]
dir = "dist"
[web.publish.pages]
home = "index.html"
about = "about/index.html"
[web.publish.assets]
"assets/logo.svg" = "static/logo.svg"
"assets/site.css" = "static/site.css"
"#;
        let manifest = manifest(config);
        let builder = |page: &PublishPage, out: &Path| {
            let html = if page.key == "home" {
                "<a href=\"missing.html\">missing page</a>\
                 <a href=\"about/index.html#nope\">missing fragment</a>\
                 <img src=\"assets/missing.png\">\
                 <script src=\"assets/app.js\"></script>\
                 <a href=\"https://example.invalid/never\">external</a>"
            } else {
                "<h1 id=\"team\">about</h1>"
            };
            fs::write(out.join(format!("{}.html", page.source_stem)), html).unwrap();
            Ok(())
        };
        let error = publish_site(tmp.path(), &manifest, false, builder).unwrap_err();
        assert!(error.contains("page 'home'"));
        assert!(error.contains("missing local page 'missing.html'"));
        assert!(error.contains("missing fragment '#nope'"));
        assert!(error.contains("missing local asset 'assets/missing.png'"));
        assert!(error.contains("missing local asset 'assets/app.js'"));
        assert!(error.contains(
            "asset 'assets/site.css' references missing local asset 'missing-from-css.png'"
        ));
        assert!(!error.contains("example.invalid"));
    }

    #[test]
    fn failed_rebuild_preserves_previous_publication() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        write(&tmp.path().join("static/logo.svg"), "<svg/>");
        let manifest = manifest(publish_toml());
        publish_site(tmp.path(), &manifest, false, fake_compile).unwrap();
        let before = snapshot(&tmp.path().join("dist"));
        let broken = |_page: &PublishPage, _out: &Path| Err("synthetic failure".to_string());
        let error = publish_site(tmp.path(), &manifest, false, broken).unwrap_err();
        assert!(error.contains("synthetic failure"));
        assert_eq!(before, snapshot(&tmp.path().join("dist")));
    }

    #[test]
    fn rejects_escaping_public_paths_and_source_absent_assets() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        let config = r#"
[web.publish]
dir = "../outside"
[web.publish.pages]
home = "index.html"
about = "about/index.html"
"#;
        let error = publish_site(tmp.path(), &manifest(config), false, fake_compile).unwrap_err();
        assert!(error.contains("must not contain"));
    }

    #[test]
    fn parses_document_refs_fragments_and_css_urls() {
        let html = r#"<html><head><title><a href="not-a-ref"></a></title>
<link rel="icon" href="assets/icon.svg"></head>
<body id="top" style="background:url('assets/bg.png')">
<a href="about/#intro">about</a>
<img srcset="a.png 1x, data:image/png;base64,AAAA 2x, b.png 2x">
<script src="assets/app.js"></script>
<object data="assets/movie.bin"></object>
<style>.x { background: url("assets/x.svg"); }</style>
</body></html>"#;
        let parsed = parse_html_document(html);
        let raws: Vec<String> = parsed.refs.iter().map(|r| r.raw.clone()).collect();
        assert!(raws.contains(&"assets/icon.svg".to_string()));
        assert!(raws.contains(&"about/#intro".to_string()));
        assert!(raws.contains(&"a.png".to_string()));
        assert!(raws.contains(&"b.png".to_string()));
        assert!(raws.contains(&"assets/app.js".to_string()));
        assert!(raws.contains(&"assets/movie.bin".to_string()));
        assert!(raws.contains(&"assets/bg.png".to_string()));
        assert!(!raws.contains(&"not-a-ref".to_string()));
        assert!(!raws.iter().any(|raw| raw.starts_with("data:")));
        assert!(raws.contains(&"assets/x.svg".to_string()));
        assert!(parsed.ids.contains("top"));
    }

    #[test]
    fn resolves_relative_paths_and_rejects_escape() {
        let files = ["index.html", "about/index.html", "assets/logo.svg"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let found = resolve_reference("../assets/logo.svg?x=1#icon", "about/index.html", &files);
        assert!(matches!(found, Lookup::Found { target, .. } if target == "assets/logo.svg"));
        let escaped = resolve_reference("../../secret", "about/index.html", &files);
        assert!(matches!(escaped, Lookup::Escapes { .. }));
    }

    #[test]
    fn rejects_publish_directory_that_contains_inputs() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("src/home.rbv"), "home");
        write(&tmp.path().join("src/about.rbv"), "about");
        let source = r#"
[project]
name = "site"
version = "0.1.0"
entry = "src/home.rbv"
[web.pages]
home = "src/home.rbv"
about = "src/about.rbv"
[web.publish]
dir = "src"
[web.publish.pages]
home = "index.html"
about = "about/index.html"
"#;
        let manifest = Manifest::parse(source).unwrap();
        let error = publish_site(tmp.path(), &manifest, false, fake_compile).unwrap_err();
        assert!(
            error.contains("contains declared input page 'home'"),
            "{error}"
        );
    }

    #[test]
    fn rejects_unlinkable_output_characters_and_directory_collisions() {
        let tmp = TempDir::new().unwrap();
        write(&tmp.path().join("home.rbv"), "home");
        write(&tmp.path().join("about.rbv"), "about");
        let delimiter_config = r#"
[web.publish]
dir = "dist"
[web.publish.pages]
home = "index.html?bad"
about = "about/index.html"
"#;
        let error =
            publish_site(tmp.path(), &manifest(delimiter_config), false, fake_compile).unwrap_err();
        assert!(error.contains("URL delimiters"), "{error}");

        write(&tmp.path().join("static/logo.svg"), "<svg/>");
        let collision_config = r#"
[web.publish]
dir = "dist"
[web.publish.pages]
home = "home"
about = "about/index.html"
[web.publish.assets]
"home/logo.svg" = "static/logo.svg"
"#;
        let error =
            publish_site(tmp.path(), &manifest(collision_config), false, fake_compile).unwrap_err();
        assert!(
            error.contains("blocks directory needed by 'home/logo.svg'"),
            "{error}"
        );
    }

    fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
        list_public_files(root)
            .unwrap()
            .into_iter()
            .map(|path| {
                let bytes = fs::read(root.join(&path)).unwrap();
                (path, bytes)
            })
            .collect()
    }
}
