// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Keep keys in the data namespace. Never interpret values as markup or selectors.
export const host_root_data_get = (key, fallback) => {
    try { return document.documentElement.getAttribute('data-' + key) ?? fallback; }
    catch { return fallback; }
};
export const host_root_data_set = (key, value) => {
    try { document.documentElement.setAttribute('data-' + key, value); }
    catch { return false; }
    return true;
};
export const select_value = (id, value) => {
    const menu = document.getElementById(id);
    if (menu?.tagName !== 'SELECT' || menu.multiple || menu.matches(':disabled')) return false;
    for (const option of menu.options) {
        if (option.value !== value || option.disabled || option.parentElement.disabled) continue;
        menu.selectedIndex = option.index;
        return true;
    }
    return false;
};
export const radio_value = (id, name, value) => {
    const group = document.getElementById(id);
    if (group?.tagName !== 'FIELDSET') return false;
    for (const input of group.querySelectorAll('input[type="radio"]')) {
        if (input.name !== name || input.value !== value || input.matches(':disabled')) continue;
        input.checked = true;
        return true;
    }
    return false;
};
export const link_https = (id, url) => {
    const link = document.getElementById(id);
    if (link?.tagName !== 'A') return false;
    try {
        const destination = new URL(url);
        if (destination.protocol !== 'https:' || destination.username || destination.password) return false;
        link.href = destination.href;
        return true;
    } catch { return false; }
};
