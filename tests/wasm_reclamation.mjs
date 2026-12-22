//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Repeated wasm32 transactions that discard fresh Strings must reclaim their
// temporaries through the same browser heap used by the shipped web runtime.
import assert from 'node:assert/strict';
import fs from 'node:fs';

const source = fs.readFileSync(new URL('../src/glue/web_heap.js', import.meta.url), 'utf8');
const { createWebHeap } = await import('data:text/javascript;base64,' +
  Buffer.from(source + '\nexport { createWebHeap };').toString('base64'));

let memory;
let frees = 0;
let mallocs = 0;
const heap = createWebHeap(() => memory);
const tracked = {
  ...heap,
  malloc: (size) => { mallocs++; return heap.malloc(size); },
  free: (pointer) => { frees++; return heap.free(pointer); },
};
const { instance } = await WebAssembly.instantiate(
  fs.readFileSync(process.argv[2]),
  { env: { ...tracked, __web_flush_state: () => {}, briev_syscall: () => 0n } },
);
memory = instance.exports.memory;
const api = instance.exports;
api.__web_boot();
const state = api.__briev_state_ptr();

for (let i = 0; i < 5; i++) api.run(state);
const warmMemory = memory.buffer.byteLength;
const warmMallocs = mallocs;
for (let i = 0; i < 200; i++) api.run(state);

assert.ok(frees > warmMallocs, 'wasm32 transactions must release shim allocations');
assert.ok(
  memory.buffer.byteLength - warmMemory <= 65536,
  `repeated transactions grew wasm memory by ${memory.buffer.byteLength - warmMemory} bytes`,
);
console.log('WASM reclamation: repeated allocating transactions remain heap-bounded');
