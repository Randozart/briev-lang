// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Headless Chromium regression: a camelCase `b-each` iterable keeps its
// source case and materializes keyed rows with projected item fields.
//
// Usage: node tests/rbv_camel_iterable_each_browser.mjs <page.html>
// Exit codes: 0 = passed, 1 = assertion/page failure, 3 = browser unavailable.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const pageArg = process.argv[2];
if (!pageArg) {
    console.error('usage: node rbv_camel_iterable_each_browser.mjs <page.html>');
    process.exit(2);
}
const pagePath = resolve(pageArg);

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
try {
    const page = await browser.newPage();
    const pageErrors = [];
    const consoleErrors = [];
    page.on('pageerror', (error) => pageErrors.push(error.message));
    page.on('console', (message) => {
        if (message.type() === 'error') consoleErrors.push(message.text());
    });
    assert.ok(existsSync(pagePath), `missing page: ${pagePath}`);
    await page.goto(pathToFileURL(pagePath).href, { waitUntil: 'load' });
    await page.waitForFunction(() => {
        const ids = [...document.querySelectorAll('.cell-id')].map((el) => el.textContent.trim());
        const ordinals = [...document.querySelectorAll('.cell-ordinal')].map((el) => el.textContent.trim());
        return JSON.stringify(ids) === JSON.stringify(['alpha', 'beta'])
            && JSON.stringify(ordinals) === JSON.stringify(['7', '9']);
    }, null, { timeout: 8000 });
    assert.equal(await page.locator('.cell-id').count(), 2, 'keyed row count');
    assert.deepEqual(pageErrors, [], 'page errors');
    assert.deepEqual(consoleErrors, [], 'console errors');
    console.log('rbv_camel_iterable_each_browser: OK');
} finally {
    await browser.close();
}
