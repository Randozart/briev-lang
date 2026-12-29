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

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum CacheError {
    #[error("Cache directory error: {0}")]
    DirectoryError(String),
    #[error("Serialization error: {0}")]
    SerializationError(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileCache {
    pub source_hash: String,
    pub interface_hash: String,
    pub ast_valid: bool,
    pub types_valid: bool,
    /// Legacy in-memory flag. A source update or disk record cannot prove a claim.
    #[serde(skip)]
    pub proofs_valid: bool,
    pub last_modified: std::time::SystemTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleCache {
    pub source_hash: String,
    pub interface_hash: String,
    pub ast: Option<String>,
    pub types: Option<String>,
    /// Untrusted serialized evidence. Consumers must replay it against live premises.
    pub proofs: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheManifest {
    pub version: String,
    pub files: HashMap<String, FileCache>,
    /// Required since 2026-12-30. An absent key has unknown imports. An
    /// empty set means resolution proved this file imports nothing.
    pub imports: HashMap<String, BTreeSet<String>>,
    pub interface_hashes: HashMap<String, String>,
}

pub struct CacheManager {
    cache_dir: PathBuf,
    manifest: CacheManifest,
}

impl CacheManager {
    pub fn new(cache_dir: PathBuf) -> Result<Self, CacheError> {
        if !cache_dir.exists() {
            fs::create_dir_all(&cache_dir)?;
        }

        let modules_dir = cache_dir.join("modules");
        if !modules_dir.exists() {
            fs::create_dir_all(&modules_dir)?;
        }

        let manifest_path = cache_dir.join("manifest.json");
        let manifest = match fs::read(manifest_path) {
            Ok(bytes) => serde_json::from_slice::<CacheManifest>(&bytes)
                .ok()
                .filter(|data| data.version == env!("CARGO_PKG_VERSION"))
                .unwrap_or_default(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => CacheManifest::default(),
            Err(err) => return Err(err.into()),
        };

        Ok(CacheManager {
            cache_dir,
            manifest,
        })
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn source_hash(&self, source: &str) -> String {
        let hash = blake3::hash(source.as_bytes());
        hash.to_hex().to_string()
    }

    pub fn interface_hash(&self, exports: &str) -> String {
        let hash = blake3::hash(exports.as_bytes());
        hash.to_hex().to_string()
    }

    /// Source and invalidation check only. Callers must still validate dependencies.
    pub fn is_file_cache_valid(&self, file_path: &str, current_source: &str) -> bool {
        let current_hash = self.source_hash(current_source);
        if let Some(cache) = self.manifest.files.get(file_path) {
            cache.ast_valid && cache.types_valid && cache.source_hash == current_hash
        } else {
            false
        }
    }

    pub fn is_interface_changed(&self, file_path: &str, new_interface_hash: &str) -> bool {
        if let Some(cached) = self.manifest.interface_hashes.get(file_path) {
            cached != new_interface_hash
        } else {
            true
        }
    }

    pub fn update_file_cache(&mut self, file_path: String, source: &str, interface_hash: String) {
        self.manifest.imports.remove(&file_path);
        let known = self.manifest.interface_hashes.contains_key(&file_path)
            || self
                .manifest
                .imports
                .values()
                .any(|deps| deps.contains(&file_path));
        if known && self.is_interface_changed(&file_path, &interface_hash) {
            self.invalidate_importers(&self.get_dependents(&file_path));
        }
        let source_hash = self.source_hash(source);

        let file_cache = FileCache {
            source_hash,
            interface_hash: interface_hash.clone(),
            ast_valid: true,
            types_valid: true,
            proofs_valid: false,
            last_modified: std::time::SystemTime::now(),
        };

        self.manifest.files.insert(file_path.clone(), file_cache);
        self.manifest
            .interface_hashes
            .insert(file_path, interface_hash);
    }

    /// Publish a checked module and its complete resolved direct imports.
    /// Paths must use the same identities as the manifest file keys.
    pub fn update_with_imports(
        &mut self,
        file_path: String,
        source: &str,
        interface_hash: String,
        imports: BTreeSet<String>,
    ) {
        self.update_file_cache(file_path.clone(), source, interface_hash);
        self.manifest.imports.insert(file_path, imports);
    }

    pub fn invalidate_file(&mut self, file_path: &str) {
        if let Some(cache) = self.manifest.files.get_mut(file_path) {
            cache.ast_valid = false;
            cache.types_valid = false;
            cache.proofs_valid = false;
        }
    }

    pub fn invalidate_importers(&mut self, importers: &[String]) {
        for importer in importers {
            self.invalidate_file(importer);
        }
    }

    pub fn get_module_cache(&self, name: &str) -> Option<ModuleCache> {
        let path = self
            .cache_dir
            .join("modules")
            .join(format!("{}.json", name));
        if path.exists() {
            let content = fs::read_to_string(&path).ok()?;
            serde_json::from_str(&content).ok()
        } else {
            None
        }
    }

    pub fn save_module_cache(&self, name: &str, cache: &ModuleCache) -> Result<(), CacheError> {
        let path = self
            .cache_dir
            .join("modules")
            .join(format!("{}.json", name));
        let content = serde_json::to_string_pretty(cache)
            .map_err(|e| CacheError::SerializationError(e.to_string()))?;
        fs::write(&path, content)?;
        Ok(())
    }

    pub fn save(&self) -> Result<(), CacheError> {
        let manifest_path = self.cache_dir.join("manifest.json");
        let content = serde_json::to_string_pretty(&self.manifest)
            .map_err(|e| CacheError::SerializationError(e.to_string()))?;
        fs::write(&manifest_path, content)?;
        Ok(())
    }

    /// Transitive reverse closure, excluding the root even on cycles.
    /// Legacy writers provide no edges and may depend on any changed file.
    pub fn get_dependents(&self, file_path: &str) -> Vec<String> {
        let mut readers = HashMap::<&str, Vec<&str>>::new();
        let mut pending = vec![file_path];
        for name in self.manifest.files.keys() {
            let Some(imports) = self.manifest.imports.get(name) else {
                pending.push(name);
                continue;
            };
            imports
                .iter()
                .for_each(|dep| readers.entry(dep).or_default().push(name));
        }
        let mut seen = BTreeSet::new();
        while let Some(dep) = pending.pop() {
            if seen.insert(dep) {
                pending.extend(readers.remove(dep).unwrap_or_default());
            }
        }
        seen.remove(file_path);
        seen.into_iter().map(str::to_owned).collect()
    }

    pub fn clear(&mut self) {
        self.manifest = CacheManifest::default();
        let modules_dir = self.cache_dir.join("modules");
        if modules_dir.exists() {
            let _ = fs::remove_dir_all(&modules_dir);
            let _ = fs::create_dir_all(&modules_dir);
        }
    }

    pub fn manifest(&self) -> &CacheManifest {
        &self.manifest
    }
}

impl Default for CacheManifest {
    fn default() -> Self {
        CacheManifest {
            version: env!("CARGO_PKG_VERSION").to_string(),
            files: HashMap::new(),
            imports: HashMap::new(),
            interface_hashes: HashMap::new(),
        }
    }
}

pub struct InterfaceHasher {
    exports: Vec<String>,
    signatures: Vec<String>,
    types: Vec<String>,
}

impl InterfaceHasher {
    pub fn new() -> Self {
        InterfaceHasher {
            exports: Vec::new(),
            signatures: Vec::new(),
            types: Vec::new(),
        }
    }

    pub fn add_export(&mut self, name: &str) {
        self.exports.push(name.to_string());
    }

    pub fn add_signature(&mut self, sig: &str) {
        self.signatures.push(sig.to_string());
    }

    pub fn add_type(&mut self, ty: &str) {
        self.types.push(ty.to_string());
    }

    fn hash_group(hash: &mut blake3::Hasher, group: &[String]) {
        hash.update(&(group.len() as u64).to_le_bytes());
        for item in group {
            hash.update(&(item.len() as u64).to_le_bytes());
            hash.update(item.as_bytes());
        }
    }

    pub fn compute_hash(&self) -> String {
        let mut hash = blake3::Hasher::new();
        hash.update(b"briev-interface-v2");
        for group in [&self.exports, &self.signatures, &self.types] {
            Self::hash_group(&mut hash, group);
        }
        hash.finalize().to_hex().to_string()
    }
}

impl Default for InterfaceHasher {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_source_hashing() {
        let tmp = TempDir::new().unwrap();
        let cache = CacheManager::new(tmp.path().to_path_buf()).unwrap();

        let hash1 = cache.source_hash("let x = 1;");
        let hash2 = cache.source_hash("let x = 1;");
        let hash3 = cache.source_hash("let x = 2;");

        assert_eq!(hash1, hash2);
        assert_ne!(hash1, hash3);
    }

    #[test]
    fn test_cache_validity() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().to_path_buf()).unwrap();

        let source = "let x = 1;";
        assert!(!cache.is_file_cache_valid("test.bv", source));

        cache.update_file_cache("test.bv".to_string(), source, "iface1".to_string());
        assert!(cache.is_file_cache_valid("test.bv", source));

        let new_source = "let x = 2;";
        assert!(!cache.is_file_cache_valid("test.bv", new_source));
    }

    #[test]
    fn test_interface_change_detection() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().to_path_buf()).unwrap();

        cache.update_file_cache("test.bv".to_string(), "source", "iface_v1".to_string());

        assert!(!cache.is_interface_changed("test.bv", "iface_v1"));
        assert!(cache.is_interface_changed("test.bv", "iface_v2"));
    }

    #[test]
    fn test_invalidate_importers_marks_only_importers_invalid() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().to_path_buf()).unwrap();
        cache.update_file_cache("dep.bv".to_string(), "dep", "dep_iface".to_string());
        cache.update_file_cache("importer.bv".to_string(), "import", "imp_iface".to_string());

        cache.invalidate_importers(&["importer.bv".to_string()]);

        let manifest = cache.manifest();
        let dep = manifest.files.get("dep.bv").unwrap();
        assert!(dep.ast_valid && dep.types_valid);
        assert!(!dep.proofs_valid);
        let importer = manifest.files.get("importer.bv").unwrap();
        assert!(!importer.ast_valid && !importer.types_valid && !importer.proofs_valid);
    }

    #[test]
    fn invalidation_survives_reopen_with_unchanged_source() {
        let tmp = TempDir::new().unwrap();
        let open = || CacheManager::new(tmp.path().to_path_buf()).unwrap();
        let mut cache = open();
        cache.update_file_cache("caller".into(), "body", "iface".into());
        cache.save().unwrap();
        assert!(open().is_file_cache_valid("caller", "body"));
        cache.invalidate_importers(&["caller".into()]);
        cache.save().unwrap();
        assert!(!open().is_file_cache_valid("caller", "body"));
    }

    #[test]
    fn persisted_claim_cannot_establish_a_proof() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().to_path_buf()).unwrap();
        cache.update_file_cache("caller".into(), "body", "iface".into());
        let mut manifest = serde_json::to_value(cache.manifest()).unwrap();
        manifest["files"]["caller"]["proofs_valid"] = true.into();
        let path = tmp.path().join("manifest.json");
        fs::write(&path, manifest.to_string()).unwrap();
        let reopened = CacheManager::new(tmp.path().to_path_buf()).unwrap();
        assert!(reopened.is_file_cache_valid("caller", "body"));
        assert!(!reopened.manifest().files["caller"].proofs_valid);
        manifest["version"] = "incompatible".into();
        fs::write(&path, manifest.to_string()).unwrap();
        let stale = CacheManager::new(tmp.path().to_path_buf()).unwrap();
        assert!(!stale.is_file_cache_valid("caller", "body"));
        fs::write(&path, [0xff]).unwrap();
        let corrupt = CacheManager::new(tmp.path().to_path_buf()).unwrap();
        assert!(!corrupt.is_file_cache_valid("caller", "body"));
    }

    #[test]
    fn unknown_imports_cannot_be_excluded_by_equal_interfaces() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().into()).unwrap();
        for path in ["dep", "caller"] {
            cache.update_file_cache(path.into(), path, "same".into());
        }
        assert_eq!(cache.get_dependents("dep"), ["caller"]);
        cache.update_file_cache("dep".into(), "edited", "changed".into());
        assert!(!cache.is_file_cache_valid("caller", "caller"));
    }

    #[test]
    fn interface_records_keep_group_and_item_boundaries() {
        let mut a = InterfaceHasher::new();
        a.add_export("a");
        a.add_export("b");
        let mut b = InterfaceHasher::new();
        b.add_export("a");
        b.add_signature("b");
        b.add_signature("");
        let mut c = InterfaceHasher::new();
        c.add_export("a\nb");
        assert_ne!(a.compute_hash(), b.compute_hash());
        assert_ne!(a.compute_hash(), c.compute_hash());
    }

    #[test]
    fn first_publication_invalidates_an_already_recorded_reader() {
        let tmp = TempDir::new().unwrap();
        let mut cache = CacheManager::new(tmp.path().into()).unwrap();
        cache.update_with_imports(
            "caller".into(),
            "source",
            "same".into(),
            BTreeSet::from(["dep".into()]),
        );
        assert!(cache.is_file_cache_valid("caller", "source"));
        cache.update_file_cache("dep".into(), "first", "same".into());
        assert!(!cache.is_file_cache_valid("caller", "source"));
    }

    #[test]
    fn invalidation_follows_resolved_edges_across_reopen_and_replacement() {
        let tmp = TempDir::new().unwrap();
        let open = || CacheManager::new(tmp.path().into()).unwrap();
        let mut cache = open();
        for (name, deps) in [
            ("root", &["top"][..]),
            ("left", &["root"]),
            ("right", &["root"]),
            ("top", &["left", "right"]),
            ("other", &[]),
            ("same", &[]),
        ] {
            let interface = if name == "other" { "different" } else { "same" };
            cache.update_with_imports(
                name.into(),
                name,
                interface.into(),
                deps.iter().map(|s| s.to_string()).collect(),
            );
        }
        cache.save().unwrap();
        let mut cache = open();
        assert_eq!(cache.get_dependents("root"), ["left", "right", "top"]);
        cache.update_with_imports("root".into(), "edit", "same".into(), BTreeSet::new());
        assert!(cache.is_file_cache_valid("top", "top"));
        cache.update_with_imports("left".into(), "left", "same".into(), BTreeSet::new());
        assert_eq!(cache.get_dependents("root"), ["right", "top"]);
        cache.update_with_imports("root".into(), "change", "new".into(), BTreeSet::new());
        cache.save().unwrap();
        let cache = open();
        for name in ["right", "top"] {
            assert!(!cache.is_file_cache_valid(name, name));
        }
        for name in ["left", "other", "same"] {
            assert!(cache.is_file_cache_valid(name, name));
        }
        let mut legacy = serde_json::to_value(cache.manifest()).unwrap();
        legacy.as_object_mut().unwrap().remove("imports");
        fs::write(tmp.path().join("manifest.json"), legacy.to_string()).unwrap();
        assert!(!open().is_file_cache_valid("root", "change"));
    }
}
