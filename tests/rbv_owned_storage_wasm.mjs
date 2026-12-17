//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Execute the generated wasm for owned_storage_control_flow_wasm.rbv with the
// same browser heap implementation the shipped page uses.
import assert from 'node:assert/strict';
import fs from 'node:fs';

const source = fs.readFileSync(new URL('../src/glue/web_heap.js', import.meta.url), 'utf8');
const { createWebHeap } = await import('data:text/javascript;base64,' +
  Buffer.from(source + '\nexport { createWebHeap };').toString('base64'));
let memory;
const heap = createWebHeap(() => memory);
const { instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[2]), {
  env: { ...heap, __web_flush_state: () => {} },
});
memory = instance.exports.memory;
const api = instance.exports;
api.__web_boot();
const state = api.__briev_state_ptr();
api.run_both(state);
const pointer = api.__view_items_results(state);
const data = new DataView(memory.buffer);
const count = Number(data.getBigInt64(pointer, true));
const values = Array.from({ length: count }, (_, index) => {
  const string = Number(data.getBigUint64(pointer + 8 + index * 8, true));
  const size = Number(data.getBigUint64(string, true));
  return new TextDecoder().decode(new Uint8Array(memory.buffer, string + 8, size));
});
assert.deepEqual(values, ['f0', 't1']);
console.log('WASM conditional ownership: static false path retained and true path freed safely');
