// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Headless Chromium assertions for item-scoped b-class/b-show expressions.
//
// Usage: node tests/rbv_item_expression_controls_browser.mjs <bundle-output-dir>
// Exit codes: 0 passed, 1 assertion/page failure, 3 browser unavailable.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const root = resolve(process.argv[2] || '');
if (!root) {
    console.error('usage: node rbv_item_expression_controls_browser.mjs <bundle-output-dir>');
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

try {
    const pagePath = resolve(root, 'rbv_item_expression_controls.html');
    assert.ok(existsSync(pagePath), `missing bundle page: ${pagePath}`);
    await page.goto(pathToFileURL(pagePath).href, { waitUntil: 'load' });
    await page.waitForFunction(() => document.querySelectorAll('.item').length === 3, null, { timeout: 8000 });

    const visible = (selector) => page.evaluate((s) =>
        [...document.querySelectorAll(s)].map(el => el.style.display !== 'none'), selector);
    assert.deepEqual(await visible('.either'), [true, true, false]);
    assert.deepEqual(await visible('.inverse'), [false, false, true]);
    const readState = () => page.evaluate(() => [...document.querySelectorAll('.item')].map((el) => ({
        text: el.textContent.trim(),
        read: el.classList.contains('read'),
        ready: el.classList.contains('ready'),
        shown: el.style.display !== 'none',
    })));

    assert.deepEqual(await readState(), [
        { text: 'alpha', read: true, ready: true, shown: true },
        { text: 'beta', read: false, ready: false, shown: false },
        { text: 'gamma', read: true, ready: true, shown: false },
    ]);

    await page.evaluate(() => {
        window.__itemExpressionNodes = [...document.querySelectorAll('.item')];
    });
    await page.locator('#flip').click();
    await page.waitForFunction(
        () => document.querySelectorAll('.item')[0]?.classList.contains('read') === false,
        null,
        { timeout: 5000 },
    );

    assert.deepEqual(await readState(), [
        { text: 'alpha', read: false, ready: false, shown: false },
        { text: 'beta', read: true, ready: true, shown: true },
        { text: 'gamma', read: true, ready: true, shown: true },
    ]);
    assert.deepEqual(await visible('.either'), [true, true, true]);
    assert.deepEqual(await visible('.inverse'), [false, false, false]);
    assert.equal(await page.evaluate(() => {
        const nodes = [...document.querySelectorAll('.item')];
        return nodes.every((node, i) => node === window.__itemExpressionNodes[i]);
    }), true, 'keyed rows must retain their DOM nodes across data updates');
    assert.deepEqual(pageErrors, [], 'no page errors');
    assert.deepEqual(consoleErrors, [], 'no console errors');
    console.log('rbv_item_expression_controls_browser: OK');
} finally {
    await browser.close();
}
