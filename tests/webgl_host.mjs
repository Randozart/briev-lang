// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// Exercise both the public WASM boundary and browser-only failure paths.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright');
const compiler = process.argv[2] || 'target/release/brievc';
const dir = mkdtempSync('target/host-browser-');
const read = file => readFileSync(file, 'utf8');
const build = (...args) => execFileSync(compiler, ['build', ...args], { stdio: 'pipe' });

function shaders(name, flags, root = 'examples/gpu/graphics/') {
    build(root + name + '.abv', '--target', 'webgl2', '--out', dir, ...flags.split(' '));
    return ['vert.glsl', 'frag.glsl', 'bindings.json'].map(ext => read(join(dir, name + '.' + ext)));
}

async function openFixture(page, name, [vertex, fragment, bindings]) {
    const source = read('tests/fixtures/webgl_' + name + '.rbv')
        .replace('"VERTEX_SOURCE"', JSON.stringify(vertex))
        .replace('"FRAGMENT_SOURCE"', JSON.stringify(fragment))
        .replace('"BINDINGS_JSON"', JSON.stringify(bindings));
    const input = join(dir, name + '.rbv');
    writeFileSync(input, source);
    build(input);
    await page.goto(pathToFileURL(join(dir, name + '.html')).href);
}

async function drawPage(page, shader) {
    await openFixture(page, 'draw', shader);
    return sample(page);
}

