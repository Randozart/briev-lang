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
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Host capability seam for the reference interpreter and compile-time macros.
//!
//! 2026-12-19 (#289 Slice 1): native `brievc` keeps its historical host
//! behavior through `NativeHost`; the browser kernel installs a deny-all host
//! and an output sink before executing untrusted source. Every file, network,
//! process, environment, syscall, dynamic-loader and hardware-address query
//! goes through this seam instead of calling the OS from interpreter code.
//! Undo: when the browser target owns an equivalent capability provider,
//! replace the provider without changing the call sites.

use std::cell::RefCell;
use std::rc::Rc;

/// Result of a host command invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl CommandOutput {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Result of a host system query (`SysQuery#` / `SysQuery$`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysQueryValue {
    Int(i64),
    Str(String),
}

/// Why a host operation did not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostErrorKind {
    /// The current host policy denies this capability.
    Denied,
    /// The capability is unavailable in this build (for example, a target
    /// without a dynamic loader).
    Unavailable,
    /// The host attempted the operation and it failed.
    Failed,
}

/// A capability failure at the interpreter/macro boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError {
    pub kind: HostErrorKind,
    pub capability: &'static str,
    pub operation: String,
    pub detail: String,
}

impl HostError {
    pub fn denied(capability: &'static str, operation: impl Into<String>) -> Self {
        let operation = operation.into();
        HostError {
            kind: HostErrorKind::Denied,
            capability,
            detail: format!(
                "capability '{capability}' is disabled in the sandboxed kernel (requested by {operation})"
            ),
            operation,
        }
    }

    pub fn unavailable(capability: &'static str, operation: impl Into<String>) -> Self {
        let operation = operation.into();
        HostError {
            kind: HostErrorKind::Unavailable,
            capability,
            detail: format!("capability '{capability}' is unavailable (requested by {operation})"),
            operation,
        }
    }

    pub fn failed(operation: impl Into<String>, detail: impl Into<String>) -> Self {
        HostError {
            kind: HostErrorKind::Failed,
            capability: "host",
            operation: operation.into(),
            detail: detail.into(),
        }
    }

