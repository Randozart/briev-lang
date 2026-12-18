// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Issue #268: declared static publication, link validation, stale removal,
//! and serving both published pages through a real static HTTP server.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::thread;

const HOME_SOURCE: &str = r#"let count: Int = 0;

txn inc() [count < 10][true] {
    count = count + 1;
    term;
};

<view>
  <h1 id="home">Home</h1>
  <img src="assets/logo.svg" alt="Briev">
  <button b-trigger:click="inc"><span b-text="count">0</span></button>
  <a href="about/index.html#team">About</a>
  <a href="downloads/home.rbv">Download source</a>
  <a href="https://example.invalid/never-fetched">External</a>
</view>

<style>
body { background: url("assets/bg.svg"); }
</style>
"#;

const ABOUT_SOURCE: &str = r#"let about_count: Int = 0;

txn bump() [about_count < 10][true] {
    about_count = about_count + 1;
    term;
};

<view>
  <h1 id="team">About</h1>
  <button b-trigger:click="bump"><span b-text="about_count">0</span></button>
  <a href="../index.html#home">Home</a>
</view>
"#;

fn manifest() -> String {
    r#"[project]
name = "published-site"
version = "0.1.0"
entry = "src/home.rbv"

[web.pages]
home = "src/home.rbv"
about = "src/about.rbv"

[web.publish]
dir = "dist"

[web.publish.pages]
home = "index.html"
about = "about/index.html"

[web.publish.assets]
"assets/logo.svg" = "static/logo.svg"
"assets/bg.svg" = "static/bg.svg"

[web.publish.downloads]
"downloads/home.rbv" = "src/home.rbv"
"#
    .to_string()
}

fn write_project(root: &Path) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("static")).unwrap();
    fs::write(root.join("folio.toml"), manifest()).unwrap();
    fs::write(root.join("src/home.rbv"), HOME_SOURCE).unwrap();
    fs::write(root.join("src/about.rbv"), ABOUT_SOURCE).unwrap();
    fs::write(
        root.join("static/logo.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
    )
    .unwrap();
    fs::write(
        root.join("static/bg.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>",
    )
    .unwrap();
    fs::write(root.join("static/private.txt"), "must not be published").unwrap();
}

fn run_web(root: &Path, split: bool) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
    command.arg("web").arg(root);
    if split {
        command.arg("--split");
    }
    command.current_dir(root).output().unwrap()
}