async function sample(page) {
    // Read within the button task before the browser discards the frame.
    await page.waitForFunction(() => {
        if (document.querySelector('span').textContent !== 'Idle') return false;
        document.querySelector('button').click();
        const gl = document.querySelector('canvas').getContext('webgl2');
        const pixel = new Uint8Array(4);
        gl.readPixels(16, 16, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        window.sample = [...pixel];
        return document.querySelector('span').textContent !== 'Idle';
    });
    return page.evaluate(() => [window.sample, document.querySelector('span').textContent]);
}

// Copy only the final HTML into an empty directory and forbid network access.
// Rebuild after changing only a transitive helper and compare rendered pixels.
async function importedDraw(browser) {
    const src = mkdtempSync(join(dir, 'source-'));
    const output = mkdtempSync(join(dir, 'offline-'));
    const input = join(src, 'draw.rbv');
    writeFileSync(input, read('tests/fixtures/webgl_import.rbv')
        .replace('../../examples/gpu/graphics/paint.abv', './paint.abv'));
    writeFileSync(join(src, 'paint.abv'), 'import { shade } from "./shade.bv";\n' +
        read('examples/gpu/graphics/paint.abv').replace('raster(clip, tint)', 'shade(raster(clip, tint))'));
    writeFileSync(join(src, 'shade.bv'), 'import { scale } from "./scale.bv";\n' +
        'import { Vector } from "std/types/tensor.bv";\n' +
        'defn shade(c: Vector<Float32, 4>) { term scale(c); };');
    const page = await browser.newPage({ offline: true });
    for (const [expression, red] of [['c', 64], ['c + c', 128]]) {
        writeFileSync(join(src, 'scale.bv'), 'import { Vector } from "std/types/tensor.bv";\n' +
            'defn scale(c: Vector<Float32, 4>) { term ' + expression + '; };');
        build(input, '--vertex', 'clip,tint');
        const html = join(output, red + '.html');
        writeFileSync(html, read(join(src, 'draw.html')));
        await page.goto(pathToFileURL(html).href);
        const [pixel, log] = await sample(page);
        assert.equal(log, '');
        assert.deepEqual(pixel.slice(1), [0, 0, 255]);
        const expected = red === 128 && process.argv[3] === 'hardware' ? [127, 128] : [red];
        assert.ok(expected.includes(pixel[0]), 'imported shader red channel ' + pixel[0]);
    }
    await page.close();
    console.log('Offline RBV draw and transitive shader rebuild passed');
}

async function exercise({ host, paint, lit, hardware }) {
    const api = await import(URL.createObjectURL(new Blob([host], { type: 'text/javascript' })));
    function check(ok, label) {
        if (!ok) throw Error(label + ': ' + api.gl_log());
    }
    const canvas = document.querySelector('canvas');
    const gl = canvas.getContext('webgl2');
    const ctx = api.gl_open('scene');
    check(ctx && api.gl_open('scene') === ctx && api.gl_ready(ctx), 'open');
    check(!api.gl_open('missing'), 'missing canvas');
    check(!api.gl_program(ctx, 'broken', paint[1], paint[2]) && api.gl_log().startsWith('vertex:'), 'compile');
    check(!api.gl_program(ctx, paint[0], lit[1], paint[2]) && api.gl_log().startsWith('link:'), 'link');
    const bad = JSON.parse(lit[2]);
    bad.attributes[2].columns = 1;
    check(!api.gl_program(ctx, lit[0], lit[1], JSON.stringify(bad)), 'layout');
    const prog = api.gl_program(ctx, ...lit);
    check(prog && !api.gl_draw(prog, 3, 1), 'unbound program');
    const second = document.body.appendChild(document.createElement('canvas'));
    second.id = 'other';
    const other = api.gl_open('other');
    const foreign = api.gl_data(other, 3);
    check(foreign && !api.gl_bind(prog, 'light', foreign), 'ownership');
    check(api.gl_release(other) && !api.gl_put(foreign, 0, 1), 'cascade');

    function bind(path, values, target = prog) {
        const id = api.gl_data(ctx, values.length);
        check(id && !api.gl_put(id, values.length, 1) && !api.gl_put(id, -1, 1), 'bounds');
        values.forEach((v, i) => check(api.gl_put(id, i, v), 'write'));
        check(api.gl_bind(target, path, id), path);
        check(api.gl_release(id) && !api.gl_release(id), 'double release');
    }
    const identity = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
    const moved = identity.slice();
    moved[12] = 3;
    bind('position', [-1,-1,0,1, 1,-1,0,1, 0,1,0,1]);
    bind('normal', [0,0,1, 0,0,1, 0,0,1]);
    bind('light', [0,0,0.5]);
    bind('projection', identity);
    bind('model', [...moved, ...identity]);
    check(!api.gl_draw(prog, 3, 3) && !api.gl_draw(prog, 6, 1), 'short streams');
    function red(instances) {
        check(api.gl_clear(ctx, 0, 0, 0, 1) && api.gl_draw(prog, 3, instances), 'draw');
        const pixel = new Uint8Array(4);
        gl.readPixels(16, 16, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        return pixel[0];
    }
    // Half intensity is 127.5 in RGBA8. Match graphics_webgl hardware rounding.
    const expected = hardware ? [127, 128] : [128];
    check(red(1) === 0 && expected.includes(red(2)), 'instance columns');
    // Both layers cover the centre. Disabling depth must change the result.
    const layers = api.gl_program(ctx, ...paint);
    function layer(z, r) {
        const xyz = [-1,-1,z,1, 1,-1,z,1, 0,1,z,1];
        const rgba = [r,0,0,1, r,0,0,1, r,0,0,1];
        bind('clip', xyz, layers);
        bind('tint', rgba, layers);
        check(api.gl_draw(layers, 3, 1), 'draw layer');
    }
    function overlap(depth, first, last) {
        check(api.gl_depth(ctx, depth) && api.gl_clear(ctx, 0, 0, 0, 1), 'clear layers');
        layer(first, 1);
        layer(last, 0);
        const pixel = new Uint8Array(4);
        gl.readPixels(16, 16, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        return pixel[0];
    }
    check(overlap(true, -0.8, 0.6) === 255, 'near layer');
    check(overlap(true, 0.8, 0.2) === 0, 'later near layer');
    check(overlap(true, 0.4, 0.6) === 255, 'fresh depth buffer');
    check(overlap(false, -0.8, 0.6) === 0, 'disabled depth');
    canvas.style.cssText = 'width:120px;height:60px';
    check(!api.gl_fit(ctx, 0) && api.gl_fit(ctx, 80), 'size limit');
    check(canvas.width === 80 && canvas.height === 40 && api.gl_aspect(ctx) === 2, 'landscape');
    canvas.style.cssText = 'width:60px;height:120px';
    check(api.gl_fit(ctx, 80) && api.gl_aspect(ctx) === 0.5, 'portrait');
    const lose = gl.getExtension('WEBGL_lose_context');
    check(lose, 'context loss extension');
    const event = name => new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(Error(name + ' timeout')), 5000);
        canvas.addEventListener(name, () => { clearTimeout(timer); resolve(); }, { once: true });
    });
    const lost = event('webglcontextlost');
    check(api.gl_stage(prog, 'light', api.gl_data(ctx, 3)), 'stage before loss');
    lose.loseContext();
    await lost;
    check(!api.gl_ready(ctx) && !api.gl_draw(prog, 3, 1), 'loss');
    const restored = event('webglcontextrestored');
    setTimeout(() => lose.restoreContext(), 50);
    await restored;
    check(api.gl_ready(ctx) && !api.gl_release(prog), 'stale program');
    check(!api.gl_commit(prog), 'stale group');
    const fresh = api.gl_program(ctx, ...paint);
    check(fresh && fresh !== prog && api.gl_release(fresh) && api.gl_release(ctx), 'rebuild');
}

