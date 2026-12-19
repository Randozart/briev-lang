import test from "node:test";
import assert from "node:assert/strict";

import { handleRunMessage } from "../worker-core.js";
import {
  DEFAULT_LIMITS,
  PROTOCOL,
  STATUS,
  createRunMessage,
} from "../protocol.js";

class FakeMemory {
  constructor(byteLength = 1024) {
    this.buffer = new ArrayBuffer(byteLength);
  }
}

function fakeResponse({ ok = true, status = 200, statusText = "OK", bytes = new Uint8Array([0, 97, 115, 109]) } = {}) {
  return {
    ok,
    status,
    statusText,
    async arrayBuffer() {
      return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
    },
  };
}

function makeWebAssembly({
  imports = [],
  initialMemoryBytes = 1024,
  compileError = null,
  instantiateError = null,
  omitMemory = false,
  instantiateCalls = [],
} = {}) {
  class FakeModule {}
  return {
    Module: {
      imports(module) {
        return module.imports ?? [];
      },
    },
    Memory: FakeMemory,
    async compile(bytes) {
      if (compileError) throw compileError;
      const module = new FakeModule();
      module.bytes = bytes;
      module.imports = imports;
      return module;
    },
    compileStreaming: undefined,
    async instantiate(module, importObject) {
      instantiateCalls.push({ module, importObject });
      if (instantiateError) throw instantiateError;
      if (Object.keys(importObject).length !== 0) {
        throw new Error("unexpected imports");
      }
      const exports = {};
      if (!omitMemory) exports.memory = new FakeMemory(initialMemoryBytes);
      return { instance: { exports } };
    },
  };
}

function makeRequest(overrides = {}) {
  return createRunMessage({
    requestId: "embed-one-run-1",
    source: "println!(\"Hello World\");",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, wallTimeMs: 200 },
    kernelUrl: "https://docs.example/playground/kernel.wasm",
    ...overrides,
  });
}

function makeDeps(overrides = {}) {
  const fetches = [];
  const resolutions = [];
  const executions = [];
  const instantiateCalls = [];
  const webAssembly = makeWebAssembly({ instantiateCalls });
  const deps = {
    fetch: async (url, options) => {
      fetches.push({ url, options });
      return fakeResponse();
    },
    WebAssembly: webAssembly,
    executeKernel: async (instance, request) => {
      executions.push({ instance, request });
      return { status: STATUS.COMPLETED, stdout: "Hello World\n", diagnostics: [] };
    },
    defaultKernelUrl: "https://docs.example/playground/briev_playground_kernel.wasm",
    resolveKernelUrl: (value) => {
      resolutions.push(value);
      return value;
    },
    ...overrides,
  };
  return { deps, fetches, resolutions, executions, instantiateCalls, webAssembly };
}

test("valid request loads a zero-import module, executes once, and returns protocol result", async () => {
  const { deps, fetches, resolutions, executions, instantiateCalls } = makeDeps();
  const response = await handleRunMessage(makeRequest(), deps);

  assert.equal(response.protocol, PROTOCOL);
  assert.equal(response.type, "result");
  assert.equal(response.requestId, "embed-one-run-1");
  assert.equal(response.result.status, STATUS.COMPLETED);
  assert.equal(response.result.stdout, "Hello World\n");
  assert.equal(resolutions[0], "https://docs.example/playground/kernel.wasm");
  assert.equal(fetches.length, 1);
  assert.equal(fetches[0].url, "https://docs.example/playground/kernel.wasm");
  assert.equal(fetches[0].options.mode, "same-origin");
  assert.equal(fetches[0].options.credentials, "same-origin");
  assert.equal(fetches[0].options.redirect, "error");
  assert.equal(instantiateCalls.length, 1);
  assert.deepEqual(instantiateCalls[0].importObject, {});
  assert.equal(executions.length, 1);
  assert.equal(executions[0].request.source, "println!(\"Hello World\");");
  assert.equal(executions[0].request.format, "bv");
  assert.equal(executions[0].request.limits.wallTimeMs, 200);
});

