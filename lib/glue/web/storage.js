// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Accessing the storage property itself can throw in opaque or restricted origins.
export const local_get = (key, fallback) => {
    try { return window.localStorage.getItem(key) ?? fallback; }
    catch { return fallback; }
};
export const local_set = (key, value) => {
    try { window.localStorage.setItem(key, value); return true; }
    catch { return false; }
};
export const local_remove = key => {
    try { window.localStorage.removeItem(key); return true; }
    catch { return false; }
};
