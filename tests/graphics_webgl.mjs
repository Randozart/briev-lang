// WebGL2 acceptance harness. The only shader sources are brievc artifacts.
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';
import { join } from 'node:path';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright');
const compiler = process.argv[2] || 'target/release/brievc';
const mode = process.argv[3] ?? 'draw';
assert.ok(['draw', 'software', 'hardware'].includes(mode), 'expected draw, software or hardware');
const dir = mkdtempSync('target/graphics-browser-');

function compile(name, args, source) {
    const input = join(dir, name + '.abv');
    writeFileSync(input, source ?? readFileSync('examples/gpu/graphics/' + name + '.abv'));
    execFileSync(compiler, ['build', input, '--target', 'webgl2', '--out', dir, ...args.split(' ')]);
    const artifact = suffix => readFileSync(join(dir, name + suffix), 'utf8');
    return { name, vertex: artifact('.vert.glsl'), fragment: artifact('.frag.glsl'),
        meta: JSON.parse(artifact('.bindings.json')) };
}

// Both host programs return the first failed case number, or zero.
async function checkHosts(browser) {
    for (const file of ['spatial.bv', 'native.bv', 'browser.rbv']) {
        writeFileSync(join(dir, file), readFileSync(join('examples/geometry', file)));
    }
    for (const file of ['native.bv', 'browser.rbv']) {
        execFileSync(compiler, ['build', join(dir, file), '--out', dir]);
    }
    execFileSync(join(dir, 'native'));
    const page = await browser.newPage({ offline: true });
    await page.goto(pathToFileURL(join(dir, 'browser.html')).href);
    await page.waitForFunction(() => {
        const value = document.querySelector('output')?.textContent;
        return value && value !== '-1';
    });
    assert.equal(await page.locator('output').textContent(), '0', 'WASM spatial check');
    await page.close();
    console.log('Native and WASM spatial checks passed');
}

// Keep the native and WebGL answers independently checkable. A flipped
// predicate must fail the same comparison that accepts the real output.
function checkDecisions(samples, browser, renderer) {
    const source = join(dir, 'decision.bv');
    writeFileSync(source, readFileSync('tests/fixtures/graphics/decision.bv'));
    execFileSync(compiler, ['build', source, '--out', dir]);
    const native = execFileSync(join(dir, 'decision'), { encoding: 'utf8' }).trim().split(/\s+/).map(Number);
    assert.deepEqual(native, [0,0, 1,1, 0,1, 1,0]);
    const compare = pair => assert.deepEqual(pair, native.map(x => 255 * x));
    assert.equal(samples.length, 5);
    compare(samples.slice(0, 4).flatMap(s => s.red));
    assert.deepEqual(samples[4].red, [255, 0]);
    assert.throws(() => compare([...samples.slice(0, 2), samples[4], samples[3]].flatMap(s => s.red)),
        assert.AssertionError);
    const elapsed = samples.map(s => s.ms);
    assert.ok(elapsed.every(t => Number.isFinite(t) && t >= 0) && elapsed.some(t => t > 0));
    const hash = file => createHash('sha256').update(readFileSync(file)).digest('hex');
    console.log('Decision reference', JSON.stringify({
        browser: browser.version(), renderer, mode, compiler: hash(compiler),
        native: hash(source), shader: hash(join(dir, 'decision.abv')), choices: hash(join(dir, 'choices.abv')),
        edges: hash(join(dir, 'edges.abv')), fragment: hash(join(dir, 'edges.frag.glsl')), samples,
    }));
}