test("default kernel URL is used when the request does not override it", async () => {
  const { deps, fetches, resolutions } = makeDeps();
  const message = makeRequest();
  delete message.kernelUrl;
  await handleRunMessage(message, deps);
  assert.equal(resolutions[0], deps.defaultKernelUrl);
  assert.equal(fetches[0].url, deps.defaultKernelUrl);
});

test("fetch, compile, and instantiate failures return visible load_failed results", async () => {
  const notFound = makeDeps({
    fetch: async () => fakeResponse({ ok: false, status: 404, statusText: "Not Found" }),
  });
  const first = await handleRunMessage(makeRequest(), notFound.deps);
  assert.equal(first.result.status, STATUS.LOAD_FAILED);
  assert.match(first.result.diagnostics[0].message, /HTTP 404/);

  const compileFailure = makeDeps();
  compileFailure.webAssembly.compile = async () => {
    throw new Error("bad wasm bytes");
  };
  const second = await handleRunMessage(makeRequest(), compileFailure.deps);
  assert.equal(second.result.status, STATUS.LOAD_FAILED);
  assert.match(second.result.diagnostics[0].message, /bad wasm bytes/);

  const instantiateFailure = makeDeps();
  instantiateFailure.webAssembly.instantiate = async () => {
    throw new Error("instantiate exploded");
  };
  const third = await handleRunMessage(makeRequest(), instantiateFailure.deps);
  assert.equal(third.result.status, STATUS.LOAD_FAILED);
  assert.match(third.result.diagnostics[0].message, /instantiate exploded/);
});

test("nonzero WASM imports are refused before instantiation", async () => {
  const instantiateCalls = [];
  const webAssembly = makeWebAssembly({
    imports: [{ module: "env", name: "host", kind: "function" }],
    instantiateCalls,
  });
  const { deps, executions } = makeDeps({ WebAssembly: webAssembly });
  const response = await handleRunMessage(makeRequest(), deps);
  assert.equal(response.result.status, STATUS.LOAD_FAILED);
  assert.match(response.result.diagnostics[0].message, /zero host imports/);
  assert.equal(instantiateCalls.length, 0);
  assert.equal(executions.length, 0);
});

test("missing memory export and oversized initial memory are rejected", async () => {
  const noMemory = makeDeps();
  noMemory.webAssembly.instantiate = async () => ({ instance: { exports: {} } });
  const first = await handleRunMessage(makeRequest(), noMemory.deps);
  assert.equal(first.result.status, STATUS.LOAD_FAILED);
  assert.match(first.result.diagnostics[0].message, /memory/);

  const oversized = makeDeps({
    WebAssembly: makeWebAssembly({ initialMemoryBytes: 2048 }),
  });
  const message = makeRequest({
    limits: { ...DEFAULT_LIMITS, maxMemoryBytes: 1024 },
  });
  const second = await handleRunMessage(message, oversized.deps);
  assert.equal(second.result.status, STATUS.MEMORY_LIMIT);
  assert.match(second.result.diagnostics[0].message, /above the 1024 byte limit/);
});

test("kernel traps map to runtime_error or memory_limit with visible details", async () => {
  const generic = makeDeps({
    executeKernel: async () => {
      throw new Error("unreachable executed");
    },
  });
  const first = await handleRunMessage(makeRequest(), generic.deps);
  assert.equal(first.result.status, STATUS.RUNTIME_ERROR);
  assert.match(first.result.diagnostics[0].message, /unreachable executed/);

  const memory = makeDeps({
    executeKernel: async () => {
      throw new Error("memory limit exceeded during grow");
    },
  });
  const second = await handleRunMessage(makeRequest(), memory.deps);
  assert.equal(second.result.status, STATUS.MEMORY_LIMIT);
  assert.match(second.result.diagnostics[0].message, /memory limit/);
});

