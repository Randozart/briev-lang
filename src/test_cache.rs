//! Fixture cache. Only the parent can mark an artifact reusable.
use crate as briev_compiler;
use briev_compiler::{import_resolver::ImportResolver, pipeline::BuildOptions};
use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const REQUEST: &str = "BRIEVC_TEST_DEPENDENCIES";
const INPUTS: &str = ".test-inputs.json";
pub const STAMP: &str = ".test-fingerprint";
/// 2026-12-26 (blood-adoption P3): the key's domain version. The fingerprint
/// algorithm is a domain of its own; a structural change to key construction
/// (new input classes, new ordering) bumps this to `v2` so pre-bump stamps
/// cannot hit under post-bump semantics. The compiler digest is already
/// embedded in the key, so compiler-image changes invalidate stamps on
/// their own — this tag covers *this file's* logic changing while the
/// shipped compiler image does not. The LLVM smoke variant adds its own
/// variant tag on top of the native base (`llvm()` below).
const KEY_VERSION: &[u8] = b"test-fingerprint-v1";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Inputs {
    files: Vec<PathBuf>,
    absent: Vec<PathBuf>,
    #[serde(default)]
    env: BTreeMap<String, Option<String>>,
}

impl Inputs {
    pub fn requested(
        opts: &BuildOptions,
        resolver: &ImportResolver,
        mut files: Vec<PathBuf>,
    ) -> Option<Self> {
        let out = opts.out_dir.as_deref()?;
        if std::env::var_os(REQUEST).as_deref() != Some(out.as_ref())
            || resolver.accelerated_module.is_some()
        {
            return None;
        }
        files.extend(resolver.modules.iter().map(|m| m.source_path.clone()));
        files.extend(resolver.input_files.iter().cloned());
        files.extend(resolver.bad_imports.iter().cloned());
        files.extend(opts.extra_objects.iter().cloned());
        Some(Self {
            files,
            absent: resolver.missing_candidates.clone(),
            env: briev_compiler::plugin::env_plugin::take_compile_env_reads(),
        })
    }

    pub fn write(mut self, opts: &BuildOptions) {
        self.files.sort();
        self.files.dedup();
        self.absent.sort();
        self.absent.dedup();
        if let (Some(out), Ok(data)) = (&opts.out_dir, serde_json::to_vec(&self)) {
            let _ = fs::write(Path::new(out).join(INPUTS), data);
        }
    }

    // GNU ld reports failed probes as well as opened archives, shared objects
    // and linker scripts (including their nested inputs). Do not canonicalize:
    // retargeting a symlink must change the bytes read at the next lookup.
    fn trace(&mut self, stdout: &[u8], libs: &[String]) -> Option<()> {
        let text = std::str::from_utf8(stdout).ok()?;
        if !text.starts_with("GNU ld ") {
            return None;
        }
        let first = self.files.len();
        for attempt in text
            .lines()
            .filter_map(|line| line.strip_prefix("attempt to open "))
        {
            let (name, status) = attempt.rsplit_once(' ')?;
            let path = PathBuf::from(name);
            match status {
                "failed" => self.absent.push(path),
                // Clang and the LTO plugin remove their temporary objects on exit.
                "succeeded" if path.extension().is_some_and(|ext| ext == "o") && !path.exists() => {
                    continue;
                }
                "succeeded" => self.files.push(path),
                _ => return None,
            }
        }
        for lib in libs {
            let so = format!("lib{lib}.so");
            let archive = format!("lib{lib}.a");
            if !self.files[first..]
                .iter()
                .any(|p| p.ends_with(&so) || p.ends_with(&archive))
            {
                return None;
            }
        }
        Some(())
    }
}

pub fn write_requested(deps: Option<Inputs>, opts: &BuildOptions) {
    if let Some(deps) = deps {
        deps.write(opts);
    }
}

/// Observe the real link only for cacheable test builds with named libraries.
/// Unknown trace formats still produce a runnable binary but never a cache hit.
pub fn link(
    mut cmd: Command,
    libs: &[String],
    deps: &mut Option<Inputs>,
) -> io::Result<std::process::ExitStatus> {
    if deps.is_none() || libs.is_empty() {
        return cmd.status();
    }
    if !cfg!(target_os = "linux") {
        *deps = None;
        return cmd.status();
    }
    let out = cmd
        .env("LC_ALL", "C")
        .arg("-Wl,--verbose")
        .stderr(std::process::Stdio::inherit())
        .output()?;
    if deps
        .as_mut()
        .and_then(|d| d.trace(&out.stdout, libs))
        .is_none()
    {
        *deps = None;
    }
    Ok(out.status)
}

