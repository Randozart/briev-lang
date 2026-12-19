// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Raw linear-memory exports for the Web Worker bridge.
//!
//! Calling convention (all little-endian, no host imports):
//! - `briev_kernel_alloc(len) -> ptr`: caller owns `len` writable bytes, or
//!   `0` when the requested allocation cannot fit under the module ceiling.
//! - `briev_kernel_dealloc(ptr, len)`: free an allocation from `alloc` or
//!   `run_request`.
//! - `briev_kernel_run(ptr, len) -> result_ptr`: JSON request at
//!   `ptr..ptr+len`; returns a buffer whose first 4 bytes are the JSON length
//!   `n`, followed by `n` UTF-8 JSON result bytes. Free it with
//!   `briev_kernel_dealloc(result_ptr, 4 + n)`.
//! - `briev_kernel_protocol_version() -> u32`: `PROTOCOL_VERSION`.

use super::{PROTOCOL_VERSION, run_json_request};

#[unsafe(no_mangle)]
pub extern "C" fn briev_kernel_protocol_version() -> u32 {
    PROTOCOL_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn briev_kernel_alloc(len: u32) -> u32 {
    if len == 0 {
        return 0;
    }
    let mut bytes = Vec::<u8>::new();
    if bytes.try_reserve_exact(len as usize).is_err() {
        return 0;
    }
    bytes.resize(len as usize, 0);
    let boxed: Box<[u8]> = bytes.into_boxed_slice();
    Box::into_raw(boxed) as *mut u8 as u32
}

/// # Safety
/// `ptr` must come from `briev_kernel_alloc(len)` or the result pointer of
/// `briev_kernel_run` with the matching byte length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn briev_kernel_dealloc(ptr: u32, len: u32) {
    if ptr != 0 && len != 0 {
        let slice = std::ptr::slice_from_raw_parts_mut(ptr as *mut u8, len as usize);
        unsafe {
            drop(Box::from_raw(slice));
        }
    }
}

/// # Safety
/// `ptr..ptr+len` must be readable linear memory owned by the caller for the
/// duration of this call (for example the buffer filled after `alloc`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn briev_kernel_run(ptr: u32, len: u32) -> u32 {
    let request = if ptr == 0 || len == 0 {
        &[]
    } else {
        let start = ptr as usize;
        let end = start.checked_add(len as usize);
        let memory_bytes = core::arch::wasm32::memory_size(0) * 65_536;
        match end {
            Some(end) if end <= memory_bytes => unsafe {
                std::slice::from_raw_parts(ptr as *const u8, len as usize)
            },
            _ => &[],
        }
    };
    let response = run_json_request(request);
    let total = 4usize.saturating_add(response.len());
    let mut framed = Vec::with_capacity(total);
    framed.extend_from_slice(&(response.len() as u32).to_le_bytes());
    framed.extend_from_slice(&response);
    let boxed: Box<[u8]> = framed.into_boxed_slice();
    Box::into_raw(boxed) as *mut u8 as u32
}