async function groups({ host, shader }) {
    const api = await import(URL.createObjectURL(new Blob([host], { type: 'text/javascript' })));
    const canvas = document.querySelector('canvas');
    const gl = canvas.getContext('webgl2');
    const ctx = api.gl_open('scene');
    const program = api.gl_program(ctx, ...shader);
    function expect(ok, label) {
        if (!ok) throw Error(label + ': ' + api.gl_log());
    }
    function data(values) {
        const id = api.gl_data(ctx, values.length);
        values.forEach((v, i) => expect(api.gl_put(id, i, v), 'write'));
        return id;
    }
    const clip = data([-1,-1,0,1, 3,-1,0,1, -1,3,0,1]);
    const identity = data([1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]);
    expect(api.gl_bind(program, 'clip', clip), 'geometry');
    const stage = (key, id) => api.gl_stage(program, key, id);
    const commit = () => api.gl_commit(program);
    const discard = () => api.gl_discard(program);
    const draw = () => api.gl_draw(program, 3, 1);
    const clear = () => api.gl_clear(ctx, 0, 0, 0, 1);
    function prepare() {
        const temp = data([0.25, 0, 0, 1]);
        expect(stage('tint', temp) && stage('camera', identity), 'first two');
        expect(api.gl_put(temp, 0, 0.5) && stage('accent', temp), 'reuse');
        expect(api.gl_release(temp), 'snapshots survive release');
    }
    function red() {
        const pixel = new Uint8Array(4);
        gl.readPixels(16, 16, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        return pixel[0];
    }
    const other = document.body.appendChild(document.createElement('canvas'));
    other.id = 'foreign';
    const foreign = api.gl_open(other.id);
    const vector = data([1,0,0,0]);
    for (const [path, id] of [['clip',clip], ['unknown',vector], ['accent',identity],
                              ['accent',api.gl_data(foreign,4)], ['tint',vector]]) {
        expect(stage('tint', vector) && !stage(path, id), 'reject invalid group');
        expect(!commit() && discard() && !commit(), 'no partial prefix');
    }
    expect(stage('tint',vector) && commit() && !draw(), 'missing uniforms');
    const calls = [];
    let fault;
    for (const name of ['uniform4fv','uniformMatrix4fv','clear','drawArraysInstanced','getError']) {
        const original = gl[name];
        gl[name] = function(...args) {
            calls.push(name);
            if (calls.length === fault) {
                if (name.startsWith('uniform')) args[args.length-1] = new Float32Array(3);
                if (name === 'clear') args[0] = 1;
                if (name === 'drawArraysInstanced') args[2] = -1;
            }
            return original.apply(this, args);
        };
    }
    const upload = 'uniform4fv,uniformMatrix4fv,uniform4fv,getError';
    for (const slot of [1,2,3]) {
        expect(api.gl_clear(ctx,1,0,0,1), 'sentinel');
        calls.length = 0;
        prepare();
        expect(!draw() && !api.gl_bind(program,'camera',identity), 'no interleaving');
        fault = slot;
        expect(!(commit() && clear() && draw()), 'fault must stop submission');
        expect(api.gl_log().includes('Uniform group failed') && calls.join() === upload, 'one poll');
        expect(red() === 255 && !stage('accent',vector), 'no clear or mutation');
        fault = 0;
        calls.length = 0;
        expect(commit() && clear() && draw(), 'retry without restaging');
        expect(calls.join() === upload + ',clear,getError,drawArraysInstanced,getError', 'retry all');
        expect(red() === 191, 'snapshot colour');
    }
    for (const slot of [5,7]) {
        prepare();
        calls.length = 0;
        fault = slot;
        expect(!(commit() && clear() && draw()), 'clear or draw failure');
        expect(calls.length === slot + 1 && api.gl_log().includes('WebGL error'), 'stop at failure');
    }
    prepare();
    calls.length = 0;
    fault = 2;
    expect(!commit() && discard() && !draw(), 'discard cannot restore invalid bindings');
    fault = 0;
    prepare();
    expect(commit() && draw(), 'full rebind');
    prepare();
    expect(api.gl_release(program) && !commit() && !discard(), 'released program');
    expect(api.gl_release(ctx) && api.gl_release(foreign), 'cleanup');
}

let browser;
try {
    const paint = shaders('paint', '--entry paint --vertex clip,tint');
    const lit = shaders('lighting', '--entry shade --vertex position,normal --instance model --draw projection,light');
    const shader = shaders('group', '--entry shade --vertex clip --draw tint,camera,accent',
        'tests/fixtures/graphics/');
    browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE,
        args: process.argv[3] === 'hardware'
            ? ['--enable-gpu', '--use-angle=vulkan', '--enable-features=Vulkan', '--disable-vulkan-surface']
            : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
    await importedDraw(browser);
    const page = await browser.newPage();
    page.on('pageerror', error => console.error(error));
    const failure = await drawPage(page, ['invalid shader', paint[1], paint[2]]);
    assert.match(failure[1], /^vertex:/);
    assert.deepEqual(await drawPage(page, paint), [[64, 0, 0, 255], '']);
    await page.evaluate(exercise, { host: read('lib/glue/web/webgl.js'), paint, lit, hardware: process.argv[3] === 'hardware' });
    await openFixture(page, 'group', shader);
    await page.waitForFunction(() => document.querySelector('span').textContent === 'Idle');
    await page.click('button');
    await page.waitForFunction(() => document.querySelector('span').textContent === 'Committed');
    const renderer = await page.evaluate(() => {
        const gl = document.querySelector('canvas').getContext('webgl2');
        const ext = gl.getExtension('WEBGL_debug_renderer_info');
        return ext ? gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) : 'unavailable';
    });
    if (process.argv[3] === 'hardware') assert.doesNotMatch(renderer, /swiftshader|llvmpipe|software|lavapipe|unavailable/i);
    await page.evaluate(groups, { host: read('lib/glue/web/webgl.js'), shader });
    console.log('Checked uniform staging, retry, discard and failures passed', renderer);
    console.log('RBV draw, shader diagnostics, instancing, ownership, loss and restoration passed');
} finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
}