fn assert_success(output: &std::process::Output, context: &str) {
    assert!(
        output.status.success(),
        "{context} failed:\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_failure(output: &std::process::Output, context: &str) -> String {
    assert!(
        !output.status.success(),
        "{context} unexpectedly succeeded:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    walk(root, "", &mut files);
    files
}

fn walk(root: &Path, prefix: &str, files: &mut BTreeMap<String, Vec<u8>>) {
    let mut entries: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy();
        let relative = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        if path.is_dir() {
            walk(&path, &relative, files);
        } else {
            files.insert(relative, fs::read(&path).unwrap());
        }
    }
}

#[test]
fn publishes_bundle_and_split_trees_and_serves_both_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_project(root);

    let first = run_web(root, false);
    assert_success(&first, "bundled brievc web");
    let dist = root.join("dist");
    let bundled = snapshot(&dist);
    for expected in [
        "index.html",
        "about/index.html",
        "assets/logo.svg",
        "assets/bg.svg",
        "downloads/home.rbv",
        "nav.html",
        "nav.json",
    ] {
        assert!(bundled.contains_key(expected), "missing bundled {expected}");
    }
    assert!(!bundled.contains_key("static/private.txt"));
    assert!(!bundled.contains_key("src/about.rbv"));
    assert!(!bundled.keys().any(|path| path.ends_with(".ll")
        || path.ends_with(".d.ts")
        || path.ends_with(".page.json")));
    let home = String::from_utf8(bundled["index.html"].clone()).unwrap();
    assert!(home.contains("data-briev-page=\"home\""));
    assert!(home.contains("href=\"about/index.html#team\""));
    assert!(home.contains("https://example.invalid/never-fetched"));
    let nav = String::from_utf8(bundled["nav.html"].clone()).unwrap();
    assert!(nav.contains("href=\"about/index.html\""));
    let nav_json = String::from_utf8(bundled["nav.json"].clone()).unwrap();
    assert!(nav_json.contains("\"html\": \"about/index.html\""));

    // Source tree was not polluted: publication compiles in isolation.
    assert!(!root.join("src/home.html").exists());
    assert!(!root.join("home.html").exists());

    let served = serve_static(
        &dist,
        &["/", "/about/", "/assets/logo.svg", "/downloads/home.rbv"],
    );
    assert!(contains_bytes(&served[0], b"<h1 id=\"home\">Home</h1>"));
    assert!(contains_bytes(&served[1], b"<h1 id=\"team\">About</h1>"));
    assert!(!served[2].is_empty());
    assert_eq!(served[3], HOME_SOURCE.as_bytes());

    let second = run_web(root, false);
    assert_success(&second, "repeat bundled brievc web");
    assert_eq!(
        bundled,
        snapshot(&dist),
        "bundle publication must be deterministic"
    );

    let split = run_web(root, true);
    assert_success(&split, "split brievc web");
    let split_files = snapshot(&dist);
    for expected in [
        "index.html",
        "home.mjs",
        "home.wasm",
        "home.css",
        "about/index.html",
        "about/about.mjs",
        "about/about.wasm",
    ] {
        assert!(
            split_files.contains_key(expected),
            "missing split {expected}"
        );
    }
    assert!(!split_files.keys().any(|path| path.ends_with(".ll")
        || path.ends_with(".d.ts")
        || path.ends_with(".page.json")));
    assert!(!split_files.contains_key("static/private.txt"));
    let served = serve_static(
        &dist,
        &[
            "/",
            "/about/",
            "/home.mjs",
            "/home.wasm",
            "/about/about.mjs",
            "/about/about.wasm",
        ],
    );
    assert!(contains_bytes(&served[0], b"<h1 id=\"home\">Home</h1>"));
    assert!(contains_bytes(&served[1], b"<h1 id=\"team\">About</h1>"));
    assert!(contains_bytes(&served[2], b"createApp"));
    assert!(served[3].starts_with(b"\0asm"));
    assert!(contains_bytes(&served[4], b"createApp"));
    assert!(served[5].starts_with(b"\0asm"));

    let repeat_split = run_web(root, true);
    assert_success(&repeat_split, "repeat split brievc web");
    assert_eq!(
        split_files,
        snapshot(&dist),
        "split publication must be deterministic"
    );
}

#[test]
fn validates_local_references_preserves_previous_publish_and_cleans_stale_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_project(root);
    assert_success(&run_web(root, false), "initial publication");
    let dist = root.join("dist");
    let before = snapshot(&dist);

    let broken = HOME_SOURCE.replace(
        "<a href=\"about/index.html#team\">About</a>",
        "<a href=\"about/index.html#missing\">About</a>\
         <a href=\"ghost.html\">Ghost</a>\
         <img src=\"assets/missing.png\" alt=\"missing\">",
    );
    fs::write(root.join("src/home.rbv"), broken).unwrap();
    let failure = run_web(root, false);
    let stderr = assert_failure(&failure, "broken publication");
    assert!(stderr.contains("page 'home' (index.html)"), "{stderr}");
    assert!(
        stderr.contains("missing local page 'ghost.html'"),
        "{stderr}"
    );
    assert!(stderr.contains("missing fragment '#missing'"), "{stderr}");
    assert!(
        stderr.contains("missing local asset 'assets/missing.png'"),
        "{stderr}"
    );
    assert_eq!(
        before,
        snapshot(&dist),
        "failed build must preserve previous site"
    );

    let reduced_source = HOME_SOURCE.replace("<a href=\"about/index.html#team\">About</a>", "");
    fs::write(root.join("src/home.rbv"), reduced_source).unwrap();
    let reduced = manifest()
        .replace("about = \"src/about.rbv\"\n", "")
        .replace("about = \"about/index.html\"\n", "");
    fs::write(root.join("folio.toml"), reduced).unwrap();
    fs::write(dist.join("stale.html"), "stale").unwrap();
    assert_success(&run_web(root, false), "reduced publication");
    let after = snapshot(&dist);
    assert!(
        !after.contains_key("about/index.html"),
        "removed page output remained"
    );
    assert!(!after.contains_key("stale.html"), "stale file remained");
    let nav = String::from_utf8(after["nav.html"].clone()).unwrap();
    assert!(!nav.contains("about/index.html"));
}

