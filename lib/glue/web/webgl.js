// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// WebGL2 host for version 1 brievc draw manifests. Never recycle wasm32 IDs.
const webglResources = new Map();
const webglCanvases = new WeakMap();
let webglNext = 1;
let webglMessage = '';

function webglCall(failure, action) {
    webglMessage = '';
    try { return action(); }
    catch (error) {
        webglMessage = String(error.message || error);
        return failure;
    }
}

function webglStore(resource) {
    if (webglNext > 0x7fffffff) throw Error('WebGL handle space exhausted');
    resource.id = webglNext++;
    webglResources.set(resource.id, resource);
    return resource.id;
}

function webglGet(id, kind) {
    const item = webglResources.get(id);
    if (item?.kind !== kind) throw Error('Invalid WebGL ' + kind + ' handle');
    const ctx = item.owner || item;
    if (ctx.lost || ctx.gl.isContextLost()) throw Error('WebGL context lost');
    return item;
}

function webglDispose(item) {
    webglResources.delete(item.id);
    if (item.kind === 'program') {
        const gl = item.owner.gl;
        if (gl.isContextLost()) return;
        if (gl.getParameter(gl.CURRENT_PROGRAM) === item.program) gl.useProgram(null);
        gl.deleteVertexArray(item.vao);
        for (const buffer of item.buffers.values()) gl.deleteBuffer(buffer);
        gl.deleteProgram(item.program);
    }
    if (item.kind === 'context') {
        webglForgetChildren(item);
        const canvas = item.gl.canvas;
        webglCanvases.delete(canvas);
        canvas.removeEventListener('webglcontextlost', item.onLost);
        canvas.removeEventListener('webglcontextrestored', item.onRestored);
    }
}

function webglForgetChildren(ctx) {
    for (const item of webglResources.values()) {
        if (item.owner === ctx) webglDispose(item);
    }
}

export const gl_log = () => webglMessage;
export const gl_ready = id => webglCall(false, () => !!webglGet(id, 'context'));
export const gl_release = id => webglCall(false, () => {
    const item = webglResources.get(id);
    if (!item) throw Error('Invalid WebGL handle');
    webglDispose(item);
    return true;
});

export const gl_open = name => webglCall(0, () => {
    const canvas = document.getElementById(name);
    if (!(canvas instanceof HTMLCanvasElement)) throw Error('Canvas unavailable');
    const existing = webglCanvases.get(canvas);
    if (existing) return webglGet(existing.id, 'context').id;
    const gl = canvas.getContext('webgl2');
    if (!gl || gl.isContextLost()) throw Error('WebGL2 unavailable');
    const ctx = { kind: 'context', gl, lost: false };
    ctx.onLost = event => {
        event.preventDefault();
        ctx.lost = true;
        webglForgetChildren(ctx);
    };
    ctx.onRestored = () => { ctx.lost = false; };
    webglStore(ctx);
    webglCanvases.set(canvas, ctx);
    canvas.addEventListener('webglcontextlost', ctx.onLost);
    canvas.addEventListener('webglcontextrestored', ctx.onRestored);
    return ctx.id;
});

export const gl_data = (id, count) => webglCall(0, () => {
    const owner = webglGet(id, 'context');
    if (!Number.isInteger(count) || count < 1 || count > 16777216) throw Error('Invalid Float32 count');
    return webglStore({ kind: 'data', owner, values: new Float32Array(count) });
});

export const gl_put = (id, index, value) => webglCall(false, () => {
    const { values } = webglGet(id, 'data');
    if (!Number.isInteger(index) || index < 0 || index >= values.length) throw Error('Invalid Float32 index');
    if (!Number.isFinite(Math.fround(value))) throw Error('Non-finite Float32');
    values[index] = value;
    return true;
});

function webglCheck(gl) {
    const code = gl.getError();
    if (code || gl.isContextLost()) throw Error('WebGL error ' + code);
}

function webglAttach(gl, program, stage, source, name) {
    const shader = gl.createShader(stage);
    if (!shader) throw Error('Cannot create shader');
    try {
        gl.shaderSource(shader, source);
        gl.compileShader(shader);
        if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS))
            throw Error(name + ': ' + gl.getShaderInfoLog(shader));
        gl.attachShader(program, shader);
    } finally { gl.deleteShader(shader); }
}

function webglLink(gl, vertex, fragment) {
    const program = gl.createProgram();
    if (!program) throw Error('Cannot create program');
    try {
        webglAttach(gl, program, gl.VERTEX_SHADER, vertex, 'vertex');
        webglAttach(gl, program, gl.FRAGMENT_SHADER, fragment, 'fragment');
        gl.linkProgram(program);
        if (!gl.getProgramParameter(program, gl.LINK_STATUS))
            throw Error('link: ' + gl.getProgramInfoLog(program));
        for (const shader of gl.getAttachedShaders(program)) gl.detachShader(program, shader);
        return program;
    } catch (error) {
        gl.deleteProgram(program);
        throw error;
    }
}