// This runs in the browser. Bind the actual artifact layout, including matrices.
function exercise({ bundles, edges, data, mode }) {
    const gl = document.createElement('canvas').getContext('webgl2', { antialias: false });
    if (!gl) throw Error('WebGL2 unavailable');
    const info = gl.getExtension('WEBGL_debug_renderer_info');
    const renderer = info && gl.getParameter(info.UNMASKED_RENDERER_WEBGL);
    if (mode === 'software' && !/swiftshader/i.test(renderer)) throw Error('Expected SwiftShader');
    if (mode === 'hardware' && (!renderer || /swiftshader|llvmpipe|software|lavapipe/i.test(renderer)
        || !/NVIDIA|AMD|Radeon|Intel|Adreno|Mali|Apple GPU/i.test(renderer))) {
        throw Error('Hardware renderer unconfirmed: ' + renderer);
    }
    function shader(stage, source) {
        const handle = gl.createShader(stage);
        gl.shaderSource(handle, source);
        gl.compileShader(handle);
        if (!gl.getShaderParameter(handle, gl.COMPILE_STATUS)) throw Error(gl.getShaderInfoLog(handle));
        return handle;
    }
    function link(vertex, fragment) {
        const program = gl.createProgram();
        gl.attachShader(program, shader(gl.VERTEX_SHADER, vertex));
        gl.attachShader(program, shader(gl.FRAGMENT_SHADER, fragment));
        gl.linkProgram(program);
        return program;
    }
    function attribute(a) {
        const buffer = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data[a.path]), gl.STATIC_DRAW);
        for (let col = 0; col < a.columns; col++) {
            const loc = a.location + col;
            gl.enableVertexAttribArray(loc);
            gl.vertexAttribPointer(loc, a.components, gl.FLOAT, false, a.strideBytes, col * a.columnBytes);
            gl.vertexAttribDivisor(loc, a.divisor);
        }
    }
    function render({ name, vertex, fragment, meta }, floating = false) {
        const program = link(vertex, fragment);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw Error(name + ': ' + gl.getProgramInfoLog(program));
        gl.useProgram(program);
        gl.bindVertexArray(gl.createVertexArray());
        meta.attributes.forEach(attribute);
        for (const u of meta.uniforms) {
            const loc = gl.getUniformLocation(program, u.name);
            if (loc === null) throw Error('missing uniform ' + u.path);
            if (u.type === 'mat4x4') gl.uniformMatrix4fv(loc, false, data[u.path]);
            else if (u.type === 'vec4') gl.uniform4fv(loc, data[u.path]);
            else if (u.type === 'float') gl.uniform1f(loc, data[u.path]);
            else if (u.type === 'vec3') gl.uniform3fv(loc, data[u.path]);
            else throw Error('Unsupported uniform ' + u.type);
        }
        gl.viewport(0, 0, 16, 16);
        gl.clearColor(0, 0, 0, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 1);
        const pixel = floating ? new Float32Array(4) : new Uint8Array(4);
        gl.readPixels(8, 8, 1, 1, gl.RGBA, floating ? gl.FLOAT : gl.UNSIGNED_BYTE, pixel);
        const error = gl.getError();
        if (error) throw Error(name + ': GL error ' + error);
        return [name, [...pixel]];
    }
    // Signed x is linear across the triangle. With w=1 and a 16-wide
    // viewport, columns 7 and 8 give -1 and +1 at their sample centres.
    const controls = bundles.filter(b => ['decision', 'choices'].includes(b.name));
    data.axis = [-16,1,0, 16,1,0, 0,1,0];
    function readDecision(decision) {
        const samples = [];
        for (const weights of [[0,-1,0], [0,1,0], [1,0,0], [-1,0,0], [-1,0,0]]) {
            data.weights = weights;
            const start = performance.now();
            render(decision);
            const pair = new Uint8Array(8);
            gl.readPixels(7, 8, 2, 1, gl.RGBA, gl.UNSIGNED_BYTE, pair);
            if (gl.getError()) throw Error('decision readback failed');
            // Includes linking and synchronous readback. No GPU speed claim.
            samples.push({ weights, red: [pair[0], pair[4]], ms: performance.now() - start });
        }
        return samples;
    }
    const [samples, branches] = controls.map(readDecision);
    const pixels = Object.fromEntries(bundles.filter(b => !controls.includes(b)).map(bundle => render(bundle)));
    // A translation in the fourth column moves the whole triangle offscreen.
    // Uploading rows by mistake would instead perturb homogeneous w.
    data.model[12] = 3;
    pixels.translated = render(bundles[1])[1];
    const broken = link(bundles[0].vertex, bundles[1].fragment);
    if (gl.getProgramParameter(broken, gl.LINK_STATUS)) throw Error('mismatched programs linked');
    if (mode === 'draw') return { pixels, renderer, samples, branches };
    if (!gl.getExtension('EXT_color_buffer_float')) throw Error('Float readback unavailable');
    gl.bindFramebuffer(gl.FRAMEBUFFER, gl.createFramebuffer());
    const buffer = gl.createRenderbuffer();
    gl.bindRenderbuffer(gl.RENDERBUFFER, buffer);
    gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA32F, 16, 16);
    gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, buffer);
    if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
        throw Error('Incomplete float framebuffer');
    }
    data.model[12] = 0;
    const shared = bundles.find(bundle => bundle.name === 'shared');
    const constantNormal = data.normal;
    function sample(light, normals = constantNormal) {
        data.light = light;
        data.normal = normals;
        return render(shared, true)[1][0];
    }
    const values = {
        lighting: render(bundles[1], true)[1][0],
        surface: render(bundles[2], true)[1][0],
        half: sample([0,0,0.5]), back: sample([0,0,-1]),
        side: sample([1,0,0]), front: sample([0,0,1]),
        oblique: sample([0,1,0], [3,4,0, 3,4,0, 3,4,0]),
        // At (8.5,8.5) the top contributes 17/32 and the base 15/32.
        transfer: sample([0,1,0], [17,0,0, 17,0,0, 0,15,0]),
    };
    // Upload exact Float32 bits, including -0, without a JSON round trip.
    function frame(bundle, bits, offset, scale = 2) {
        data.coordinate = [-16, 16, 0].map(x => scale * (x + offset));
        data.probe = new Float32Array(new Uint32Array([bits]).buffer)[0];
        render(bundle, true);
        const image = new Float32Array(16 * 16 * 4);
        gl.readPixels(0, 0, 16, 16, gl.RGBA, gl.FLOAT, image);
        if (gl.getError()) throw Error('Float frame readback failed');
        return [...image.filter((_, i) => i % 4 === 0)];
    }
    const frames = edges.probes.map(bits => [0, 1].map(offset => {
        const red = frame(edges.reference, bits, offset);
        const candidate = frame(edges.candidate, bits, offset);
        if (red.some((v, i) => v !== candidate[i])) throw Error('Edge replay differs at ' + bits);
        return red;
    }));
    for (const offset of [0, 1]) {
        const reference = frame(edges.full, 0, offset);
        const folded = frame(edges.folded, 0, offset);
        const original = frame(edges.original, 0, offset, 1 / 16);
        const reused = frame(edges.reused, 0, offset, 1 / 16);
        for (const [i, actual] of folded.entries()) {
            const row = Math.floor(i / 16);
            const col = i % 16;
            const x = 2 * (2 * col - 15 + offset);
            const covered = Math.abs(col - 7.5) < 8 - (row + 0.5) / 2;
            const u = x / 32;
            const value = covered ? u * u / 4 + Math.abs(u) / 2 : 0;
            if (reused[i] !== original[i] || Math.abs(reused[i] - value) > 2e-6) {
                throw Error(JSON.stringify({i, offset, reused: reused[i], original: original[i], value}));
            }
            const expected = covered ? (x > 0 ? x + 0.25 : x / 2) : 0;
            if (actual !== reference[i] || Math.abs(actual - expected) > 2e-6) throw Error(JSON.stringify({i, offset, actual, reference: reference[i], expected}));
        }
    }
    const mutant = frame(edges.mutant, 0x80000000, 0);
    return { pixels, renderer, values, samples, branches, frames, mutant };
}

