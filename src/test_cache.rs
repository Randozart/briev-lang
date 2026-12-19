//! Native fixture cache. Only the parent can mark a linked executable reusable.
use briev_compiler::{import_resolver::ImportResolver, pipeline::BuildOptions};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub const REQUEST: &str = "BRIEVC_TEST_DEPENDENCIES";
const INPUTS: &str = ".test-inputs.json";
const STAMP: &str = ".test-fingerprint";

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct Inputs {
    files: Vec<PathBuf>,
    absent: Vec<PathBuf>,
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
        files.extend(resolver.bad_imports.iter().cloned());
        files.extend(opts.extra_objects.iter().cloned());
        Some(Self {
            files,
            absent: resolver.missing_candidates.clone(),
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
                    ()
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

fn add_file(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    hash.update(&serde_json::to_vec(path)?);
    hash.update(digest(path)?.as_bytes());
    Ok(())
}

fn add_tree(hash: &mut blake3::Hasher, path: &Path) -> io::Result<()> {
    if !path.try_exists()? {
        return Ok(());
    }
    let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        if entry.file_type()?.is_dir() {
            add_tree(hash, &entry.path())?;
        } else {
            add_file(hash, &entry.path())?;
        }
    }
    Ok(())
}

pub struct Cache<'a> {
    scratch: &'a Path,
    source: &'a Path,
    program: PathBuf,
    key: blake3::Hasher,
}

impl<'a> Cache<'a> {
    pub fn new(cmd: &Command, scratch: &'a Path, source: &'a Path) -> Option<Self> {
        static COMPILER: OnceLock<Option<blake3::Hash>> = OnceLock::new();
        let compiler = COMPILER
            .get_or_init(|| digest(Path::new(cmd.get_program())).ok())
            .as_ref()?;
        let mut key = blake3::Hasher::new();
        key.update(compiler.as_bytes());
        let env: BTreeMap<_, _> = std::env::vars_os()
            .filter(|(k, _)| {
                let k = k.to_string_lossy();
                (k.starts_with("BRIEV_") && !k.starts_with("BRIEV_TEST_"))
                    || matches!(
                        k.as_ref(),
                        "PATH"
                            | "CC"
                            | "CFLAGS"
                            | "LIBRARY_PATH"
                            | "CPATH"
                            | "LD_LIBRARY_PATH"
                            | "CARGO_MANIFEST_DIR"
                    )
            })
            .collect();
        key.update(
            &serde_json::to_vec(&(
                std::env::current_dir().ok()?,
                cmd.get_args().collect::<Vec<_>>(),
                env.into_iter().collect::<Vec<_>>(),
            ))
            .ok()?,
        );
        let mut args = cmd.get_args();
        while let Some(arg) = args.next() {
            if arg == "--config-dir" {
                add_tree(&mut key, Path::new(args.next()?)).ok()?;
            }
        }
        add_file(&mut key, source).ok()?;
        Some(Self {
            scratch,
            source,
            program: scratch.join(source.file_stem()?),
            key,
        })
    }

    fn fingerprint(&self) -> io::Result<String> {
        let mut hash = self.key.clone();
        let data = fs::read(self.scratch.join(INPUTS))?;
        let inputs: Inputs = serde_json::from_slice(&data)?;
        hash.update(&data);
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
        let config = briev_compiler::config_resolver::ConfigResolver::resolve_config_dir(None);
        add_tree(&mut hash, &config)?;
        let root = briev_compiler::resource_root();
        for dir in ["config", "plugins", "lib/runtime"] {
            add_tree(&mut hash, &root.join(dir))?;
        }
        let (user, project) = briev_compiler::registry::registry_paths();
        for dir in Some(user).into_iter().chain(project) {
            add_tree(&mut hash, &dir)?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&self.program)?.permissions().mode() & 0o111 == 0 {
                return Err(io::Error::other("not executable"));
            }
        }
        add_file(&mut hash, &self.program)?;
        Ok(hash.finalize().to_hex().to_string())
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