fn digest(path: &Path) -> io::Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(File::open(path)?)?;
    Ok(hash.finalize())
}

// 2026-12-21: reuse a compiler hash only for the same filesystem revision.
// Retire this memo when a test batch pins its compiler image.
fn compiler_digest(path: &Path) -> Option<blake3::Hash> {
    if !path.is_absolute() {
        return None;
    }
    #[cfg(not(unix))]
    {
        return digest(path).ok();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        type Meta = (u64, u64, u64, i64, i64, i64, i64);
        type Key = (PathBuf, Meta);
        static COMPILER: std::sync::Mutex<Option<(Key, blake3::Hash)>> =
            std::sync::Mutex::new(None);
        let meta = |metadata: &fs::Metadata| -> Meta {
            (
                metadata.dev(),
                metadata.ino(),
                metadata.len(),
                metadata.ctime(),
                metadata.ctime_nsec(),
                metadata.mtime(),
                metadata.mtime_nsec(),
            )
        };
        let path = path.canonicalize().ok()?;
        let before = fs::metadata(&path).ok()?;
        let key = (path, meta(&before));
        let mut memo = COMPILER.lock().unwrap_or_else(|error| error.into_inner());
        if let Some((cached, hash)) = memo.as_ref()
            && cached == &key
        {
            return Some(*hash);
        }
        let hash = digest(&key.0).ok()?;
        let after = fs::metadata(&key.0).ok()?;
        if meta(&after) != key.1 {
            return None;
        }
        *memo = Some((key, hash));
        Some(hash)
    }
}

fn add_file(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    hash.update(&serde_json::to_vec(path)?);
    hash.update(digest(path)?.as_bytes());
    Ok(())
}

fn add_tree(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    add_tree_checked(hash, path, &mut HashSet::new())
}

fn add_symlink_target(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    hash.update(b"symlink");
    hash.update(&serde_json::to_vec(path)?);
    hash.update(&serde_json::to_vec(&fs::read_link(path)?)?);
    Ok(())
}

fn add_symlink(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    add_symlink_target(hash, path)?;
    if path.is_file() {
        add_file(hash, path)?;
    }
    Ok(())
}

fn add_tree_entry(
    hash: &mut blake3::Hasher,
    path: &Path,
    visited: &mut HashSet<PathBuf>,
) -> io::Result<()> {
    if path.is_dir() {
        return add_tree_checked(hash, path, visited);
    }
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return add_symlink(hash, path);
    }
    add_file(hash, path)
}

fn add_tree_checked(
    hash: &mut blake3::Hasher,
    path: &Path,
    visited: &mut HashSet<PathBuf>,
) -> io::Result<()> {
    // Distinguish an absent directory from an empty one: both can select a
    // different resolution rung even when there are no files to hash.
    hash.update(b"tree");
    hash.update(&serde_json::to_vec(path)?);
    if !path.try_exists()? {
        hash.update(b"absent");
        return Ok(());
    }
    let key = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(key.clone()) {
        hash.update(b"cycle");
        return Ok(());
    }
    hash.update(b"present");
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        add_symlink_target(hash, path)?;
    }
    let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        add_tree_entry(hash, &entry.path(), visited)?;
    }
    visited.remove(&key);
    Ok(())
}

fn add_resource_inputs(hash: &mut blake3::Hasher, root: &Path) -> io::Result<()> {
    for dir in ["config", "plugins", "lib/runtime", "lib/boards"] {
        add_tree(hash, &root.join(dir))?;
    }
    Ok(())
}

fn relevant_build_env(key: &OsStr) -> bool {
    let key = key.to_string_lossy();
    (key.starts_with("BRIEV_") && !key.starts_with("BRIEV_TEST_"))
        || matches!(
            key.as_ref(),
            "PATH"
                | "CC"
                | "CFLAGS"
                | "C_INCLUDE_PATH"
                | "CPLUS_INCLUDE_PATH"
                | "LIBRARY_PATH"
                | "CPATH"
                | "LD_LIBRARY_PATH"
                | "LD_PRELOAD"
                | "CARGO_MANIFEST_DIR"
                | "HOME"
                | "XDG_CONFIG_HOME"
                | "XDG_DATA_HOME"
        )
}