test("memory growth past the configured limit is reported as memory_limit", async () => {
  const growth = makeDeps({
    WebAssembly: makeWebAssembly({ initialMemoryBytes: 512 }),
    executeKernel: async (instance) => {
      instance.exports.memory.buffer = new ArrayBuffer(2048);
      return { status: STATUS.COMPLETED, stdout: "ok", diagnostics: [] };
    },
  });
  const message = makeRequest({
    limits: { ...DEFAULT_LIMITS, maxMemoryBytes: 1024 },
  });
  const response = await handleRunMessage(message, growth.deps);
  assert.equal(response.result.status, STATUS.MEMORY_LIMIT);
  assert.match(response.result.diagnostics.at(-1).message, /beyond the configured limit/);
});

test("fuel, output-truncation, denial, and invalid-UTF-8 statuses survive normalization", async () => {
  for (const status of [STATUS.FUEL_EXHAUSTED, STATUS.OUTPUT_TRUNCATED, STATUS.DENIED]) {
    const harness = makeDeps({
      executeKernel: async () => ({ status, stdout: "partial", diagnostics: [] }),
    });
    const response = await handleRunMessage(makeRequest(), harness.deps);
    assert.equal(response.result.status, status);
    assert.equal(response.result.stdout, "partial");
  }

  const invalidUtf8 = makeDeps({
    executeKernel: async () => ({
      status: STATUS.COMPLETED,
      stdout: "\ud800",
      diagnostics: [],
    }),
  });
  const response = await handleRunMessage(makeRequest(), invalidUtf8.deps);
  assert.equal(response.result.status, STATUS.INVALID_UTF8);
  assert.equal(response.result.stdout, "\ufffd");
  assert.ok(response.result.notice);
});

test("invalid requests never fetch or instantiate and preserve a usable requestId", async () => {
  const { deps, fetches } = makeDeps();
  const malformed = {
    protocol: PROTOCOL,
    type: "run",
    requestId: "embed-one-run-9",
    request: {
      source: "println!(\"x\");",
      format: "not-a-format",
      limits: DEFAULT_LIMITS,
    },
  };
  const response = await handleRunMessage(malformed, deps);
  assert.equal(response.requestId, "embed-one-run-9");
  assert.equal(response.result.status, STATUS.INVALID_REQUEST);
  assert.match(response.result.diagnostics[0].message, /format/);
  assert.equal(fetches.length, 0);

  const noRequestId = await handleRunMessage({ type: "nonsense" }, deps);
  assert.equal(noRequestId.requestId, "invalid");
  assert.equal(noRequestId.result.status, STATUS.INVALID_REQUEST);
});

test("kernel URL resolution failures become load_failed", async () => {
  const { deps, fetches } = makeDeps({
    resolveKernelUrl: () => {
      throw new Error("Kernel URL must be same-origin.");
    },
  });
  const response = await handleRunMessage(makeRequest(), deps);
  assert.equal(response.result.status, STATUS.LOAD_FAILED);
  assert.match(response.result.diagnostics[0].message, /same-origin/);
  assert.equal(fetches.length, 0);
});

test("worker enforces the output byte cap and truncates only at UTF-8 boundaries", async () => {
  const { deps } = makeDeps({
    executeKernel: async () => ({ status: STATUS.COMPLETED, stdout: "abcdef", diagnostics: [] }),
  });
  const ascii = await handleRunMessage(
    makeRequest({ limits: { ...DEFAULT_LIMITS, maxOutputBytes: 4 } }),
    deps,
  );
  assert.equal(ascii.result.status, STATUS.OUTPUT_TRUNCATED);
  assert.equal(ascii.result.stdout, "abcd");
  assert.match(ascii.result.notice, /truncated/);

  const multibyte = makeDeps({
    executeKernel: async () => ({ status: STATUS.COMPLETED, stdout: "ééé", diagnostics: [] }),
  });
  const utf8 = await handleRunMessage(
    makeRequest({ limits: { ...DEFAULT_LIMITS, maxOutputBytes: 5 } }),
    multibyte.deps,
  );
  assert.equal(utf8.result.status, STATUS.OUTPUT_TRUNCATED);
  assert.equal(utf8.result.stdout, "éé");
  assert.ok(new TextEncoder().encode(utf8.result.stdout).length <= 5);
});
