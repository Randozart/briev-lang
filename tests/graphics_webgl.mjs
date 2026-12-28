// WebGL2 acceptance harness. The only shader sources are brievc artifacts.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright');
const compiler = process.argv[2] || 'target/release/brievc';
const dir = mkdtempSync('target/graphics-browser-');

function compile(name, args, source) {
    const input = join(dir, name + '.abv');
    writeFileSync(input, source ?? readFileSync('examples/gpu/graphics/' + name + '.abv'));
    execFileSync(compiler, ['build', input, '--target', 'webgl2', '--out', dir, ...args.split(' ')]);
    const artifact = suffix => readFileSync(join(dir, name + suffix), 'utf8');
    return { name, vertex: artifact('.vert.glsl'), fragment: artifact('.frag.glsl'),
        meta: JSON.parse(artifact('.bindings.json')) };
}

// This runs in the browser. Bind the actual artifact layout, including matrices.
function exercise({ bundles, data }) {
    const gl = document.createElement('canvas').getContext('webgl2', { antialias: false });
    if (!gl) throw Error('WebGL2 unavailable');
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
    function render({ name, vertex, fragment, meta }) {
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
        const pixel = new Uint8Array(4);
        gl.readPixels(8, 8, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
        const error = gl.getError();
        if (error) throw Error(name + ': GL error ' + error);
        return [name, [...pixel]];
    }
    const pixels = Object.fromEntries(bundles.map(render));
    // A translation in the fourth column moves the whole triangle offscreen.
    // Uploading rows by mistake would instead perturb homogeneous w.
    data.model[12] = 3;
    pixels.translated = render(bundles[1])[1];
    const broken = link(bundles[0].vertex, bundles[1].fragment);
    if (gl.getProgramParameter(broken, gl.LINK_STATUS)) throw Error('mismatched programs linked');
    return pixels;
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
        args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
    const page = await browser.newPage();
    const pixels = await page.evaluate(exercise, { bundles, data: { ...data, offset: [3,0,0,0] } });
    assert.deepEqual(pixels.paint, [255,0,0,255]);
    assert.deepEqual(pixels.moved, [0,0,0,255]);
    assert.equal(pixels.translated[0], 0);
    assert.equal(pixels.dim[0], 64);
    assert.equal(pixels.surface[0], 128);
    assert.equal(pixels.lighting[0], 128);
    // RGB before quantisation is (0.3, 0.4 - 0.4/1.09, 0). A vec3 output has no alpha contract.
    const expected = [0.3, 0.4 - 0.4 / 1.09, 0];
    expected.forEach((v, i) => assert.ok(Math.abs(pixels.geometry[i] - v * 255) <= 1));
    // The host fixture calls the same .bv helper with cosine 0.5 and ambient 0.25.
    assert.equal(pixels.shared[0], 207);
    console.log('WebGL2 linked and drew seven generated pairs, rejected mismatched pair', pixels);
} finally {
    await browser?.close();
    rmSync(dir, { recursive: true, force: true });
}