    pub fn is_denied(&self) -> bool {
        self.kind == HostErrorKind::Denied
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for HostError {}

/// Host operations reachable from source intrinsics and compile-time macros.
///
/// The trait is deliberately concrete: source code cannot supply an
/// implementation, and a host cannot silently reinterpret a denied operation
/// as an ordinary language value.
pub trait HostCapabilities {
    /// Policy preflight for an operation whose argument decoding follows.
    /// DenyAll rejects even malformed call sites before argument parsing can
    /// mask the capability denial with a type error. Native hosts accept.
    fn check_capability(
        &self,
        _capability: &'static str,
        _operation: &str,
    ) -> Result<(), HostError> {
        Ok(())
    }

    fn args(&self) -> Result<Vec<Vec<u8>>, HostError>;
    fn environment(&self) -> Result<Vec<Vec<u8>>, HostError>;
    fn env_get(&self, key: &str) -> Result<Option<String>, HostError>;
    fn read_text_file(&self, path: &str) -> Result<String, HostError>;
    fn write_text_file(&self, path: &str, content: &str) -> Result<(), HostError>;
    fn run_command(&self, program: &str, args: &[String]) -> Result<CommandOutput, HostError>;
    fn shell_spawn(&self, command: &[u8], capture_stdout: bool)
    -> Result<CommandOutput, HostError>;
    fn sys_query(&self, query: &str) -> Result<SysQueryValue, HostError>;
    fn http_get(&self, url: &str) -> Result<String, HostError>;
    fn sysconf(&self, name: i64) -> Result<i64, HostError>;
    fn syscall(&self, number: i64, args: &[i64; 6]) -> Result<i64, HostError>;
    fn dlopen(&self, path_ptr: i64, flags: i32) -> Result<i64, HostError>;
    fn dlsym(&self, handle: i64, symbol_ptr: i64) -> Result<i64, HostError>;
    fn dlclose(&self, handle: i64) -> Result<i64, HostError>;
    fn now_unix_seconds(&self) -> Result<i64, HostError>;
    fn available_parallelism(&self) -> Result<i64, HostError>;
    fn resolve_address(&self, id: &str) -> Result<u64, HostError>;
}

/// A host that denies every capability. Used by browser targets and as the
/// explicit denial provider in capability tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct DenyAllHost;

impl HostCapabilities for DenyAllHost {
    fn check_capability(&self, capability: &'static str, operation: &str) -> Result<(), HostError> {
        Err(HostError::denied(capability, operation))
    }

    fn args(&self) -> Result<Vec<Vec<u8>>, HostError> {
        Err(HostError::denied("process", "Args#/Argc#"))
    }
    fn environment(&self) -> Result<Vec<Vec<u8>>, HostError> {
        Err(HostError::denied("environment", "Environ#"))
    }
    fn env_get(&self, _key: &str) -> Result<Option<String>, HostError> {
        Err(HostError::denied("environment", "EnvGet#/EnvGet$"))
    }
    fn read_text_file(&self, _path: &str) -> Result<String, HostError> {
        Err(HostError::denied("filesystem", "FileRead$/Stage$.Insert$"))
    }
    fn write_text_file(&self, _path: &str, _content: &str) -> Result<(), HostError> {
        Err(HostError::denied("filesystem", "FileWrite$"))
    }
    fn run_command(&self, _program: &str, _args: &[String]) -> Result<CommandOutput, HostError> {
        Err(HostError::denied("process", "ShellCmd#"))
    }
    fn shell_spawn(
        &self,
        _command: &[u8],
        _capture_stdout: bool,
    ) -> Result<CommandOutput, HostError> {
        Err(HostError::denied("process", "Spawn#/SpawnWithOutput#"))
    }
    fn sys_query(&self, _query: &str) -> Result<SysQueryValue, HostError> {
        Err(HostError::denied("sysquery", "SysQuery#/SysQuery$"))
    }
    fn http_get(&self, _url: &str) -> Result<String, HostError> {
        Err(HostError::denied("network", "HttpFetch#/HttpFetch$"))
    }
    fn sysconf(&self, _name: i64) -> Result<i64, HostError> {
        Err(HostError::denied("syscall", "SysConf#"))
    }
    fn syscall(&self, _number: i64, _args: &[i64; 6]) -> Result<i64, HostError> {
        Err(HostError::denied("syscall", "SysCall#"))
    }
    fn dlopen(&self, _path_ptr: i64, _flags: i32) -> Result<i64, HostError> {
        Err(HostError::denied("dynamic loader", "DlOpen#"))
    }
    fn dlsym(&self, _handle: i64, _symbol_ptr: i64) -> Result<i64, HostError> {
        Err(HostError::denied("dynamic loader", "DlSym#"))
    }
    fn dlclose(&self, _handle: i64) -> Result<i64, HostError> {
        Err(HostError::denied("dynamic loader", "DlClose#"))
    }
    fn now_unix_seconds(&self) -> Result<i64, HostError> {
        Err(HostError::denied("clock", "TimeNow#/TimeNow$"))
    }
    fn available_parallelism(&self) -> Result<i64, HostError> {
        Err(HostError::denied("process", "CpuCount"))
    }
    fn resolve_address(&self, _id: &str) -> Result<u64, HostError> {
        Err(HostError::denied("filesystem", "AddressOf#"))
    }
}

/// Native host implementation used by `brievc` and its tests.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default, Clone, Copy)]
pub struct NativeHost;

#[cfg(not(target_arch = "wasm32"))]
fn command_trimmed(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|text| text.trim().to_string())
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
fn proc_trimmed(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

#[cfg(not(target_arch = "wasm32"))]
fn os_version() -> String {
    #[cfg(target_os = "linux")]
    {
        proc_trimmed("/proc/sys/kernel/osrelease").unwrap_or_else(|| "unknown".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        command_trimmed("uname", &["-r"]).unwrap_or_else(|| "unknown".into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn host_name() -> String {
    #[cfg(target_os = "linux")]
    {
        proc_trimmed("/proc/sys/kernel/hostname").unwrap_or_else(|| "unknown".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        command_trimmed("hostname", &[]).unwrap_or_else(|| "unknown".into())
    }
}

#[cfg(all(not(target_arch = "wasm32"), target_os = "linux"))]
fn memory_bytes(query: &str) -> Result<i64, HostError> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").map_err(|error| {
        HostError::failed(
            "SysQuery#",
            format!("SysQuery#: cannot read /proc/meminfo: {error}"),
        )
    })?;
    let prefix = if query == "memory.total" {
        "MemTotal:"
    } else {
        "MemAvailable:"
    };
    for line in meminfo.lines() {
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        let value = rest.trim().strip_suffix(" kB").unwrap_or(rest.trim());
        if let Ok(kb) = value.trim().parse::<i64>() {
            return Ok(kb * 1024);
        }
    }
    Err(HostError::failed(
        "SysQuery#",
        format!("SysQuery#: could not parse {query} from /proc/meminfo"),
    ))
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "linux")))]
fn memory_bytes(query: &str) -> Result<i64, HostError> {
    Err(HostError::unavailable(
        "sysquery",
        format!("SysQuery# '{query}' is only supported on Linux"),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn pagesize() -> i64 {
    #[cfg(not(windows))]
    {
        command_trimmed("getconf", &["PAGE_SIZE"])
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(4096)
    }
    #[cfg(windows)]
    {
        4096
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl HostCapabilities for NativeHost {
    fn args(&self) -> Result<Vec<Vec<u8>>, HostError> {
        Ok(std::env::args_os()
            .map(|arg| arg.as_encoded_bytes().to_vec())
            .collect())
    }

    fn environment(&self) -> Result<Vec<Vec<u8>>, HostError> {
        Ok(std::env::vars_os()
            .map(|(mut key, value)| {
                key.push("=");
                key.push(value);
                key.as_encoded_bytes().to_vec()
            })
            .collect())
    }

    fn env_get(&self, key: &str) -> Result<Option<String>, HostError> {
        match std::env::var(key) {
            Ok(value) => Ok(Some(value)),
            Err(_) => Ok(None),
        }
    }

    fn read_text_file(&self, path: &str) -> Result<String, HostError> {
        std::fs::read_to_string(path).map_err(|error| {
            HostError::failed("FileRead$", format!("cannot read '{path}': {error}"))
        })
    }

    fn write_text_file(&self, path: &str, content: &str) -> Result<(), HostError> {
        std::fs::write(path, content).map_err(|error| {
            HostError::failed("FileWrite$", format!("cannot write '{path}': {error}"))
        })
    }

    fn run_command(&self, program: &str, args: &[String]) -> Result<CommandOutput, HostError> {
        let output = std::process::Command::new(program)
            .args(args)
            .output()
            .map_err(|error| {
                HostError::failed(
                    "ShellCmd#",
                    format!("ShellCmd#: failed to execute '{program}': {error}"),
                )
            })?;
        Ok(CommandOutput {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn shell_spawn(
        &self,
        command: &[u8],
        capture_stdout: bool,
    ) -> Result<CommandOutput, HostError> {
        #[cfg(unix)]
        use std::os::unix::ffi::OsStrExt;
        use std::process::{Command, Stdio};
        let command = command.split(|byte| *byte == 0).next().unwrap_or_default();
        let mut child = Command::new("/bin/sh");
        child.arg("-c");
        #[cfg(unix)]
        {
            child.arg(std::ffi::OsStr::from_bytes(command));
        }
        #[cfg(not(unix))]
        {
            child.arg(String::from_utf8_lossy(command).as_ref());
        }
        child.stdin(Stdio::inherit()).stderr(Stdio::inherit());
        if !capture_stdout {
            let status = child.stdout(Stdio::inherit()).status().map_err(|error| {
                HostError::failed("Spawn#", format!("Spawn#: failed to execute: {error}"))
            })?;
            return Ok(CommandOutput {
                code: Some(status.code().unwrap_or(-1)),
                stdout: Vec::new(),
                stderr: Vec::new(),
            });
        }
        let output = child.output().map_err(|error| {
            HostError::failed(
                "SpawnWithOutput#",
                format!("SpawnWithOutput#: failed to execute: {error}"),
            )
        })?;
        Ok(CommandOutput {
            code: Some(output.status.code().unwrap_or(-1)),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn sys_query(&self, query: &str) -> Result<SysQueryValue, HostError> {
        match query {
            "cpu.cores" => self.available_parallelism().map(SysQueryValue::Int),
            "cpu.arch" => Ok(SysQueryValue::Str(std::env::consts::ARCH.to_string())),
            "os" => Ok(SysQueryValue::Str(std::env::consts::OS.to_string())),
            "os.version" => Ok(SysQueryValue::Str(os_version())),
            "hostname" => Ok(SysQueryValue::Str(host_name())),
            "memory.total" | "memory.free" => memory_bytes(query).map(SysQueryValue::Int),
            "pagesize" => Ok(SysQueryValue::Int(pagesize())),
            other => Err(HostError::unavailable(
                "sysquery",
                format!("SysQuery#: unknown query '{other}'"),
            )),
        }
    }

    fn http_get(&self, url: &str) -> Result<String, HostError> {
        let response = ureq::get(url)
            .call()
            .map_err(|error| HostError::failed("HttpFetch#", format!("HttpFetch#: {error}")))?;
        response
            .into_string()
            .map_err(|error| HostError::failed("HttpFetch#", format!("HttpFetch#: {error}")))
    }

    fn sysconf(&self, name: i64) -> Result<i64, HostError> {
        #[cfg(unix)]
        {
            let result = unsafe { libc::sysconf(name as libc::c_int) };
            Ok(result as i64)
        }
        #[cfg(not(unix))]
        {
            let _ = name;
            Err(HostError::unavailable("syscall", "SysConf#"))
        }
    }

    fn syscall(&self, number: i64, args: &[i64; 6]) -> Result<i64, HostError> {
        #[cfg(unix)]
        {
            let result = unsafe {
                libc::syscall(
                    number as _,
                    args[0] as libc::c_long,
                    args[1] as libc::c_long,
                    args[2] as libc::c_long,
                    args[3] as libc::c_long,
                    args[4] as libc::c_long,
                    args[5] as libc::c_long,
                )
            };
            Ok(result as i64)
        }
        #[cfg(not(unix))]
        {
            let _ = (number, args);
            Err(HostError::unavailable("syscall", "SysCall#"))
        }
    }

    fn dlopen(&self, path_ptr: i64, flags: i32) -> Result<i64, HostError> {
        #[cfg(unix)]
        {
            let result =
                unsafe { libc::dlopen(path_ptr as *const libc::c_char, flags as libc::c_int) };
            Ok(result as i64)
        }
        #[cfg(not(unix))]
        {
            let _ = (path_ptr, flags);
            Err(HostError::unavailable("dynamic loader", "DlOpen#"))
        }
    }

    fn dlsym(&self, handle: i64, symbol_ptr: i64) -> Result<i64, HostError> {
        #[cfg(unix)]
        {
            let result = unsafe {
                libc::dlsym(
                    handle as *mut libc::c_void,
                    symbol_ptr as *const libc::c_char,
                )
            };
            Ok(result as i64)
        }
        #[cfg(not(unix))]
        {
            let _ = (handle, symbol_ptr);
            Err(HostError::unavailable("dynamic loader", "DlSym#"))
        }
    }

    fn dlclose(&self, handle: i64) -> Result<i64, HostError> {
        #[cfg(unix)]
        {
            let result = unsafe { libc::dlclose(handle as *mut libc::c_void) };
            Ok(result as i64)
        }
        #[cfg(not(unix))]
        {
            let _ = handle;
            Err(HostError::unavailable("dynamic loader", "DlClose#"))
        }
    }

    fn now_unix_seconds(&self) -> Result<i64, HostError> {
        let ts = std::process::Command::new("git")
            .args(["log", "-1", "--format=%ct"])
            .output()
            .ok()
            .and_then(|o| {
                if o.status.success() {
                    String::from_utf8_lossy(&o.stdout)
                        .trim()
                        .parse::<i64>()
                        .ok()
                } else {
                    None
                }
            })
            .unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64
            });
        Ok(ts)
    }

    fn available_parallelism(&self) -> Result<i64, HostError> {
        Ok(std::thread::available_parallelism()
            .map(|n| n.get() as i64)
            .unwrap_or(1))
    }

    fn resolve_address(&self, id: &str) -> Result<u64, HostError> {
        Ok(crate::address_resolver::resolve_address(id))
    }
}

/// Output destination for `Print#` and the interpreter's print macros.
///
/// `write_bytes` is the raw String path (`Value::Bits`). The native sink keeps
/// the historical lossy-UTF-8 printing behavior; the browser kernel overrides
/// it and rejects invalid UTF-8 at the boundary.
pub trait OutputSink {
    fn write_text(&self, text: &str) -> Result<(), String>;
    fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        self.write_text(&String::from_utf8_lossy(bytes))
    }
    fn truncated(&self) -> bool {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default, Clone, Copy)]
pub struct NativeOutputSink;

#[cfg(not(target_arch = "wasm32"))]
impl OutputSink for NativeOutputSink {
    fn write_text(&self, text: &str) -> Result<(), String> {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes())
            .map_err(|error| format!("stdout write failed: {error}"))
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct DenyOutputSink;

impl OutputSink for DenyOutputSink {
    fn write_text(&self, _text: &str) -> Result<(), String> {
        Err("output is not configured for this execution".to_string())
    }
}

thread_local! {
    static HOST: RefCell<Option<Rc<dyn HostCapabilities>>> = const { RefCell::new(None) };
    static OUTPUT: RefCell<Option<Rc<dyn OutputSink>>> = const { RefCell::new(None) };
}

fn default_host() -> Rc<dyn HostCapabilities> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Rc::new(NativeHost)
    }
    #[cfg(target_arch = "wasm32")]
    {
        Rc::new(DenyAllHost)
    }
}

fn default_output() -> Rc<dyn OutputSink> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Rc::new(NativeOutputSink)
    }
    #[cfg(target_arch = "wasm32")]
    {
        Rc::new(DenyOutputSink)
    }
}

/// Install a host capability provider for the current thread, returning the
/// previous explicit provider. `None` restores the target default.
pub fn install_host(host: Option<Rc<dyn HostCapabilities>>) -> Option<Rc<dyn HostCapabilities>> {
    HOST.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), host))
}

/// Install an output sink for the current thread, returning the previous
/// explicit sink. `None` restores the target default.
pub fn install_output_sink(sink: Option<Rc<dyn OutputSink>>) -> Option<Rc<dyn OutputSink>> {
    OUTPUT.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), sink))
}

/// Execute a closure with the current thread's host provider.
pub fn with_host<R>(f: impl FnOnce(&dyn HostCapabilities) -> R) -> R {
    let existing = HOST.with(|slot| slot.borrow().as_ref().cloned());
    let host = match existing {
        Some(host) => host,
        None => {
            let host = default_host();
            HOST.with(|slot| *slot.borrow_mut() = Some(host.clone()));
            host
        }
    };
    f(host.as_ref())
}

/// Execute a closure with the current thread's output sink.
pub fn with_output_sink<R>(f: impl FnOnce(&dyn OutputSink) -> R) -> R {
    let existing = OUTPUT.with(|slot| slot.borrow().as_ref().cloned());
    let sink = match existing {
        Some(sink) => sink,
        None => {
            let sink = default_output();
            OUTPUT.with(|slot| *slot.borrow_mut() = Some(sink.clone()));
            sink
        }
    };
    f(sink.as_ref())
}