// Reflect active inputs. Drivers may optimize unused declarations away.
function webglInputs(gl, program, manifest, attribute, inputs) {
    const list = attribute ? manifest.attributes : manifest.uniforms;
    const total = gl.getProgramParameter(program, attribute ? gl.ACTIVE_ATTRIBUTES : gl.ACTIVE_UNIFORMS);
    const lookup = attribute ? 'getActiveAttrib' : 'getActiveUniform';
    const locate = attribute ? 'getAttribLocation' : 'getUniformLocation';
    for (let i = 0; i < total; i++) {
        const info = gl[lookup](program, i);
        const spec = list.find(entry => entry.name === info.name);
        const shape = webglValidateInput(gl, info, spec, inputs);
        const location = gl[locate](program, info.name);
        if (attribute) webglLayout(spec, shape, location);
        inputs.set(spec.path, { ...shape, location, attribute, divisor: spec.divisor });
    }
}

function webglValidateInput(gl, info, spec, inputs) {
    if (!spec || typeof spec.path !== 'string' || !spec.path || inputs.has(spec.path) || info.size !== 1)
        throw Error('Missing or duplicate input ' + info.name);
    const shape = webglShape(gl, spec.type);
    if (info.type !== shape.type) throw Error('Type mismatch for ' + spec.path);
    return shape;
}

function webglShape(gl, name) {
    if (name === 'float') return { rows: 1, columns: 1, type: gl.FLOAT };
    const vec = /^vec([234])$/.exec(name);
    if (vec) return { rows: +vec[1], columns: 1, type: gl['FLOAT_VEC' + vec[1]] };
    const mat = /^mat([234])x([234])$/.exec(name);
    if (!mat) throw Error('Unsupported input type');
    const suffix = mat[1] === mat[2] ? mat[1] : mat[1] + 'x' + mat[2];
    return { columns: +mat[1], rows: +mat[2], type: gl['FLOAT_MAT' + suffix], suffix };
}

function webglLayout(spec, shape, location) {
    if (spec.location !== location || spec.columns !== shape.columns || spec.components !== shape.rows ||
        spec.columnBytes !== 4 * shape.rows || spec.strideBytes !== spec.columnBytes * shape.columns ||
        ![0, 1].includes(spec.divisor)) throw Error('Attribute layout mismatch for ' + spec.path);
}

export const gl_program = (id, vertex, fragment, bindings) => webglCall(0, () => {
    const owner = webglGet(id, 'context');
    const { gl } = owner;
    const meta = JSON.parse(bindings);
    if (meta.version !== 1 || meta.target !== 'webgl2' || meta.topology !== 'triangles' ||
        !Array.isArray(meta.attributes) || !Array.isArray(meta.uniforms)) throw Error('Invalid WebGL2 bindings');
    const program = webglLink(gl, vertex, fragment);
    const vao = gl.createVertexArray();
    try {
        if (!vao) throw Error('Cannot allocate vertex array');
        const inputs = new Map();
        webglInputs(gl, program, meta, true, inputs);
        webglInputs(gl, program, meta, false, inputs);
        webglCheck(gl);
        return webglStore({ kind: 'program', owner, program, vao, inputs, buffers: new Map(), pending: null });
    } catch (error) {
        gl.deleteVertexArray(vao);
        gl.deleteProgram(program);
        throw error;
    }
});

function webglUpload(item, input, values) {
    const gl = item.owner.gl;
    const { columns, rows, location, divisor } = input;
    if (!item.buffers.has(location)) {
        const buffer = gl.createBuffer();
        if (!buffer) throw Error('Cannot create buffer');
        item.buffers.set(location, buffer);
    }
    gl.bindVertexArray(item.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, item.buffers.get(location));
    gl.bufferData(gl.ARRAY_BUFFER, values, gl.STATIC_DRAW);
    for (let i = 0; i < columns; i++) {
        gl.enableVertexAttribArray(location + i);
        gl.vertexAttribPointer(location + i, rows, gl.FLOAT, false, rows * columns * 4, i * rows * 4);
        gl.vertexAttribDivisor(location + i, divisor);
    }
}

function webglBinding(item, path, dataId) {
    const data = webglGet(dataId, 'data');
    if (data.owner !== item.owner) throw Error('Different WebGL contexts');
    const input = item.inputs.get(path);
    if (!input) throw Error('Unknown active input ' + path);
    const { values } = data;
    const count = values.length / (input.columns * input.rows);
    if (!Number.isInteger(count) || (!input.attribute && count !== 1)) throw Error('Wrong size for ' + path);
    return { input, values, count };
}

