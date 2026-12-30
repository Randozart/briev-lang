//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! All candidate lowerings share one file snapshot. Only the winning program
//! needs the actual byte directives, since data contributes no execution cost.
use super::{BadDirective, BadProgram, BadTopLevel};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(serde::Serialize)]
pub(crate) struct Dependency {
    pub bytes: usize,
    pub blake3: String,
}

#[derive(Default)]
pub(crate) struct Assets<'a> {
    pub root: Option<&'a Path>,
    pub manifest: BTreeMap<String, Dependency>,
    content: BTreeMap<String, Vec<u8>>,
    labels: BTreeMap<String, String>,
}

impl Assets<'_> {
    pub(super) fn embed(&mut self, name: &str, value: &str) -> Result<usize, String> {
        let path: String = serde_json::from_str(value)
            .map_err(|_| "embed expects a quoted relative path. Use embed \"image.bin\"")?;
        if !self.content.contains_key(&path) {
            let root = self
                .root
                .ok_or("embed needs a source directory. Compile from a file")?;
            let (bytes, hash) = snapshot(root, Path::new(&path))
                .map_err(|e| format!("cannot embed {path:?}: {e}"))?;
            self.manifest.insert(
                path.clone(),
                Dependency {
                    bytes: bytes.len(),
                    blake3: hash,
                },
            );
            self.content.insert(path.clone(), bytes);
        }
        let size = self.content[&path].len();
        self.labels.insert(format!("__bad_data_{name}"), path);
        Ok(size)
    }

    pub(crate) fn expand(&self, program: &mut BadProgram) {
        if self.labels.is_empty() {
            return;
        }
        for mut item in std::mem::take(&mut program.items) {
            let BadTopLevel::Data(label) = &mut item else {
                program.items.push(item);
                continue;
            };
            let Some(path) = self.labels.get(&label.name) else {
                program.items.push(item);
                continue;
            };
            let span = label.span;
            let mut rows = self.content[path].chunks(128).map(|chunk| BadDirective {
                name: ".byte".into(),
                args: chunk
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
                span,
            });
            if let Some(first) = rows.next() {
                label.directive = first;
            }
            program.items.push(item);
            program.items.extend(rows.map(BadTopLevel::Directive));
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn snapshot(root: &Path, path: &Path) -> Result<(Vec<u8>, String), String> {
    use std::io::Read;
    const MAX: u64 = 16 * 1024 * 1024;
    if path
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err("use a relative file beneath the source directory".into());
    }
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let file = root.join(path).canonicalize().map_err(|e| e.to_string())?;
    if !file.starts_with(root) || !file.is_file() {
        return Err("choose a regular file beneath the source directory".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(MAX + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX {
        return Err("reduce the file to at most 16 MiB".into());
    }
    let hash = blake3::hash(&bytes).to_hex().to_string();
    Ok((bytes, hash))
}

#[cfg(target_arch = "wasm32")]
fn snapshot(_: &Path, _: &Path) -> Result<(Vec<u8>, String), String> {
    Err("embed requires the native compiler. Use a byte array in the browser".into())
}