// Each expected band is independent of the generated predicate sequence.
const bands = new Map([
    [0xbf800000, 0.125], [0x80000000, 0.25], [0, 0.25],
    [0x3f7fffff, 0.375], [0x3f800000, 0.5], [0x3f800001, 0.625],
]);

function edgePrograms() {
    const source = readFileSync('tests/fixtures/graphics/edges.abv', 'utf8');
    const args = '--entry shade --vertex clip,coordinate --draw probe';
    const fold = readFileSync('tests/fixtures/graphics/fold.abv', 'utf8');
    const bindings = '--entry shade --vertex clip,coordinate';
    const reuse = readFileSync('tests/fixtures/graphics/reuse.abv', 'utf8');
    const original = compile('original', bindings + ' --graphics-opt off', reuse);
    const reused = compile('reused', bindings + ' --graphics-opt on', reuse);
    assert.equal(original.fragment.split(' * ').length - 1, 8);
    assert.equal(reused.fragment.split(' * ').length - 1, 4);
    const full = compile('full', bindings + ' --graphics-opt off', fold);
    const folded = compile('folded', bindings + ' --graphics-opt on', fold);
    assert.ok(full.fragment.includes(' * ') && !folded.fragment.includes(' * '));
    assert.equal(folded.fragment.match(/if \(/g)?.length, 1);
    console.log('Fold branches', full.fragment.match(/if \(/g).length, '->', 1);
    return {
        full, folded, original, reused,
        probes: [...bands.keys()],
        reference: compile('edges', args + ' --graphics-opt off', source),
        candidate: compile('candidate', args + ' --graphics-opt on', source),
        mutant: compile('inclusive', args, source.replace('probe < 0.0', 'probe <= 0.0')),
    };
}

function checkFrame(red, band, offset) {
    assert.equal(red.length, 256);
    for (const [i, actual] of red.entries()) {
        const col = i % 16;
        const row = Math.floor(i / 16);
        // Triangle sides in pixel coordinates are x=y/2 and x=16-y/2.
        const inside = Math.abs(col - 7.5) < 8 - (row + 0.5) / 2;
        const x = 2 * col - 15 + offset;
        const shade = x > 0 ? band + x / 64 : 0.5 / (1 - x);
        const expected = inside ? shade : 0;
        assert.ok(Math.abs(actual - expected) <= 2e-6,
            'pixel ' + col + ',' + row + ' expected ' + expected + ', got ' + actual);
    }
}

function checkEdges(frames, mutant) {
    assert.equal(frames.length, bands.size);
    for (const [i, band] of [...bands.values()].entries()) {
        assert.equal(frames[i].length, 2);
        frames[i].forEach((red, offset) => checkFrame(red, band, offset));
    }
    checkFrame(mutant, 0.125, 0);
    assert.throws(() => checkFrame(mutant, 0.25, 0), assert.AssertionError);
    console.log('Float edge reference passed, 12 frames, 3072 red samples, inclusive mutation rejected');
}

const position = [-1,-1,0,1, 1,-1,0,1, 0,1,0,1];
const normal = [0,0,1, 0,0,1, 0,0,1];
const tint = [1,0,0,1, 1,0,0,1, 1,0,0,1];
const data = { clip: position, position, normal, tint, 's.normal': normal, 's.material.tint': tint,
    a: [0.3,0.4,0, 0.3,0.4,0, 0.3,0.4,0], b: [0,1,0],
    light: [0,0,0.5], projection: [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1],
    model: [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1] };

let browser;
try {
    const paint = readFileSync('examples/gpu/graphics/paint.abv', 'utf8');
    const args = '--entry paint --vertex clip,tint';
    const geometry = name => readFileSync('examples/geometry/' + name);
    writeFileSync(join(dir, 'lighting.bv'), geometry('lighting.bv'));
    const bundles = [
        compile('paint', args),
        compile('lighting', '--entry shade --vertex position,normal --instance model --draw projection,light'),
        compile('surface', '--entry shade --vertex clip,s --draw light'),
        compile('geometry', '--entry surface --vertex clip,a --draw b',
            readFileSync('examples/geometry/surface.abv', 'utf8')),
        compile('shared', '--entry shade --vertex clip,normal --draw light', geometry('shared.abv')),
        compile('dim', args, paint.replace('tint);', 'tint) * 0.25;')),
        compile('moved', args + ' --draw offset', paint.replace('defn paint(', 'defn paint(offset: Vector<Float32, 4>, ').replace('raster(clip,', 'raster(clip + offset,')),
        compile('decision', '--entry shade --vertex clip,axis --draw weights',
            readFileSync('tests/fixtures/graphics/decision.abv')),
        compile('choices', '--entry shade --vertex clip,axis --draw weights',
            readFileSync('tests/fixtures/graphics/choices.abv')),
    ];
    browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE,
        args: mode === 'hardware'
            ? ['--enable-gpu', '--use-angle=vulkan', '--enable-features=Vulkan', '--disable-vulkan-surface']
            : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
    const page = await browser.newPage();
    const { pixels, renderer, values, samples, branches, frames, mutant } = await page.evaluate(exercise, {
        bundles, mode, edges: mode === 'draw' ? null : edgePrograms(), data: { ...data, offset: [3,0,0,0] },
    });
    assert.deepEqual(branches.map(s => s.red), samples.map(s => s.red), 'structured choice disagrees with control');
    if (mode !== 'draw') checkDecisions(samples, browser, renderer);
    else assert.deepEqual(samples.map(s => s.red), [[0,0], [255,255], [0,255], [255,0], [255,0]]);
    assert.deepEqual(pixels.paint, [255,0,0,255]);
    assert.deepEqual(pixels.moved, [0,0,0,255]);
    assert.equal(pixels.translated[0], 0);
    assert.equal(pixels.dim[0], 64);
    for (const name of ['surface', 'lighting']) {
        // 0.5 maps to 127.5. Verify the unquantised value independently below.
        if (mode === 'hardware') assert.ok([127, 128].includes(pixels[name][0]), name);
        else assert.equal(pixels[name][0], 128);
    }
    // RGB before quantisation is (0.3, 0.4 - 0.4/1.09, 0). A vec3 output has no alpha contract.
    const expected = [0.3, 0.4 - 0.4 / 1.09, 0];
    expected.forEach((v, i) => assert.ok(Math.abs(pixels.geometry[i] - v * 255) <= 1));
    // The host fixture calls the same .bv helper with cosine 0.5 and ambient 0.25.
    assert.equal(pixels.shared[0], 207);
    if (mode !== 'draw') {
        checkEdges(frames, mutant);
        console.log('Expression reuse passed, 512 red samples, 8 -> 4 multiplications');
        console.log(renderer, values);
        await checkHosts(browser);
        const expectedLight = {
            lighting: 0.5, surface: 0.5, half: 0.8125, back: 0.25, side: 0.625, front: 1,
            oblique: 0.925, transfer: 0.625 + 0.375 / Math.sqrt(2),
        };
        for (const [name, reference] of Object.entries(expectedLight)) {
            assert.ok(Math.abs(values[name] - reference) <= 2e-6,
                name + ' expected ' + reference + ', got ' + values[name]);
        }
    }
    console.log('WebGL2 linked and drew nine base pairs, rejected mismatched pair', pixels);
} finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
}