function webglUniform(gl, input, values) {
    if (input.suffix) gl['uniformMatrix' + input.suffix + 'fv'](input.location, false, values);
    else gl['uniform' + input.rows + 'fv'](input.location, values);
}

function webglImmediate(item) {
    if (item.pending) throw Error('Commit or discard pending uniforms first');
}

export const gl_bind = (id, path, dataId) => webglCall(false, () => {
    const item = webglGet(id, 'program');
    webglImmediate(item);
    const { input, values, count } = webglBinding(item, path, dataId);
    const gl = item.owner.gl;
    input.count = 0;
    if (input.attribute) webglUpload(item, input, values);
    else {
        gl.useProgram(item.program);
        webglUniform(gl, input, values);
    }
    webglCheck(gl);
    input.count = count;
    return true;
});

// A failed append must never leave a committable prefix. Only an upload
// failure is retryable, and its snapshots stay frozen until success or discard.
export const gl_stage = (id, path, dataId) => webglCall(false, () => {
    const item = webglGet(id, 'program');
    const group = item.pending ??= { writes: new Map(), state: 'open' };
    if (group.state !== 'open') throw Error('Pending uniforms are sealed');
    group.state = 'invalid';
    const { input, values } = webglBinding(item, path, dataId);
    if (input.attribute) throw Error('Expected a uniform for ' + path);
    if (group.writes.has(input)) throw Error('Duplicate uniform ' + path);
    group.writes.set(input, values.slice());
    group.state = 'open';
    return true;
});

export const gl_discard = id => webglCall(false, () => {
    webglGet(id, 'program').pending = null;
    return true;
});

export const gl_commit = id => webglCall(false, () => {
    const item = webglGet(id, 'program');
    const group = item.pending;
    if (!group) throw Error('No pending uniforms');
    if (group.state === 'invalid') throw Error('Discard invalid uniform group');
    const gl = item.owner.gl;
    group.state = 'retry';
    // The device can accept a prefix. Never let discard resurrect old counts.
    for (const input of group.writes.keys()) input.count = 0;
    try {
        gl.useProgram(item.program);
        for (const [input, values] of group.writes) webglUniform(gl, input, values);
        webglCheck(gl);
    } catch (error) {
        throw Error('Uniform group failed: ' + error.message);
    }
    for (const input of group.writes.keys()) input.count = 1;
    item.pending = null;
    return true;
});

export const gl_draw = (id, vertices, instances) => webglCall(false, () => {
    const item = webglGet(id, 'program');
    webglImmediate(item);
    if (vertices <= 0 || vertices % 3 || instances <= 0) throw Error('Invalid triangle counts');
    for (const [path, input] of item.inputs) {
        const needed = input.divisor ? instances : vertices;
        if (!input.count || (input.attribute && input.count < needed)) throw Error('Insufficient data for ' + path);
    }
    const gl = item.owner.gl;
    gl.useProgram(item.program);
    gl.bindVertexArray(item.vao);
    gl.viewport(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight);
    gl.drawArraysInstanced(gl.TRIANGLES, 0, vertices, instances);
    webglCheck(gl);
    return true;
});

export const gl_clear = (id, red, green, blue, alpha) => webglCall(false, () => {
    const { gl } = webglGet(id, 'context');
    gl.clearColor(red, green, blue, alpha);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    webglCheck(gl);
    return true;
});

export const gl_depth = (id, enabled) => webglCall(false, () => {
    const { gl } = webglGet(id, 'context');
    if (enabled && !gl.getParameter(gl.DEPTH_BITS)) throw Error('Depth buffer unavailable');
    if (enabled) gl.enable(gl.DEPTH_TEST);
    else gl.disable(gl.DEPTH_TEST);
    webglCheck(gl);
    return true;
});

export const gl_fit = (id, maxEdge) => webglCall(false, () => {
    const { gl } = webglGet(id, 'context');
    const canvas = gl.canvas;
    const w = canvas.clientWidth;
    const h = canvas.clientHeight;
    if (!w || !h || !Number.isInteger(maxEdge) || maxEdge < 1) throw Error('Invalid canvas extent');
    const limit = Math.min(maxEdge, gl.getParameter(gl.MAX_RENDERBUFFER_SIZE));
    const scale = Math.min(window.devicePixelRatio || 1, limit / Math.max(w, h));
    const width = Math.max(1, Math.round(w * scale));
    const height = Math.max(1, Math.round(h * scale));
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    webglCheck(gl);
    return true;
});

export const gl_aspect = id => webglCall(0, () => {
    const { gl } = webglGet(id, 'context');
    if (!gl.drawingBufferHeight) throw Error('Empty drawing buffer');
    return gl.drawingBufferWidth / gl.drawingBufferHeight;
});
