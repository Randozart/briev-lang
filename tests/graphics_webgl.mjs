// WebGL2 acceptance harness. The only shader sources are brievc artifacts.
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

// This runs in the browser. Bind the actual artifact layout, including matrices.
function exercise({ bundles, data, mode }) {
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
            else gl.uniform3fv(loc, data[u.path]);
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
    const pixels = Object.fromEntries(bundles.map(bundle => render(bundle)));
    // A translation in the fourth column moves the whole triangle offscreen.
    // Uploading rows by mistake would instead perturb homogeneous w.
    data.model[12] = 3;
    pixels.translated = render(bundles[1])[1];
    const broken = link(bundles[0].vertex, bundles[1].fragment);
    if (gl.getProgramParameter(broken, gl.LINK_STATUS)) throw Error('mismatched programs linked');
    if (mode === 'draw') return { pixels };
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
    return { pixels, renderer, values };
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
    ];
    browser = await chromium.launch({ executablePath: process.env.PLAYWRIGHT_EXECUTABLE,
        args: mode === 'hardware'
            ? ['--enable-gpu', '--use-angle=vulkan', '--enable-features=Vulkan', '--disable-vulkan-surface']
            : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
    const page = await browser.newPage();
    const { pixels, renderer, values } = await page.evaluate(exercise, {
        bundles, mode, data: { ...data, offset: [3,0,0,0] },
    });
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
    console.log('WebGL2 linked and drew seven generated pairs, rejected mismatched pair', pixels);
} finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
}
