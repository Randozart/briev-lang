// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Headless Chromium closing regression for grouped string `match` arms and
// `foreach` over a list-returning call in a reactive RBV transaction.
//
// Usage: node tests/rbv_match_and_reactive_foreach_browser.mjs <page.html>
// Exit codes: 0 = passed, 1 = assertion/page failure, 3 = browser unavailable.
import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const pageArg = process.argv[2];
if (!pageArg) {
    console.error('usage: node rbv_match_and_reactive_foreach_browser.mjs <page.html>');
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

    const readState = () => page.evaluate(() => ({
        matchA: document.querySelector('#match-a')?.textContent.trim(),
        matchB: document.querySelector('#match-b')?.textContent.trim(),
        matchSingle: document.querySelector('#match-single')?.textContent.trim(),
        matchFallback: document.querySelector('#match-fallback')?.textContent.trim(),
        reactiveSum: document.querySelector('#reactive-sum')?.textContent.trim(),
        reactiveText: document.querySelector('#reactive-text')?.textContent.trim(),
    }));

    await page.waitForFunction(() => {
        const text = (id) => document.querySelector(id)?.textContent.trim();
        return text('#match-a') === '3'
            && text('#match-b') === '3'
            && text('#match-single') === '1'
            && text('#match-fallback') === '0'
            && text('#reactive-sum') === '3'
            && text('#reactive-text') === 'alphabeta';
    }, null, { timeout: 8000 });
    assert.deepEqual(await readState(), {
        matchA: '3',
        matchB: '3',
        matchSingle: '1',
        matchFallback: '0',
        reactiveSum: '3',
        reactiveText: 'alphabeta',
    }, 'initial grouped-match and list-returning foreach values');
    assert.deepEqual(pageErrors, [], 'initial page errors');
    assert.deepEqual(consoleErrors, [], 'initial console errors');

    await page.locator('#advance').click();
    await page.waitForFunction(() => {
        const text = (id) => document.querySelector(id)?.textContent.trim();
        return text('#match-a') === '0'
            && text('#match-b') === '1'
            && text('#match-single') === '3'
            && text('#match-fallback') === '3'
            && text('#reactive-sum') === '7'
            && text('#reactive-text') === 'alphabetagamma';
    }, null, { timeout: 5000 });
    assert.deepEqual(await readState(), {
        matchA: '0',
        matchB: '1',
        matchSingle: '3',
        matchFallback: '3',
        reactiveSum: '7',
        reactiveText: 'alphabetagamma',
    }, 'updated grouped-match and list-returning foreach values');
    assert.deepEqual(pageErrors, [], 'updated page errors');
    assert.deepEqual(consoleErrors, [], 'updated console errors');

    console.log('rbv_match_and_reactive_foreach_browser: OK');
} finally {
    await browser.close();
}