fn effective_build_env(cmd: &Command) -> BTreeMap<OsString, Option<OsString>> {
    let mut env: BTreeMap<OsString, Option<OsString>> = std::env::vars_os()
        .filter(|(key, _)| relevant_build_env(key))
        .map(|(key, value)| (key, Some(value)))
        .collect();
    // Explicit Command overrides (including fixture `// ENV:` directives) are
    // part of the build environment even when the parent process lacks them.
    for (key, value) in cmd.get_envs() {
        env.insert(key.to_os_string(), value.map(OsStr::to_os_string));
    }
    env
}

pub struct Cache<'a> {
    scratch: &'a Path,
    source: &'a Path,
    program: PathBuf,
    executable: bool,
    key: blake3::Hasher,
    env: BTreeMap<OsString, Option<OsString>>,
}

fn add_argument_inputs(args: &[&OsStr], hash: &mut blake3::Hasher) -> io::Result<()> {
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args[index].to_str() else {
            index += 1;
            continue;
        };
        let value = args.get(index + 1).map(Path::new);
        match arg {
            "--config-dir" => {
                add_tree(
                    hash,
                    value.ok_or_else(|| io::Error::other("missing --config-dir value"))?,
                )?;
                index += 2;
            }
            "--sysquery-file" | "--linker-script" => {
                add_file(
                    hash,
                    value.ok_or_else(|| io::Error::other("missing file argument value"))?,
                )?;
                index += 2;
            }
            _ => index += 1,
        }
    }
    Ok(())
}

impl<'a> Cache<'a> {
    pub fn new(cmd: &Command, scratch: &'a Path, source: &'a Path) -> Option<Self> {
        let program = Path::new(cmd.get_program());
        if !program.is_absolute() {
            return None;
        }
        // 2026-12-22: identical drivers can resolve different adjacent resources.
        // Include both the invocation and resolved path until all such inputs
        // are independently recorded by the driver.
        let compiler_location = fs::canonicalize(program).ok()?;
        let compiler = compiler_digest(&compiler_location)?;
        let cwd = std::env::current_dir().ok()?;
        if matches!(cmd.get_current_dir(), Some(dir) if dir != cwd.as_path()) {
            return None;
        }
        let mut key = blake3::Hasher::new();
        key.update(KEY_VERSION);
        key.update(compiler.as_bytes());
        let env = effective_build_env(cmd);
        let args: Vec<_> = cmd.get_args().collect();
        let env_entries: Vec<_> = env.iter().collect();
        key.update(
            &serde_json::to_vec(&(
                cwd,
                cmd.get_program(),
                &compiler_location,
                &args,
                env_entries,
            ))
            .ok()?,
        );
        add_argument_inputs(&args, &mut key).ok()?;
        add_file(&mut key, source).ok()?;
        Some(Self {
            scratch,
            source,
            program: scratch.join(source.file_stem()?),
            executable: true,
            key,
            env,
        })
    }

    /// 2026-12-22: the smoke gate shares IR only. Keep the executable
    /// permission check for native tests and separate the artifact keys.
    pub fn llvm(cmd: &Command, scratch: &'a Path, source: &'a Path) -> Option<Self> {
        let mut cache = Self::new(cmd, scratch, source)?;
        cache.program = scratch.join(source.with_extension("ll").file_name()?);
        cache.executable = false;
        cache.key.update(b"smoke-llvm-v1");
        Some(cache)
    }

    fn env_value(&self, key: &str) -> Option<&OsStr> {
        self.env
            .get(OsStr::new(key))
            .and_then(|value| value.as_deref())
    }

    fn env_string(&self, key: &str) -> Option<String> {
        match self.env.get(OsStr::new(key)) {
            Some(value) => value.as_deref().and_then(OsStr::to_str).map(str::to_string),
            None => std::env::var(key).ok(),
        }
    }

    fn check_compile_env(&self, expected: &BTreeMap<String, Option<String>>) -> io::Result<()> {
        for (key, value) in expected {
            if self.env_string(key) != *value {
                return Err(io::Error::other("compile-time environment changed"));
            }
        }
        Ok(())
    }

