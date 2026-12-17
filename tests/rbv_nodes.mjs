// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Run generated WASM and its DOM bindings. The frame clock and timers are manual.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

const html = readFileSync(process.argv[2], 'utf8');
const elements = new Map();
function element(id) {
    if (!elements.has(id)) elements.set(id, Object.assign(new EventTarget(), {style:{}}));
    return elements.get(id);
}
globalThis.document = {getElementById:element};
const timers = new Map();
let timerId = 0;
let clock = 0;
globalThis.performance = {now: () => clock};
globalThis.CustomEvent = class extends Event {};
globalThis.window = Object.assign(new EventTarget(), {
    setTimeout(callback, delay) {
        timers.set(++timerId, {callback, delay});
        return timerId;
    },
    clearTimeout(id) { timers.delete(id); }
});
let frame;
globalThis.requestAnimationFrame = callback => { frame = callback; };
const script = html.match(/<script type="module">([\s\S]*?)<\/script>/)[1];
const ready = script.replace('createApp(__briev_wasm);', 'await createApp(__briev_wasm);');
await import('data:text/javascript;base64,' + Buffer.from(ready).toString('base64'));

const click = el => el.dispatchEvent(new Event('click'));
const visible = el => el.style.display === '';
const text = el => String(el.textContent);
frame();
if (elements.has('temperature')) {
    const alarm = element('alarm');
    assert.equal(text(element('temperature')), '61');
    assert.equal(visible(alarm), false);
    click(element('step'));
    assert.equal(text(element('temperature')), '82');
    assert.equal(visible(alarm), false, 'advance should only sample');
    frame();
    assert.ok(visible(alarm));
    click(element('step'));
    frame();
    assert.equal(text(element('temperature')), '68');
    assert.ok(visible(alarm));
    click(element('ack'));
    frame();
    assert.equal(visible(alarm), false);
    element('threshold').value = '65';
    element('threshold').dispatchEvent(new Event('input'));
    frame();
    assert.ok(visible(alarm), 'changing the threshold alone should latch');

    const temperature = element('temperature');
    const missed = element('missed');
    function nextWake(delay) {
        assert.equal(timers.size, 1);
        const [[id, timer]] = timers;
        assert.equal(timer.delay, delay);
        return () => {
            timers.delete(id);
            timer.callback();
            frame();
        };
    }

    clock = 100;
    click(element('play'));
    click(element('play'));
    const early = nextWake(1600);
    clock = 1699;
    early();
    assert.equal(text(temperature), '68');
    const first = nextWake(1);
    clock = 1700;
    first();
    assert.equal(text(temperature), '61');
    const late = nextWake(1600);
    clock = 6600;
    late();
    assert.equal(text(temperature), '82');
    assert.equal(text(missed), '2');
    nextWake(1500);
    click(element('step'));
    assert.equal(text(temperature), '68');
    nextWake(1500);
    click(element('pause'));
    assert.equal(timers.size, 0);
    window.dispatchEvent(new Event('thermal_replay_wake'));
    assert.equal(text(temperature), '68');

    clock = 2147483500;
    click(element('play'));
    assert.equal(text(missed), '0');
    const wrapped = nextWake(1600);
    clock += 1600;
    wrapped();
    assert.equal(text(temperature), '61');
    nextWake(1600);
} else {
    const byTag = tag => Array.from(html.matchAll(new RegExp('<'+tag+' id="([^"]+)"','g')), m=>element(m[1]));
    const readings = byTag('p');
    const alarms = byTag('output');
    assert.deepEqual(readings.map(text), ['61','61']);
    assert.deepEqual(alarms.map(visible), [false,false]);
    click(byTag('button')[0]);
    frame();
    assert.deepEqual(readings.map(text), ['82','61']);
    assert.deepEqual(alarms.map(visible), [true,false]);
}
