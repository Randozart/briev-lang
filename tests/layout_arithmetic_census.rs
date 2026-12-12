//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Layout-arithmetic ratchet
//! (`.opencode/plans/2026-12-11-projection-and-layout-ratchet.md` §4, Stage 4).
//!
//! A NET site is a place a Briev program drops to the raw floor to compute a
//! String's layout: cast to `Data`, cast to `Int`, then add an offset or read the
//! header. Those sites belong in the compiler (`StringData#`, `::Bytes`), not in
//! every caller.
//!
//! **The metric is the hard part and it has already been wrong once.** The first
//! definition counted every `as Data` and reported 52; classifying them showed 41
//! were protocol casts (`(buf as Data) as String` — string *construction*), so the
//! real baseline was 11. This file counts only offset/header arithmetic, and the
//! exemption list below is what remains: the foreign C ABI, which legitimately
//! knows the handle layout.
//!
//! Four properties, each of which can fail:
//! 1. the count is at or below the ceiling;
//! 2. the record is not stale — a count below the ceiling fails until the ceiling
//!    is lowered, so a gain cannot be quietly spent later;
//! 3. the sweep inspected a meaningful corpus (floor), so "zero" cannot mean
//!    "nothing was read";
//! 4. every exemption names a file that exists AND actually carries sites — a
//!    stale exemption is a lie that silently widens the allowance.

use std::path::{Path, PathBuf};
use std::process::Command;

const MIN_FILES: usize = 40;

/// One counted site.
#[derive(Debug)]
struct Site {
    file: String,
    line: usize,
}

/// Is this line layout arithmetic on a String handle?
///
/// Counted: `(x as Data) as Int + …` (the data pointer), `((x as Data) as Int) + …`
/// and `Load#((x as Data) as Int, 8)` (the header). NOT counted: `(x as Data) as
/// String`, and a bare `(x as Data) as Int` with no offset — those are the
/// protocol casts that made the original metric wrong.
fn is_layout_arithmetic(line: &str) -> bool {
    let Some(rest) = line.split("as Data").nth(1) else {
        return false;
    };
    let Some(after) = rest.trim_start().strip_prefix(") as Int") else {
        return false;
    };
    let after = after.trim_start();
    // `+ n` / `) + n` is offset arithmetic; `, 8)` is the header load.
    after.starts_with('+')
        || after.starts_with(") +")
        || after.starts_with(", 8)")
        || after.starts_with(",8)")
}

/// Every `.bv` file under `lib/std` and `lib/glue`.
fn corpus_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in ["lib/std", "lib/glue"] {
        collect_bv(Path::new(root), &mut out);
    }
    out.sort();
    out
}

/// Depth-first collection; directories only, so the walk cannot loop.
fn collect_bv(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_bv(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("bv") {
            out.push(path);
        }
    }
}

fn sites_in(path: &Path) -> Vec<Site> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let file = path.to_string_lossy().to_string();
    text.lines()
        .enumerate()
        .filter(|(_, line)| is_layout_arithmetic(line))
        .map(|(index, _)| Site {
            file: file.clone(),
            line: index + 1,
        })
        .collect()
}

/// The ceiling and the exemption list, read from the config the plan specifies.
struct Ceiling {
    total: usize,
    exempt: Vec<String>,
}

fn read_ceiling() -> Ceiling {
    let text = include_str!("../config/layout-arithmetic.toml");
    let value: toml::Value = toml::from_str(text).expect("config/layout-arithmetic.toml");
    let total = value
        .get("total_ceiling")
        .and_then(|v| v.as_integer())
        .expect("total_ceiling") as usize;
    let exempt = value
        .get("exemptions")
        .and_then(|v| v.as_array())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.get("file").and_then(|f| f.as_str()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ceiling { total, exempt }
}

#[test]
fn layout_arithmetic_is_within_its_ceiling() {
    let ceiling = read_ceiling();
    let files = corpus_files();
    assert!(
        files.len() >= MIN_FILES,
        "the census must read the corpus, found {} files",
        files.len()
    );

    let mut counted: Vec<Site> = Vec::new();
    for path in &files {
        let file = path.to_string_lossy().to_string();
        if ceiling.exempt.iter().any(|e| file.ends_with(e.as_str())) {
            continue;
        }
        counted.extend(sites_in(path));
    }

    // 1. at or below the ceiling.
    assert!(
        counted.len() <= ceiling.total,
        "layout arithmetic grew to {} site(s), ceiling {}: {:?}\n\
         Use StringData#/::Bytes instead of casting to the raw floor, or raise the \
         ceiling in a reviewed edit to config/layout-arithmetic.toml.",
        counted.len(),
        ceiling.total,
        counted
    );
    // 2. not stale: a gain must be banked, not merely enjoyed.
    assert_eq!(
        counted.len(),
        ceiling.total,
        "the record is stale: {} site(s) counted, ceiling {} — lower the ceiling to \
         bank the gain (the ceiling may only be raised for a reviewed, incoming \
         addition such as Stack B's).",
        counted.len(),
        ceiling.total
    );
}

#[test]
fn every_exemption_is_real() {
    // 4. a stale exemption silently widens the allowance, so it is a failure, not
    //    a harmless leftover.
    let ceiling = read_ceiling();
    assert!(
        !ceiling.exempt.is_empty(),
        "the foreign-ABI exemption is expected; an empty list means the metric moved"
    );
    for file in &ceiling.exempt {
        let path = Path::new(file);
        assert!(path.exists(), "exempted file does not exist: {file}");
        assert!(
            !sites_in(path).is_empty(),
            "exempted file {file} no longer carries layout arithmetic — remove the \
             exemption (an unused exemption is a standing allowance)"
        );
    }
}

/// The census is also a usable diagnostic: `cargo test -- --nocapture`.
#[test]
fn census_reports_what_it_counted() {
    let ceiling = read_ceiling();
    // One loop over a collected list: the report is a projection of the sites, not
    // a nested walk (and the advisory complexity check reads nesting, correctly).
    let all: Vec<(bool, Site)> = corpus_files()
        .iter()
        .flat_map(|path| {
            let file = path.to_string_lossy().to_string();
            let exempt = ceiling.exempt.iter().any(|e| file.ends_with(e.as_str()));
            sites_in(path).into_iter().map(move |site| (exempt, site))
        })
        .collect();
    let net = all.iter().filter(|(exempt, _)| !exempt).count();
    for (exempt, site) in &all {
        println!(
            "{}:{}:{}",
            if *exempt { "exempt" } else { "COUNTED" },
            site.file,
            site.line
        );
    }
    println!(
        "net layout-arithmetic sites: {net} (ceiling {})",
        ceiling.total
    );
    // Positive floor: the report must observe the corpus, not print an empty list.
    assert!(
        !all.is_empty(),
        "the census observed nothing — the exemptions alone should appear"
    );
}
