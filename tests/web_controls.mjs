// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
const source = readFileSync(new URL('../lib/glue/web/controls.js', import.meta.url));
const {link_https, host_root_data_get, host_root_data_set, select_value, radio_value} =
    await import('data:text/javascript;base64,' + source.toString('base64'));
const attrs = new Map();
const choice = {name:'sizes',value:'紫',checked:false,matches:()=>false};
const disabled = {...choice,value:'off',matches:()=>true};
const menu = {tagName:'SELECT',matches:()=>false,selectedIndex:0,options:[
    {index:0,value:'off',disabled:true},{index:1,value:'紫',parentElement:{}},
    {index:2,value:'hidden',parentElement:{disabled:true}}
]};
const group = {tagName:'FIELDSET',querySelectorAll:()=>[disabled,choice]};
globalThis.document = {
    documentElement:{getAttribute:k=>attrs.get(k),setAttribute:(k,v)=>attrs.set(k,v)},
    getElementById:id=>({menu,group})[id]
};
assert.equal(host_root_data_get('view-mode','default'),'default');
assert.equal(host_root_data_set('view-mode',''),true);
assert.equal(host_root_data_get('view-mode','default'),'');

assert.deepEqual([...attrs],[['data-view-mode','']]);
assert.equal(select_value('menu','紫'),true);
for(const value of ['missing','off','hidden']) assert.equal(select_value('menu',value),false);
assert.equal(menu.selectedIndex,1);
menu.multiple=true;
assert.equal(select_value('menu','紫'),false);
assert.equal(select_value('missing','紫'),false);
assert.equal(radio_value('missing','sizes','紫'),false);
assert.equal(radio_value('group','sizes','off'),false);
assert.equal(radio_value('group','other','紫'),false);
assert.equal(choice.checked,false);
assert.equal(radio_value('group','sizes','紫'),true);
assert.equal(choice.checked,true);
menu.multiple=false;
menu.matches=()=>true;
menu.selectedIndex=0;
assert.equal(select_value('menu','紫'),false);
assert.equal(menu.selectedIndex,0);
// The host also tolerates a missing document. Key policy runs in WASM.
delete globalThis.document;
assert.equal(host_root_data_get('view-mode','fallback'),'fallback');
assert.equal(host_root_data_set('view-mode','bad'),false);

const anchor = {tagName:'A',href:'https://example.org/old'};
globalThis.document = {getElementById:id=>({anchor,menu})[id]};
for (const url of ['javascript:alert(1)','http://example.org/','//example.org','https://user@example.org','bad']) {
    assert.equal(link_https('anchor',url),false);
    assert.equal(anchor.href,'https://example.org/old');
}
assert.equal(link_https('menu','https://example.org'),false);
assert.equal(link_https('missing','https://example.org'),false);
assert.equal(link_https('anchor','https://example.org/new'),true);
assert.equal(anchor.href,'https://example.org/new');
