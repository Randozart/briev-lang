// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Keep keys in the data namespace. Never interpret values as markup or selectors.
export const root_data_get = (key, fallback) => {
    if (!/^[a-z][a-z0-9-]*$/.test(key)) return fallback;
    return document.documentElement.getAttribute('data-' + key) ?? fallback;
};
export const root_data_set = (key, value) => {
    if (!/^[a-z][a-z0-9-]*$/.test(key)) return false;
    document.documentElement.setAttribute('data-' + key, value);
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