    fn fingerprint(&self) -> io::Result<String> {
        let mut hash = self.key.clone();
        let data = fs::read(self.scratch.join(INPUTS))?;
        let inputs: Inputs = serde_json::from_slice(&data)?;
        hash.update(&data);
        self.check_compile_env(&inputs.env)?;
        for path in inputs.absent {
            if path.try_exists()? {
                return Err(io::Error::other("import resolution changed"));
            }
        }
        for path in inputs.files {
            add_file(&mut hash, &path)?;
        }
        if let Some(manifest) =
            briev_compiler::manifest::find_manifest(self.source.parent().unwrap_or(Path::new(".")))
        {
            add_file(&mut hash, &manifest)?;
            let lock = manifest.with_extension("lock");
            if lock.try_exists()? {
                add_file(&mut hash, &lock)?;
            }
        }
        // Address resolution and macro capability validation read these from
        // the build's cwd, independently of the resource-root copies.
        let cwd = std::env::current_dir()?;
        add_tree(&mut hash, &cwd.join("lib").join("boards"))?;
        // A new local registry can strengthen a previously accepted fixture
        // even when the installed compiler's resource root is elsewhere.
        let policies = cwd.join("config/policies.dbv");
        if policies.try_exists()? {
            add_file(&mut hash, &policies)?;
        }
        let macro_lock = cwd.join("macro-lock.toml");
        if macro_lock.try_exists()? {
            add_file(&mut hash, &macro_lock)?;
        }
        let config = briev_compiler::config_resolver::ConfigResolver::resolve_config_dir(None);
        add_tree(&mut hash, &config)?;
        if let Some(dir) = self.env_value("BRIEV_CONFIG_DIR") {
            add_tree(&mut hash, Path::new(dir))?;
        }
        add_resource_inputs(&mut hash, &briev_compiler::resource_root())?;
        if let Some(home) = self.env_value("BRIEV_HOME") {
            add_resource_inputs(&mut hash, Path::new(home))?;
        }
        if let Some(home) = self.env_value("HOME") {
            let home = Path::new(home);
            add_tree(&mut hash, &home.join(".config").join("briev-compiler"))?;
            add_tree(
                &mut hash,
                &home
                    .join(".local")
                    .join("share")
                    .join("briev")
                    .join("registry"),
            )?;
        }
        if let Some(dir) = self.env_value("XDG_CONFIG_HOME") {
            add_tree(&mut hash, &Path::new(dir).join("briev-compiler"))?;
        }
        if let Some(dir) = self.env_value("XDG_DATA_HOME") {
            add_tree(&mut hash, &Path::new(dir).join("briev").join("registry"))?;
        }
        let (user, project) = briev_compiler::registry::registry_paths();
        for dir in Some(user).into_iter().chain(project) {
            add_tree(&mut hash, &dir)?;
        }
        self.check_permissions()?;
        add_file(&mut hash, &self.program)?;
        Ok(hash.finalize().to_hex().to_string())
    }

