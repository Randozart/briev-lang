// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Headless Chromium assertions for RBV issues #303, #304 and #305.
//
// Usage:
//   node tests/rbv_issue_303_305_browser.mjs <bundle-build-output-dir>
//
// Environment:
//   PLAYWRIGHT_MODULE=/path/to/playwright/index.js   (optional module override)
//   PLAYWRIGHT_EXECUTABLE=/path/to/chrome            (optional browser override)
//
// Exit codes: 0 = assertions passed, 1 = page/assertion failure, 3 = browser
// or Playwright unavailable in this environment (reported as a skip).
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const root = resolve(process.argv[2] || '');
if (!root) {
    console.error('usage: node rbv_issue_303_305_browser.mjs <bundle-build-output-dir>');
    process.exit(2);
}

let chromium;
try {
    const require = createRequire(import.meta.url);
    ({ chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright'));
} catch (error) {
    console.log(`SKIP: Playwright is not importable (${error.message})`);
    process.exit(3);
}

let executablePath = process.env.PLAYWRIGHT_EXECUTABLE || '';
if (!executablePath) {
    const bundled = chromium.executablePath();
    if (bundled && existsSync(bundled)) executablePath = bundled;
}
if (!executablePath || !existsSync(executablePath)) {
    console.log('SKIP: no Playwright Chromium executable is available (set PLAYWRIGHT_EXECUTABLE)');
    process.exit(3);
}

const browser = await chromium.launch({ executablePath, headless: true });

const pageErrors = [];
const consoleErrors = [];
const page = await browser.newPage();
page.on('pageerror', (error) => pageErrors.push(error.message));
page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
});

async function load(name, booted) {
    pageErrors.length = 0;
    consoleErrors.length = 0;
    const pagePath = resolve(root, `${name}.html`);
    assert.ok(existsSync(pagePath), `missing bundle page: ${pagePath}`);
    await page.goto(pathToFileURL(pagePath).href, { waitUntil: 'load' });
    await page.waitForFunction(booted, null, { timeout: 8000 });
}

async function visibilityIs(expected) {
    await page.waitForFunction((wanted) => {
        for (const [id, visible] of Object.entries(wanted)) {
            const element = document.getElementById(id);
            if (!element) return false;
            if ((element.style.display !== 'none') !== visible) return false;
        }
        return true;
    }, expected, { timeout: 5000 });
}

try {
    await load('rbv_issue303_plain_struct_each', () => {
        const ids = [...document.querySelectorAll('.row-id')].map((el) => el.textContent.trim());
        const ordinals = [...document.querySelectorAll('.row-ordinal')].map((el) => el.textContent.trim());
        return JSON.stringify(ids) === JSON.stringify(['alpha', 'beta'])
            && JSON.stringify(ordinals) === JSON.stringify(['1', '2']);
    });
    assert.deepEqual(pageErrors, [], '303a page errors');
    assert.deepEqual(consoleErrors, [], '303a console errors');

    await load('rbv_issue303_string_item_trigger', () =>
        document.querySelectorAll('.pick-row').length === 2
        && [...document.querySelectorAll('.pick-row')].map((el) => el.textContent.trim()).join(',') === 'alpha,beta');
    await page.locator('.pick-row').nth(0).click();
    await page.waitForFunction(() => document.getElementById('picked')?.textContent.trim() === 'alpha');
    await page.locator('.pick-row').nth(1).click();
    await page.waitForFunction(() => document.getElementById('picked')?.textContent.trim() === 'beta');
    assert.deepEqual(pageErrors, [], '303b page errors');
    assert.deepEqual(consoleErrors, [], '303b console errors');

    await load('rbv_issue305_nested_siblings', () => {
        const names = [...document.querySelectorAll('.name')].map((el) => el.textContent.trim());
        const descs = [...document.querySelectorAll('.desc')].map((el) => el.textContent.trim());
        return document.querySelectorAll('.card').length === 2
            && JSON.stringify(names) === JSON.stringify(['alpha', 'beta'])
            && JSON.stringify(descs) === JSON.stringify(['first', 'second'])
            && document.getElementById('after-each')?.textContent.trim() === '3';
    });
    assert.deepEqual(pageErrors, [], '305 page errors');
    assert.deepEqual(consoleErrors, [], '305 console errors');

    await load('rbv_issue304_visibility', () =>
        document.getElementById('flag-state')?.textContent.trim() === 'false');
    await visibilityIs({
        'neg-show': true,
        'neg-hide': false,
        'conj-show': false,
        'single-show': false,
        'compare-show': true,
        'literal-show': true,
    });
    assert.equal(await page.locator('#class-target').evaluate((el) => el.classList.contains('active')), false);

    await visibilityIs({ alternative: false, inverse: true, 'binding-order': false,
        grouped: false, constant: false, 'constant-hide': false });
    await page.locator('#set-flag').click();
    await page.waitForFunction(() => document.getElementById('flag-state')?.textContent.trim() === 'true');
    await visibilityIs({
        'neg-show': false,
        'neg-hide': true,
        'conj-show': true,
        'single-show': true,
        'compare-show': true,
        'literal-show': true,
    });
    assert.equal(await page.locator('#class-target').evaluate((el) => el.classList.contains('active')), true);

    await visibilityIs({ alternative: true, inverse: false, 'binding-order': true });
    await page.locator('#clear-other').click();
    await visibilityIs({
        'neg-show': false,
        'neg-hide': true,
        'conj-show': false,
        'single-show': true,
        'compare-show': false,
        'literal-show': true,
    });

    await page.locator('#restore-other').click();
    await visibilityIs({ 'conj-show': true, 'compare-show': true });

    await page.locator('#clear-flag').click();
    await page.waitForFunction(() => document.getElementById('flag-state')?.textContent.trim() === 'false');
    await visibilityIs({
        'neg-show': true,
        'neg-hide': false,
        'conj-show': false,
        'single-show': false,
        'compare-show': true,
        'literal-show': true,
    });
    assert.equal(await page.locator('#class-target').evaluate((el) => el.classList.contains('active')), false);
    await page.locator('#clear-other').click();
    await visibilityIs({ alternative: true, inverse: false, 'binding-order': false, grouped: true });
    await page.locator('#restore-other').click();
    await visibilityIs({ alternative: false, inverse: true, grouped: false });
    assert.deepEqual(pageErrors, [], '304 page errors');
    assert.deepEqual(consoleErrors, [], '304 console errors');

    console.log('rbv_issue_303_305_browser: OK');
} finally {
    await browser.close();
}
