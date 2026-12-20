//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Execute the #327 nested struct-field foreach transaction on wasm32 and
// assert the transaction reads every nested List<Item> element into total.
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
const layout = Number(api.state_layout());
const data = new DataView(memory.buffer);
const fieldCount = data.getUint32(layout, true);
assert.equal(fieldCount, 3, 'expected total, files, and generation state fields');

let totalOffset = null;
for (let i = 0; i < fieldCount; i += 1) {
  const row = layout + 16 + i * 16;
  if (data.getUint32(row, true) === 0) {
    totalOffset = data.getUint32(row + 4, true);
    assert.equal(data.getUint32(row + 8, true), 4, 'total must be an i32 slot');
  }
}
assert.notEqual(totalOffset, null, 'total field missing from state layout');
assert.equal(data.getInt32(state + totalOffset, true), 0, 'initial total');

api.sum_items(state);
assert.equal(
  data.getInt32(state + totalOffset, true),
  30,
  'nested foreach must sum (1 + 11) + (4 + 14) = 30'
);
console.log('issue327 nested foreach wasm: OK');
