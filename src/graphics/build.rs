//! Build all artifacts in memory before touching the destination.
use super::{lower, plan::Profile};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Bundle {
    pub shaders: Shaders,
    pub host: String,
}

pub(super) struct Shaders {
    pub vertex: String,
    pub fragment: String,
    pub bindings: String,
}

pub fn build_webgl(args: &[String]) -> Result<(), String> {
    let mut check = false;
    let mut input = None;
    let mut out = None;
    let mut options = vec![];
    let mut iter = args.iter();
    while let Some(key) = iter.next() {
        match key.as_str() {
            "--check-bundle" if !check => check = true,
            "--out" if out.is_none() => {
                out = Some(PathBuf::from(iter.next().ok_or("missing --out directory")?))
            }
            "--graphics-opt" | "--target" | "--entry" | "--vertex" | "--instance" | "--draw" => {
                let value = iter
                    .next()
                    .ok_or_else(|| format!("missing value for {key}"))?;
                options.extend([key.clone(), value.clone()]);
            }
            path if !path.starts_with('-') && path.ends_with(".abv") && input.is_none() => {
                input = Some(Path::new(path))
            }
            _ => return Err(format!("invalid graphics build argument {key}")),
        }
    }
    let path = input.ok_or("expected an .abv source")?;
    let stem = path
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or("missing source stem")?;
    let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bundle =
        compile(path, &source, &options).map_err(|e| format!("{}: {e}", path.display()))?;
    let dir = out.unwrap_or_else(|| PathBuf::from("."));
    if check {
        return bundle.check(&dir, stem);
    }
    bundle
        .write(&dir, stem)
        .map_err(|e| format!("cannot publish WebGL2 bundle in {}: {e}", dir.display()))
}

pub(super) fn compile(path: &Path, source: &str, options: &[String]) -> Result<Bundle, String> {
    let (entry, plan, result, profile) = lower(path, source, options)?;
    if profile != Profile::WebGl2 {
        return Err("graphics build requires --target webgl2".into());
    }
    plan.emit(entry, result)
}

impl Bundle {
    fn files(&self) -> [(&'static str, &String); 4] {
        [
            ("vert.glsl", &self.shaders.vertex),
            ("frag.glsl", &self.shaders.fragment),
            ("bindings.json", &self.shaders.bindings),
            ("host.json", &self.host),
        ]
    }

    fn check(&self, dir: &Path, stem: &str) -> Result<(), String> {
        for (suffix, expected) in self.files() {
            let path = dir.join(format!("{stem}.{suffix}"));
            let actual = fs::read(&path)
                .map_err(|e| format!("cannot verify {}: {e}. Rebuild the draw", path.display()))?;
            if actual != expected.as_bytes() {
                return Err(format!(
                    "stale graphics artifact {}. Rebuild the draw without --check-bundle",
                    path.display()
                ));
            }
        }
        Ok(())
    }

    fn write(&self, dir: &Path, stem: &str) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let files = self.files();
        let staging = dir.join(format!(".briev-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&staging)?;
        let result = publish(&staging, dir, stem, &files);
        if !staging.join("backup").exists() {
            fs::remove_dir_all(&staging)?;
        }
        result
    }
}

// Back up only the named outputs. Keep backups on disk if recovery fails.
fn publish(
    staging: &Path,
    dir: &Path,
    stem: &str,
    files: &[(&str, &String)],
) -> std::io::Result<()> {
    let mut paths = Vec::new();
    for (suffix, content) in files {
        let name = format!("{stem}.{suffix}");
        let target = dir.join(&name);
        if target.try_exists()? && !target.is_file() {
            return Err(std::io::Error::other(format!(
                "{} is not a file",
                target.display()
            )));
        }
        let staged = staging.join(&name);
        fs::write(&staged, content)?;
        paths.push((staged, target, staging.join("backup").join(name)));
    }
    let backup = staging.join("backup");
    fs::create_dir(&backup)?;
    for (published, (staged, target, old)) in paths.iter().enumerate() {
        let swap = || {
            if target.symlink_metadata().is_ok() {
                fs::rename(target, old)?;
            }
            fs::rename(staged, target)
        };
        if let Err(e) = swap() {
            restore(&paths[..=published])?;
            fs::remove_dir(&backup)?;
            return Err(e);
        }
    }
    fs::remove_dir_all(&backup)
}

fn restore(paths: &[(PathBuf, PathBuf, PathBuf)]) -> std::io::Result<()> {
    for (i, (_, dst, prev)) in paths.iter().enumerate().rev() {
        if i + 1 < paths.len() {
            fs::remove_file(dst)?;
        }
        if prev.symlink_metadata().is_ok() {
            fs::rename(prev, dst)?;
        }
    }
    Ok(())
}
