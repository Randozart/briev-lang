// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Pass the compiled tests/fixtures/web_controls.rbv HTML as the only argument.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const html = readFileSync(process.argv[2], 'utf8');
const script = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1];
const calls = [];
const data = new Map();
const key = new EventTarget();
const result = {};
globalThis.document = {
    getElementById: id => ({key, result})[id],
    documentElement: {
        setAttribute(name, value) { calls.push(name); data.set(name, value); },
        getAttribute(name) { calls.push(name); return data.get(name); }
    }
};
globalThis.requestAnimationFrame = () => {};
const ready = script.replace('createApp(__briev_wasm);', 'await createApp(__briev_wasm);');
await import('data:text/javascript;base64,' + Buffer.from(ready).toString('base64'));
for (const value of ['dialect', 'a-23', 'view-mode', 'z9']) {
    calls.length = 0;
    key.value = value;
    key.dispatchEvent(new Event('input'));
    assert.equal(result.textContent, 'accepted');
    assert.deepEqual(calls, ['data-' + value, 'data-' + value]);
}
for (const value of ['', '0abc', '-x', 'aX', 'x" onclick', 'a紫', 'a_b', 'a.b']) {
    calls.length = 0;
    key.value = value;
    key.dispatchEvent(new Event('input'));
    assert.equal(result.textContent, 'rejected');
    assert.deepEqual(calls, []);
}