#[test]
fn reports_output_collisions_with_the_referring_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    write_project(root);
    let colliding = manifest().replace("about = \"about/index.html\"", "about = \"index.html\"");
    fs::write(root.join("folio.toml"), colliding).unwrap();
    let failure = run_web(root, false);
    let stderr = assert_failure(&failure, "colliding publication");
    assert!(
        stderr.contains("output collision at 'index.html'"),
        "{stderr}"
    );
    assert!(stderr.contains("page 'about'"), "{stderr}");
    assert!(stderr.contains("page 'home'"), "{stderr}");
}

/// Serve a fixed number of GET requests from `root` over a real localhost TCP
/// socket and return each response body. This is intentionally a static file
/// server rather than `file://`, so both published pages are exercised the way
/// a deployment host serves them.
fn serve_static(root: &Path, requests: &[&str]) -> Vec<Vec<u8>> {
    let listener = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            // Some sandboxes deny every AF_INET socket while still allowing
            // filesystem tests. Exercise the same static request/response
            // routing directly rather than silently skipping the assertion.
            eprintln!(
                "note: loopback sockets unavailable ({error}); using in-process static routing"
            );
            return requests
                .iter()
                .map(|path| {
                    let request = format!(
                        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                    );
                    let response = static_response(root, &request);
                    assert_ok_response(path, &response);
                    parse_body(&response)
                })
                .collect();
        }
        Err(error) => panic!("cannot bind static test server: {error}"),
    };
    let address = listener.local_addr().unwrap();
    let root = root.to_path_buf();
    let request_count = requests.len();
    let server = thread::spawn(move || {
        let mut responses = Vec::new();
        for _ in 0..request_count {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_request(&mut stream);
            let response = static_response(&root, &request);
            stream.write_all(&response).unwrap();
            stream.flush().unwrap();
            responses.push(response);
        }
        responses
    });
    let mut bodies = Vec::new();
    for path in requests {
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        assert_ok_response(path, &response);
        bodies.push(parse_body(&response));
    }
    let served = server.join().unwrap();
    assert_eq!(served.len(), request_count);
    bodies
}

fn assert_ok_response(path: &str, response: &[u8]) {
    let status = String::from_utf8_lossy(response);
    assert!(
        status.starts_with("HTTP/1.1 200 OK"),
        "GET {path} failed:\n{}",
        status.lines().next().unwrap_or("")
    );
}

fn read_request(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
        let count = stream.read(&mut chunk).unwrap();
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn static_response(root: &Path, request: &str) -> Vec<u8> {
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let path = target.split('?').next().unwrap_or(target);
    match resolve_static_path(root, path) {
        Some(file) => {
            let body = fs::read(&file).unwrap();
            let mut response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .into_bytes();
            response.extend_from_slice(&body);
            response
        }
        None => {
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found"
                .to_vec()
        }
    }
}

fn resolve_static_path(root: &Path, path: &str) -> Option<std::path::PathBuf> {
    let trimmed = path.trim_start_matches('/');
    let mut candidates = Vec::new();
    if trimmed.is_empty() || path.ends_with('/') {
        candidates.push(format!("{trimmed}index.html"));
    } else {
        candidates.push(trimmed.to_string());
        candidates.push(format!("{trimmed}/index.html"));
        candidates.push(format!("{trimmed}.html"));
    }
    candidates
        .into_iter()
        .map(|candidate| root.join(candidate))
        .find(|candidate| candidate.is_file())
}

fn parse_body(response: &[u8]) -> Vec<u8> {
    let split = response
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    response[split + 4..].to_vec()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}