    fn check_permissions(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if self.executable && fs::metadata(&self.program)?.permissions().mode() & 0o111 == 0 {
                return Err(io::Error::other("not executable"));
            }
        }
        Ok(())
    }

    /// Called only under the gate's per-fixture lock. Remove the stamp
    /// first so a failed rebuild cannot publish stale dependency evidence.
    pub fn invalidate_llvm(&self) -> io::Result<()> {
        if self.executable {
            return Err(io::Error::other("expected an IR entry"));
        }
        for file in [
            self.scratch.join(STAMP),
            self.scratch.join(INPUTS),
            self.program.clone(),
        ] {
            if let Err(e) = fs::remove_file(file)
                && e.kind() != io::ErrorKind::NotFound
            {
                return Err(e);
            }
        }
        Ok(())
    }

    pub fn hit(&self) -> bool {
        let Ok(saved) = fs::read_to_string(self.scratch.join(STAMP)) else {
            return false;
        };
        self.fingerprint().is_ok_and(|actual| actual == saved)
    }

    pub fn publish(&self) {
        if let Ok(key) = self.fingerprint() {
            let _ = fs::write(self.scratch.join(STAMP), key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Cache, add_tree};
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};
    /// 2026-12-26 (blood-adoption P3): the LLVM smoke variant keys on top
    /// of the native base (which is tagged with KEY_VERSION). Two variant
    /// keys built from identical inputs must never collide — a collision
    /// would let a smoke gate serve an executable stamp or vice versa.
    #[test]
    fn variant_keys_never_collide() {
        let dir = tempfile::tempdir().expect("create variant-key fixture directory");
        let root = fs::canonicalize(dir.path()).expect("resolve absolute root");
        let compiler = root.join("compiler");
        let source = root.join("fixture.bv");
        fs::write(&compiler, b"compiler").expect("write fake compiler");
        fs::write(&source, b"source").expect("write source input");
        let cmd = std::process::Command::new(&compiler);
        let native = Cache::new(&cmd, &root, &source).expect("build native key");
        let llvm = Cache::llvm(&cmd, &root, &source).expect("build llvm key");
        assert_ne!(
            native.key.finalize(),
            llvm.key.finalize(),
            "the llvm variant tag must keep the smoke key distinct from the native key"
        );
    }

    #[test]
    fn rejects_changed_command_cwd() {
        let dir = tempfile::tempdir().expect("create temporary command directory");
        let root = fs::canonicalize(dir.path()).expect("resolve absolute temporary root");
        let compiler = root.join("compiler");
        let source = root.join("fixture.bv");
        fs::write(&compiler, b"compiler").expect("write fake compiler");
        fs::write(&source, b"source").expect("write source input");
        let mut cmd = std::process::Command::new(compiler);
        assert!(Cache::new(&cmd, &root, &source).is_some());
        cmd.current_dir(&root);
        assert!(Cache::new(&cmd, &root, &source).is_none());
    }

    #[test]
    fn explicit_fixture_environment_changes_the_cache_key() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        let compiler = root.join("compiler");
        let source = root.join("fixture.bv");
        fs::write(&compiler, b"compiler").unwrap();
        fs::write(&source, b"source").unwrap();
        let mut cmd = std::process::Command::new(compiler);
        let key =
            |cmd: &std::process::Command| Cache::new(cmd, &root, &source).unwrap().key.finalize();
        // 2026-12-22: fixture overrides matter even for names excluded from
        // the ambient environment. Revisit if the driver records every read.
        let name = "BRIEV_TEST_CASE";
        assert!(!super::relevant_build_env(name.as_ref()));
        let first = key(cmd.env(name, "a"));
        assert_ne!(first, key(cmd.env(name, "b")));
        assert_ne!(first, key(cmd.env_remove(name)));
        assert_eq!(first, key(cmd.env(name, "a")));
    }

    #[test]
    fn compiler_key_tracks_changed_executable() {
        let dir = tempfile::tempdir().expect("create temporary compiler directory");
        let root = fs::canonicalize(dir.path()).expect("resolve absolute temporary root");
        let first_program = root.join("first-compiler");
        let second_program = root.join("second-compiler");
        let source = root.join("fixture.bv");
        fs::write(&first_program, b"first compiler").expect("write first fake compiler");
        fs::write(&second_program, b"first compiler").expect("write second fake compiler");
        fs::write(&source, b"source").expect("write source input");

        let first_cmd = std::process::Command::new(&first_program);
        let first_key = Cache::new(&first_cmd, &root, &source)
            .expect("fingerprint first fake compiler")
            .key
            .finalize();
        assert_eq!(
            first_key,
            Cache::new(&first_cmd, root.as_path(), &source)
                .unwrap()
                .key
                .finalize()
        );
        let second_cmd = std::process::Command::new(&second_program);
        let second_key = Cache::new(&second_cmd, &root, &source)
            .expect("fingerprint second fake compiler")
            .key
            .finalize();
        assert_ne!(
            first_key, second_key,
            "another absolute compiler path must invalidate the process compiler digest"
        );

        assert_eq!(
            first_key,
            Cache::new(&first_cmd, root.as_path(), &source)
                .unwrap()
                .key
                .finalize()
        );
        fs::write(
            &first_program,
            b"first compiler overwritten with longer bytes",
        )
        .expect("overwrite first fake compiler with longer bytes");
        let overwritten_cmd = std::process::Command::new(&first_program);
        let overwritten_key = Cache::new(&overwritten_cmd, &root, &source)
            .expect("fingerprint overwritten fake compiler")
            .key
            .finalize();
        assert_ne!(
            first_key, overwritten_key,
            "overwriting the compiler path must invalidate the process compiler digest"
        );
    }

    #[cfg(unix)]
    #[test]
    fn retargeted_symlink_changes_tree_fingerprint() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("first"), b"same").expect("write first symlink target");
        fs::write(root.join("second"), b"same").expect("write second symlink target");
        symlink("first", root.join("entry")).expect("create initial symlink");
        let mut before = blake3::Hasher::new();
        add_tree(&mut before, root).unwrap();
        fs::remove_file(root.join("entry")).expect("remove initial symlink");
        symlink("second", root.join("entry")).expect("retarget symlink");
        let mut after = blake3::Hasher::new();
        add_tree(&mut after, root).unwrap();
        assert_ne!(
            before.finalize(),
            after.finalize(),
            "retargeting a symlink must invalidate the dependency fingerprint"
        );
    }

    #[cfg(unix)]
    #[test]
    fn retargeted_directory_symlink_and_contents_change_tree_fingerprint() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let tree = root.join("tree");
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir(&tree).expect("create tree root");
        for target in [&first, &second] {
            fs::create_dir(target).expect("create symlink target");
            fs::write(target.join("entry"), b"same").expect("write target entry");
        }
        let link = tree.join("link");
        symlink(&first, &link).expect("create directory symlink");
        let fingerprint = || {
            let mut hash = blake3::Hasher::new();
            add_tree(&mut hash, &tree).unwrap();
            hash.finalize()
        };
        let before = fingerprint();
        fs::write(first.join("entry"), b"changed").expect("change symlink target entry");
        assert_ne!(
            before,
            fingerprint(),
            "changing contents through a directory symlink must invalidate the fingerprint"
        );
        fs::write(first.join("entry"), b"same").expect("restore symlink target entry");
        fs::remove_file(&link).expect("remove initial directory symlink");
        symlink(&second, &link).expect("retarget directory symlink");
        assert_ne!(
            before,
            fingerprint(),
            "retargeting a directory symlink to identical contents must invalidate the fingerprint"
        );
    }

    #[test]
    fn compile_env_change_invalidates_recorded_read() {
        let mut env = BTreeMap::new();
        env.insert(
            OsString::from("BRIEV_FEATURE"),
            Some(OsString::from("enabled")),
        );
        let cache = Cache {
            scratch: Path::new(""),
            source: Path::new(""),
            program: PathBuf::new(),
            executable: true,
            key: blake3::Hasher::new(),
            env,
        };
        let mut expected = BTreeMap::new();
        expected.insert("BRIEV_FEATURE".to_string(), Some("enabled".to_string()));
        assert!(
            cache.check_compile_env(&expected).is_ok(),
            "matching compile-time environment must remain valid"
        );
        expected.insert("BRIEV_FEATURE".to_string(), Some("disabled".to_string()));
        assert!(
            cache.check_compile_env(&expected).is_err(),
            "changed compile-time environment must invalidate the cache"
        );
    }

    #[test]
    fn generated_input_config_and_executable_invalidate_published_cache() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let source = root.join("fixture.bv");
        let generated = root.join("generated.o");
        let config = root.join("config");
        fs::create_dir(&config).unwrap();
        let target = config.join("target.toml");
        let program = root.join("fixture");
        for file in [&source, &generated, &target, &program] {
            fs::write(file, b"first").unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let inputs = super::Inputs {
            files: vec![generated.clone()],
            absent: vec![root.join("missing.bv")],
            env: BTreeMap::new(),
        };
        fs::write(
            root.join(super::INPUTS),
            serde_json::to_vec(&inputs).unwrap(),
        )
        .unwrap();
        let cache = Cache {
            scratch: root,
            source: &source,
            program: program.clone(),
            executable: true,
            key: blake3::Hasher::new(),
            env: BTreeMap::from([(
                OsString::from("BRIEV_CONFIG_DIR"),
                Some(config.into_os_string()),
            )]),
        };
        cache.publish();
        fs::remove_file(&generated).unwrap();
        assert!(!cache.hit());
        fs::write(&generated, b"first").unwrap();
        assert!(cache.hit());
        let manifest = root.join(super::INPUTS);
        let recorded = fs::read(&manifest).unwrap();
        fs::write(&manifest, b"{").unwrap();
        assert!(!cache.hit());
        fs::write(&manifest, recorded).unwrap();
        assert!(cache.hit());
        for path in [generated, target, program] {
            assert!(cache.hit(), "unchanged inputs before {path:?}");
            fs::write(&path, b"other").unwrap();
            assert!(!cache.hit(), "missed change to {path:?}");
            fs::write(&path, b"first").unwrap();
        }
        assert!(cache.hit());
        fs::write(root.join("missing.bv"), b"new").unwrap();
        assert!(!cache.hit());
    }
}
