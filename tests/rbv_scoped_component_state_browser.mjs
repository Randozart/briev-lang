// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Headless Chromium regression for two independent component mounts.
// Exit codes: 0 = passed, 1 = assertion/page failure, 3 = browser unavailable.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const pageArg = process.argv[2];
if (!pageArg) {
    console.error('usage: node rbv_scoped_component_state_browser.mjs <page.html>');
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
    await page.goto(pathToFileURL(pagePath).href, { waitUntil: 'load' });
    await page.waitForFunction(() => {
        const values = [...document.querySelectorAll('.counter-value')]
            .map((el) => el.textContent.trim());
        return values.length === 2 && values.every((value) => value === '0');
    }, null, { timeout: 8000 });

    await page.locator('.counter-input').nth(0).fill('7');
    await page.waitForFunction(() => {
        const values = [...document.querySelectorAll('.counter-value')]
            .map((el) => el.textContent.trim());
        return JSON.stringify(values) === JSON.stringify(['7', '0']);
    }, null, { timeout: 8000 });

    await page.locator('.counter-input').nth(1).fill('3');
    await page.waitForFunction(() => {
        const values = [...document.querySelectorAll('.counter-value')]
            .map((el) => el.textContent.trim());
        return JSON.stringify(values) === JSON.stringify(['7', '3']);
    }, null, { timeout: 8000 });

    assert.equal(await page.locator('.counter-input').count(), 2, 'two inputs');
    assert.equal(await page.locator('.counter-value').count(), 2, 'two readouts');
    assert.deepEqual(pageErrors, [], 'page errors');
    assert.deepEqual(consoleErrors, [], 'console errors');
    console.log('rbv_scoped_component_state_browser: OK');
} finally {
    await browser.close();
}
