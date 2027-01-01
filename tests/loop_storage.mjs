//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
import assert from 'node:assert/strict';
import fs from 'node:fs';

const source = fs.readFileSync(new URL('../src/glue/web_heap.js', import.meta.url), 'utf8');
const { createWebHeap } = await import('data:text/javascript;base64,' +
  Buffer.from(source + '\nexport { createWebHeap };').toString('base64'));

let memory = null;
const heap = createWebHeap(() => memory);
const { instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[2]), {
  env: {
    ...heap,
    __web_flush_state: () => {},
  },
});
memory = instance.exports.memory;
const api = instance.exports;
api.__web_boot();

const state = Number(api.__briev_state_ptr());
const data = new DataView(memory.buffer);
const layout = Number(api.state_layout());
const total = state + data.getUint32(layout + 20, true);
assert.equal(data.getUint32(layout + 16, true), 0);
assert.equal(data.getInt32(total, true), 0);
for (let run = 1; run <= 3; run++) {
  api.calculate(state);
  // One increment per even i, the enclosing delta after every inner
  // loop, and one increment for each fresh one-element range.
  assert.equal(data.getInt32(total, true), run * (8 * (2048 + 7) + 32768));
}
