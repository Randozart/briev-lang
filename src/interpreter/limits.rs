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

//! Deterministic execution limits for untrusted reference-interpreter runs.
//!
//! 2026-12-19 (#289 Slice 1): the browser kernel installs a finite fuel budget
//! and call-depth ceiling before evaluation. Native compiler runs leave limits
//! unset and keep their unbounded reference behavior. Fuel is charged at
//! expression, statement and call boundaries, so exhaustion is independent of
//! wall-clock speed. Undo: replace the thread-local governor with a field on a
//! future interpreter execution object.

use crate::errors::RuntimeError;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;

/// Deterministic resource limits for one interpreter run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionLimits {
    pub fuel_steps: u64,
    pub max_call_depth: u32,
}

#[derive(Debug, Clone, Copy)]
struct LimitState {
    fuel_limit: u64,
    fuel_remaining: u64,
    max_call_depth: u32,
    call_depth: u32,
}

thread_local! {
    static LIMITS: RefCell<Option<LimitState>> = const { RefCell::new(None) };
    static FUEL_SUSPENDED: Cell<u32> = const { Cell::new(0) };
}

/// Install (or clear) deterministic limits for the calling thread. Returns the
/// previous limit configuration, if any.
pub fn install_execution_limits(limits: Option<ExecutionLimits>) -> Option<ExecutionLimits> {
    LIMITS.with(|slot| {
        let previous = slot.borrow().map(|state| ExecutionLimits {
            fuel_steps: state.fuel_limit,
            max_call_depth: state.max_call_depth,
        });
        let next = limits.map(|limits| LimitState {
            fuel_limit: limits.fuel_steps,
            fuel_remaining: limits.fuel_steps,
            max_call_depth: limits.max_call_depth,
            call_depth: 0,
        });
        *slot.borrow_mut() = next;
        previous
    })
}

/// Suspend fuel charges inside host setup/teardown code that is not user work.
/// The browser kernel uses this around request/result bookkeeping only.
pub fn with_fuel_suspended<R>(f: impl FnOnce() -> R) -> R {
    FUEL_SUSPENDED.with(|count| count.set(count.get() + 1));
    let result = f();
    FUEL_SUSPENDED.with(|count| count.set(count.get().saturating_sub(1)));
    result
}

/// Charge one deterministic fuel unit at an evaluation boundary.
pub fn charge_fuel() -> Result<(), RuntimeError> {
    let suspended = FUEL_SUSPENDED.with(Cell::get) > 0;
    if suspended {
        return Ok(());
    }
    LIMITS.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return Ok(());
        };
        if state.fuel_remaining == 0 {
            return Err(RuntimeError::FuelExhausted {
                limit: state.fuel_limit,
            });
        }
        state.fuel_remaining -= 1;
        Ok(())
    })
}

/// Guard for one call frame. Dropping the guard returns the depth counter.
pub struct CallDepthGuard {
    _private: PhantomData<()>,
}

impl Drop for CallDepthGuard {
    fn drop(&mut self) {
        LIMITS.with(|slot| {
            if let Some(state) = slot.borrow_mut().as_mut() {
                state.call_depth = state.call_depth.saturating_sub(1);
            }
        });
    }
}

/// Enter one callable frame, failing if the configured ceiling is exceeded.
pub fn enter_call() -> Result<CallDepthGuard, RuntimeError> {
    LIMITS.with(|slot| {
        let mut borrow = slot.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return Ok(CallDepthGuard {
                _private: PhantomData,
            });
        };
        if state.call_depth >= state.max_call_depth {
            return Err(RuntimeError::CallDepthExceeded {
                limit: u64::from(state.max_call_depth),
            });
        }
        state.call_depth += 1;
        Ok(CallDepthGuard {
            _private: PhantomData,
        })
    })
}

/// Current fuel remaining, for diagnostics/tests. `None` means unlimited.
pub fn fuel_remaining() -> Option<u64> {
    LIMITS.with(|slot| slot.borrow().map(|state| state.fuel_remaining))
}

/// Current call depth, for diagnostics/tests.
pub fn call_depth() -> u32 {
    LIMITS.with(|slot| slot.borrow().map(|state| state.call_depth).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_limits(limits: ExecutionLimits, f: impl FnOnce()) {
        let previous = install_execution_limits(Some(limits));
        f();
        let _ = install_execution_limits(previous);
        let _ = install_execution_limits(None);
    }

    #[test]
    fn fuel_is_counted_and_exhausts_deterministically() {
        with_limits(
            ExecutionLimits {
                fuel_steps: 2,
                max_call_depth: 4,
            },
            || {
                assert!(charge_fuel().is_ok());
                assert!(charge_fuel().is_ok());
                assert!(matches!(
                    charge_fuel(),
                    Err(RuntimeError::FuelExhausted { limit: 2 })
                ));
                assert_eq!(fuel_remaining(), Some(0));
            },
        );
    }

    #[test]
    fn call_depth_guard_unwinds_on_drop() {
        with_limits(
            ExecutionLimits {
                fuel_steps: 100,
                max_call_depth: 1,
            },
            || {
                let guard = enter_call().expect("first frame");
                assert!(matches!(
                    enter_call(),
                    Err(RuntimeError::CallDepthExceeded { limit: 1 })
                ));
                drop(guard);
                assert!(enter_call().is_ok());
            },
        );
    }
}
