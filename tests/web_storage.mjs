// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
const source = readFileSync(new URL('../lib/glue/web/storage.js', import.meta.url));
const {local_get, local_set, local_remove} = await import('data:text/javascript;base64,' + source.toString('base64'));
const data = new Map();
globalThis.window = {localStorage:{
    getItem:key=>data.get(key) ?? null,
    setItem:(key,value)=>data.set(key,value),
    removeItem:key=>data.delete(key)
}};
assert.equal(local_get('theme','auto'),'auto');
for (const value of ['', '紫']) {
    assert.equal(local_set('theme',value),true);
    assert.equal(local_get('theme','auto'),value);
}
assert.equal(local_remove('theme'),true);
assert.equal(local_get('theme','auto'),'auto');
Object.defineProperty(window,'localStorage',{get(){throw new Error('denied')}});
assert.equal(local_set('theme','bv'),false);
assert.equal(local_remove('theme'),false);
assert.equal(local_get('theme','auto'),'auto');
