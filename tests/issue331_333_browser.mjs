//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Headless Chromium assertions for RBV issues #331, #333, #335 and #336.
//
// Usage:
//   node tests/issue331_333_browser.mjs <probe.html> <keyed.html> <truth.html> <guarded-term.html>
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

const [probeArg, keyedArg, truthArg, guardedTermArg] = process.argv.slice(2);
if (!probeArg || !keyedArg || !truthArg || !guardedTermArg) {
    console.error('usage: node issue331_333_browser.mjs <probe.html> <keyed.html> <truth.html> <guarded-term.html>');
    process.exit(2);
}
const probePath = resolve(probeArg);
const keyedPath = resolve(keyedArg);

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

async function load(pagePath, booted) {
    pageErrors.length = 0;
    consoleErrors.length = 0;
    assert.ok(existsSync(pagePath), `missing bundle page: ${pagePath}`);
    await page.goto(pathToFileURL(pagePath).href, { waitUntil: 'load' });
    await page.waitForFunction(booted, null, { timeout: 8000 });
}

try {
    await load(resolve(truthArg), () => document.querySelectorAll('button').length === 4);
    for (const [label, expected] of [
        ['EvenTrue', 'Correct'], ['EvenFalse', 'Try again'],
        ['OddFalse', 'Correct'], ['OddTrue', 'Try again'],
    ]) {
        await page.getByRole('button', { name: label, exact: true }).click();
        await page.waitForFunction(
            (text) => document.querySelector('output')?.textContent.trim() === text,
            expected,
            { timeout: 5000 },
        );
    }
    assert.deepEqual(pageErrors, [], '335 page errors');
    assert.deepEqual(consoleErrors, [], '335 console errors');

    // A real memory growth invalidates cached views. Capture the exported
    // memory without replacing any transaction or its observable effects.
    await page.addInitScript(() => {
        const instantiate = WebAssembly.instantiate;
        WebAssembly.instantiate = async (...args) => {
            const result = await instantiate(...args);
            window.fixtureMemory = (result.instance ?? result).exports.memory;
            return result;
        };
    });
    await load(resolve(guardedTermArg), () =>
        document.querySelector('output')?.textContent.trim() === '0');
    await page.waitForFunction(() => document.querySelector('#startup')?.textContent === '2');
    await page.evaluate(() => window.fixtureMemory.grow(1));
    for (const [label, expected] of [
        ['Add', '1'],
        ['Toggle', '1'],
        ['Add', '1'],
        ['Reset', '-1'],
        ['Add', '0'],
        ['Read', '2'],
        ['Bump', '2'],
        ['Read', '3'],
        ['Expression', '5'],
    ]) {
        // Read after the click handler returns, including when a successful
        // checkpoint is supposed to leave the displayed value unchanged.
        const actual = await page.evaluate((name) => {
            const button = [...document.querySelectorAll('button')]
                .find((candidate) => candidate.textContent.trim() === name);
            if (!button) throw new Error(`missing control: ${name}`);
            button.click();
            return document.querySelector('output')?.textContent.trim();

        }, label);
        assert.equal(actual, expected, `336 ${label}`);
    }
    assert.equal(await page.locator('#startup').textContent(), '2');
    await page.evaluate(() => window.dispatchEvent(new Event('sample')));
    assert.equal(await page.locator('output').textContent(), '3');
    for (const [label, expected] of [['Field', 'Entrée'], ['Literal', 'Æ, B: C']]) {
        await page.getByText(label, { exact: true }).click();
        assert.equal(await page.locator('span').textContent(), expected);
    }
    assert.deepEqual(pageErrors, [], '336 page errors');
    assert.deepEqual(consoleErrors, [], '336 console errors');

    await load(probePath, () => {
        const button = document.querySelector('button');
        const output = document.querySelector('span');
        return Boolean(button) && output?.textContent.trim() === '0';
    });
    await page.evaluate(() => document.querySelector('button').click());
    await page.waitForFunction(
        () => document.querySelector('span')?.textContent.trim() === '7',
        null,
        { timeout: 5000 },
    );
    assert.deepEqual(pageErrors, [], '331 page errors');
    assert.deepEqual(consoleErrors, [], '331 console errors');

    await load(keyedPath, () => {
        const chips = document.querySelectorAll('.chip');
        if (chips.length !== 2) return false;
        const [first, second] = chips;
        return first.getAttribute('aria-label') === 'Before'
            && first.querySelector('span')?.textContent.trim() === 'Before'
            && getComputedStyle(first).backgroundColor === 'rgb(255, 0, 0)'
            && second.getAttribute('aria-label') === 'Sibling'
            && second.querySelector('span')?.textContent.trim() === 'Sibling'
            && getComputedStyle(second).backgroundColor === 'rgb(0, 128, 0)';
    });

    await page.evaluate(() => {
        const chips = document.querySelectorAll('.chip');
        const update = document.getElementById('update');
        if (chips.length !== 2 || !update) throw new Error('keyed fixture is missing controls');
        window.__issue331_333_target = chips[0];
        window.__issue331_333_sibling = chips[1];
        chips[0].focus();
        update.click();
    });

    await page.waitForFunction(() => {
        const chips = document.querySelectorAll('.chip');
        if (chips.length !== 2) return false;
        const [first, second] = chips;
        return first === window.__issue331_333_sibling
            && second === window.__issue331_333_target
            && document.activeElement === window.__issue331_333_target
            && first.getAttribute('aria-label') === 'Sibling'
            && first.querySelector('span')?.textContent.trim() === 'Sibling'
            && getComputedStyle(first).backgroundColor === 'rgb(0, 128, 0)'
            && second.getAttribute('aria-label') === 'After'
            && second.querySelector('span')?.textContent.trim() === 'After'
            && getComputedStyle(second).backgroundColor === 'rgb(0, 0, 255)';
    }, null, { timeout: 5000 });

    assert.equal(await page.locator('.chip').count(), 2, '333 keyed row count after update');
    assert.deepEqual(pageErrors, [], '333 page errors after update');
    assert.deepEqual(consoleErrors, [], '333 console errors after update');

    await page.evaluate(() => {
        const remove = document.getElementById('remove');
        if (!remove) throw new Error('keyed fixture is missing remove control');
        remove.click();
    });

    await page.waitForFunction(() => {
        const chips = document.querySelectorAll('.chip');
        if (chips.length !== 1) return false;
        const chip = chips[0];
        return chip === window.__issue331_333_target
            && !window.__issue331_333_sibling.isConnected
            && document.activeElement === chip
            && chip.getAttribute('aria-label') === 'After'
            && chip.querySelector('span')?.textContent.trim() === 'After'
            && getComputedStyle(chip).backgroundColor === 'rgb(0, 0, 255)';
    }, null, { timeout: 5000 });

    assert.equal(await page.locator('.chip').count(), 1, '333 keyed row count after removal');
    assert.deepEqual(pageErrors, [], '333 page errors');
    assert.deepEqual(consoleErrors, [], '333 console errors');

    console.log('issue331_333_browser: OK');
} finally {
    await browser.close();
}
