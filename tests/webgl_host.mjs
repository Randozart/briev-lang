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

function shaders(name, flags) {
    build('examples/gpu/graphics/' + name + '.abv', '--target', 'webgl2', '--out', dir, ...flags.split(' '));
    return ['vert.glsl', 'frag.glsl', 'bindings.json'].map(ext => read(join(dir, name + '.' + ext)));
}

async function drawPage(page, [vertex, fragment, bindings]) {
    const source = read('tests/fixtures/webgl_draw.rbv')
        .replace('"VERTEX_SOURCE"', JSON.stringify(vertex))
        .replace('"FRAGMENT_SOURCE"', JSON.stringify(fragment))
        .replace('"BINDINGS_JSON"', JSON.stringify(bindings));
    const input = join(dir, 'draw.rbv');
    writeFileSync(input, source);
    build(input);
    await page.goto(pathToFileURL(join(dir, 'draw.html')).href);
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

async function exercise({ host, paint, lit }) {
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
    check(red(1) === 0 && red(2) === 128, 'instance columns');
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
    lose.loseContext();
    await lost;
    check(!api.gl_ready(ctx) && !api.gl_draw(prog, 3, 1), 'loss');
    const restored = event('webglcontextrestored');
    setTimeout(() => lose.restoreContext(), 50);
    await restored;
    check(api.gl_ready(ctx) && !api.gl_release(prog), 'stale program');
    const fresh = api.gl_program(ctx, ...paint);
    check(fresh && fresh !== prog && api.gl_release(fresh) && api.gl_release(ctx), 'rebuild');
}

let browser;
try {
    const paint = shaders('paint', '--entry paint --vertex clip,tint');
    const lit = shaders('lighting', '--entry shade --vertex position,normal --instance model --draw projection,light');
    browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE,
        args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
    const page = await browser.newPage();
    page.on('pageerror', error => console.error(error));
    const failure = await drawPage(page, ['invalid shader', paint[1], paint[2]]);
    assert.match(failure[1], /^vertex:/);
    assert.deepEqual(await drawPage(page, paint), [[64, 0, 0, 255], '']);
    await page.evaluate(exercise, { host: read('lib/glue/web/webgl.js'), paint, lit });
    console.log('RBV draw, shader diagnostics, instancing, ownership, loss and restoration passed');
} finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
}
