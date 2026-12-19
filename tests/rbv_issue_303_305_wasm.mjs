// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Runtime assertions for RBV issue batch #303/#305 without a browser:
// - #303a: the wasm row materializer flattens a plain struct into typed fields
// - #303b: a String transaction parameter crosses the wasm ABI as a pointer
// - #305: a nested same-tag item template keeps both field projections
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const root = resolve(process.argv[2] || '');
if (!root) {
    console.error('usage: node rbv_issue_303_305_wasm.mjs <split-build-output-dir>');
    process.exit(2);
}

const heapSource = readFileSync(new URL('../src/glue/web_heap.js', import.meta.url), 'utf8');
const { createWebHeap } = await import(
    'data:text/javascript;base64,' +
    Buffer.from(heapSource + '\nexport { createWebHeap };').toString('base64')
);

function readString(memory, ptr) {
    const dv = new DataView(memory.buffer);
    const len = Number(dv.getBigUint64(ptr, true));
    const bytes = new Uint8Array(memory.buffer, ptr + 8, len);
    return new TextDecoder().decode(bytes);
}

async function instantiate(name) {
    let memory = null;
    const flushes = [];
    const heap = createWebHeap(() => memory);
    const bytes = readFileSync(join(root, `${name}.wasm`));
    const { instance } = await WebAssembly.instantiate(bytes, {
        env: {
            ...heap,
            __web_flush_state: (updatesPtr, count) => {
                const dv = new DataView(memory.buffer);
                let offset = updatesPtr;
                for (let i = 0; i < count; i++) {
                    flushes.push({
                        handle: dv.getUint32(offset, true),
                        valPtr: dv.getUint32(offset + 4, true),
                        valLen: dv.getUint32(offset + 8, true),
                    });
                    offset += 12;
                }
            },
        },
    });
    memory = instance.exports.memory;
    return { api: instance.exports, memory, heap, flushes };
}

function callTxn(api, state, name, ...args) {
    const fn = api[name] || api[`txn_${name}`];
    assert.ok(fn, `missing wasm export for transaction '${name}'`);
    fn(state, ...args);
}

function snapshotRows(memory, ptr, fieldCount, stringFields) {
    const dv = new DataView(memory.buffer);
    const count = Number(dv.getBigInt64(ptr, true));
    const rows = [];
    for (let i = 0; i < count; i++) {
        const row = ptr + 8 + i * fieldCount * 8;
        const values = [];
        for (let field = 0; field < fieldCount; field++) {
            const word = dv.getBigInt64(row + field * 8, true);
            if (stringFields.includes(field)) {
                const stringPtr = Number(BigInt.asUintN(32, BigInt(word)));
                values.push(readString(memory, stringPtr));
            } else {
                values.push(Number(word));
            }
        }
        rows.push(values);
    }
    return rows;
}

function findStringFieldHandle(api, memory) {
    const layoutPtr = api.state_layout();
    const dv = new DataView(memory.buffer);
    const count = dv.getUint32(layoutPtr, true);
    const handles = [];
    for (let i = 0; i < count; i++) {
        const row = layoutPtr + 16 + i * 16;
        const handle = dv.getUint32(row, true);
        const typeTag = dv.getUint32(row + 12, true);
        if (typeTag === 3) handles.push(handle);
    }
    assert.equal(handles.length, 1, `expected one String state field, found ${handles.length}`);
    return handles[0];
}

function encodeBrievString(heap, memory, text) {
    const encoder = new TextEncoder();
    const bytes = encoder.encode(text);
    const ptr = heap.malloc(8 + bytes.length + 1);
    const dv = new DataView(memory.buffer);
    dv.setBigUint64(ptr, BigInt(bytes.length), true);
    const arr = new Uint8Array(memory.buffer);
    arr.set(bytes, ptr + 8);
    arr[ptr + 8 + bytes.length] = 0;
    return ptr;
}

// #303a: plain struct rows flatten to [id, ordinal] fields, not a scalar word.
{
    const { api, memory } = await instantiate('rbv_issue303_plain_struct_each');
    api.__web_boot();
    const state = api.__briev_state_ptr();
    callTxn(api, state, 'init');
    const ptr = api.__view_items_rows(state);
    assert.deepEqual(snapshotRows(memory, ptr, 2, [0]), [
        ['alpha', 1],
        ['beta', 2],
    ]);
}

// #303b: the String parameter can be passed as the wasm [len][bytes] pointer
// and the transaction's committed field flush decodes to the picked value.
{
    const { api, memory, heap, flushes } = await instantiate('rbv_issue303_string_item_trigger');
    api.__web_boot();
    const state = api.__briev_state_ptr();
    callTxn(api, state, 'init');
    const stringHandle = findStringFieldHandle(api, memory);
    flushes.length = 0;
    const pickedPtr = encodeBrievString(heap, memory, 'beta');
    callTxn(api, state, 'pickText', pickedPtr);
    const record = [...flushes].reverse().find((entry) => entry.handle === stringHandle);
    assert.ok(record, `picked field was not flushed: ${JSON.stringify(flushes)}`);
    const dv = new DataView(memory.buffer);
    const storedPtr = Number(dv.getBigUint64(record.valPtr, true));
    assert.equal(readString(memory, storedPtr), 'beta');
}

// #305: both nested siblings remain present in the materialized row projection.
{
    const { api, memory } = await instantiate('rbv_issue305_nested_siblings');
    api.__web_boot();
    const state = api.__briev_state_ptr();
    callTxn(api, state, 'init');
    const ptr = api.__view_items_rows(state);
    assert.deepEqual(snapshotRows(memory, ptr, 2, [0, 1]), [
        ['alpha', 'first'],
        ['beta', 'second'],
    ]);
}

console.log('rbv_issue_303_305_wasm: OK');
