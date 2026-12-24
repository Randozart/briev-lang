//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Headless Chromium regression for issue #332: nested aggregate Result boot
// and hosted-machine checks must not trap on wasm32.
//
// Usage:
//   node tests/issue332_machine_browser.mjs <machine_boot.html>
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

const [htmlArg] = process.argv.slice(2);
if (!htmlArg) {
    console.error('usage: node issue332_machine_browser.mjs <machine_boot.html>');
    process.exit(2);
}
const htmlPath = resolve(htmlArg);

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
const errors = [];
const consoleErrors = [];
const page = await browser.newPage();
page.on('pageerror', (error) => errors.push(error.message));
page.on('console', (message) => {
    if (message.type() === 'error') consoleErrors.push(message.text());
});

try {
    assert.ok(existsSync(htmlPath), `missing built page: ${htmlPath}`);
    await page.goto(pathToFileURL(htmlPath).href, { waitUntil: 'load' });
    await page.waitForFunction(() => {
        const button = document.querySelector('button');
        const output = document.querySelector('span');
        return Boolean(button) && output?.textContent.trim() === '0';
    }, null, { timeout: 8000 });
    assert.deepEqual(errors, [], 'boot page errors');

    await page.evaluate(() => document.querySelector('button').click());
    await page.waitForFunction(
        () => document.querySelector('span')?.textContent.trim() === '1',
        null,
        { timeout: 5000 },
    );
    assert.deepEqual(errors, [], 'probe page errors');
    assert.deepEqual(consoleErrors, [], 'console errors');
    console.log('issue332_machine_browser: OK booted, seed=1, capabilities/frame/write/range checks passed');
} finally {
    await browser.close();
}
