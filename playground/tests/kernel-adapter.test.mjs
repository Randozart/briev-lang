import test from "node:test";
import assert from "node:assert/strict";

import { executeKernelRequest, KERNEL_EXPORTS } from "../kernel-adapter.js";
import { DEFAULT_LIMITS, KERNEL_PROTOCOL, STATUS } from "../protocol.js";

const WIRE_LIMIT_KEYS = [
  "fuel_steps",
  "max_call_depth",
  "max_macro_steps",
  "max_input_bytes",
  "max_output_bytes",
  "max_memory_bytes",
  "wall_time_ms",
];

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();
const OK_STATUS = STATUS.COMPLETED;

function validRequest(extra = {}) {
  return {
    source: "fn main() {}",
    format: "bv",
    ...extra,
  };
}

function createKernel(options = {}) {
  const buffer = new ArrayBuffer(options.memorySize ?? 2 * 1024 * 1024);
  const view = new DataView(buffer);
  const bytes = new Uint8Array(buffer);

  const state = {
    next: 16,
    protocolCalls: 0,
    allocCalls: [],
    deallocCalls: [],
    runCalls: [],
    inputPointer: null,
    inputLength: null,
    resultPointer: 0,
    resultFrameLength: 0,
    capturedRequestBytes: null,
    capturedRequest: null,
  };

  function rawAlloc(length) {
    if (!Number.isSafeInteger(length) || length < 0) return 0;
    const pointer = Math.ceil(state.next / 8) * 8;
    if (pointer + length > buffer.byteLength) return 0;
    state.next = pointer + length;
    return pointer;
  }

  function writeBytes(payload) {
    const data =
      payload instanceof Uint8Array ? payload : Uint8Array.from(payload);
    const pointer = rawAlloc(4 + data.length);
    if (pointer === 0) {
      throw new Error("mock kernel result memory exhausted");
    }
    view.setUint32(pointer, data.length, true);
    bytes.set(data, pointer + 4);
    state.resultPointer = pointer;
    state.resultFrameLength = 4 + data.length;
    return pointer;
  }

  function writeJson(value) {
    return writeBytes(textEncoder.encode(JSON.stringify(value)));
  }

  const context = {
    buffer,
    view,
    bytes,
    state,
    rawAlloc,
    writeBytes,
    writeJson,
    encodeJson(value) {
      return textEncoder.encode(JSON.stringify(value));
    },
  };

  function alloc(length) {
    const pointer = options.alloc
      ? options.alloc(length, context)
      : rawAlloc(length);
    state.allocCalls.push({ ptr: pointer, len: length });
    return pointer;
  }

  function dealloc(pointer, length) {
    state.deallocCalls.push({ ptr: pointer, len: length });
    if (options.dealloc) {
      return options.dealloc(pointer, length, context);
    }
    return undefined;
  }

  function run(pointer, length) {
    state.runCalls.push({ ptr: pointer, len: length });
    state.inputPointer = pointer;
    state.inputLength = length;

    const requestBytes = bytes.slice(pointer, pointer + length);
    state.capturedRequestBytes = requestBytes;
    state.capturedRequest = JSON.parse(textDecoder.decode(requestBytes));

    if (options.run) {
      return options.run(pointer, length, context);
    }

    return writeJson(
      options.response ?? {
        protocol: KERNEL_PROTOCOL,
        status: OK_STATUS,
        stdout: "ok",
        diagnostics: [],
      },
    );
  }

  function protocolVersion() {
    state.protocolCalls += 1;
    return options.protocolVersion ?? KERNEL_PROTOCOL;
  }

  const exports = {
    memory: { buffer },
    [KERNEL_EXPORTS.protocolVersion]: protocolVersion,
    [KERNEL_EXPORTS.alloc]: alloc,
    [KERNEL_EXPORTS.dealloc]: dealloc,
    [KERNEL_EXPORTS.run]: run,
  };

  return {
    instance: { exports },
    exports,
    memory: exports.memory,
    buffer,
    view,
    bytes,
    state,
    rawAlloc,
    writeBytes,
    writeJson,
  };
}

function hasDealloc(kernel, pointer, length) {
  return kernel.state.deallocCalls.some(
    (call) => call.ptr === pointer && call.len === length,
  );
}

function assertInputReleased(kernel) {
  const { state } = kernel;
  assert.equal(typeof state.inputPointer, "number");
  assert.ok(state.inputPointer > 0, "mock kernel should have received a pointer");
  assert.ok(state.inputLength > 0, "mock kernel should have received a length");
  assert.ok(
    hasDealloc(kernel, state.inputPointer, state.inputLength),
    "input buffer must be deallocated",
  );
}

function assertResultReleased(kernel) {
  const { state } = kernel;
  assert.ok(state.resultPointer > 0, "result pointer must be non-zero");
  assert.ok(state.resultFrameLength >= 4, "result frame must include length");
  assert.ok(
    hasDealloc(kernel, state.resultPointer, state.resultFrameLength),
    "result frame must be deallocated",
  );
}

function assertInputAndResultReleased(kernel) {
  assertInputReleased(kernel);
  assertResultReleased(kernel);
  assert.equal(kernel.state.deallocCalls.length, 2);
  assert.ok(
    kernel.state.deallocCalls.every((call) => call.ptr !== 0),
    "dealloc must never be called with a null pointer",
  );
}

function assertBoundedFailure(result, expectedStatus) {
  assert.equal(result.status, expectedStatus);
  assert.equal(result.stdout, "");
  assert.ok(Array.isArray(result.diagnostics));
  assert.ok(result.diagnostics.length >= 1);
  assert.ok(
    JSON.stringify(result).length < 2048,
    "error result must remain bounded",
  );
}

test("serializes default limits with numeric protocol 1 and exact snake_case keys", () => {
  const kernel = createKernel();

  const result = executeKernelRequest(kernel.instance, {
    source: "fn main() {}",
    format: "bv",
  });

  assert.equal(result.status, OK_STATUS);

  const captured = kernel.state.capturedRequest;
  assert.ok(captured && typeof captured === "object");

  assert.equal(typeof captured.protocol, "number");
  assert.equal(captured.protocol, 1);
  assert.equal(captured.protocol, KERNEL_PROTOCOL);
  assert.equal(captured.source, "fn main() {}");
  assert.equal(captured.format, "bv");

  assert.deepEqual(
    Object.keys(captured.limits).sort(),
    WIRE_LIMIT_KEYS.slice().sort(),
  );

  for (const key of WIRE_LIMIT_KEYS) {
    const value = captured.limits[key];
    assert.ok(Number.isFinite(value), `${key} must be finite`);
    assert.ok(value >= 0, `${key} must be non-negative`);
  }

  assert.equal(DEFAULT_LIMITS.maxMacroSteps, 200000);
  assert.equal(captured.limits.max_macro_steps, 200000);
});

test("maps explicit camelCase UI limits to exact snake_case wire limits and parses response JSON", () => {
  const kernel = createKernel({
    response: {
      protocol: KERNEL_PROTOCOL,
      status: OK_STATUS,
      stdout: "parsed-ok",
      diagnostics: [],
    },
  });

  const result = executeKernelRequest(
    kernel.instance,
    validRequest({
      limits: {
        fuel: 12345,
        maxCallDepth: 17,
        maxMacroSteps: 2345,
        maxInputBytes: 50000,
        maxOutputBytes: 60000,
        maxMemoryBytes: 900000,
        wallTimeMs: 1234,
      },
    }),
  );

  const captured = kernel.state.capturedRequest;
  assert.equal(captured.protocol, 1);
  assert.deepEqual(captured.limits, {
    fuel_steps: 12345,
    max_call_depth: 17,
    max_macro_steps: 2345,
    max_input_bytes: 50000,
    max_output_bytes: 60000,
    max_memory_bytes: 900000,
    wall_time_ms: 1234,
  });

  assert.equal(result.status, OK_STATUS);
  assert.equal(result.stdout, "parsed-ok");
});

test("throws loudly on kernel protocol version mismatch", () => {
  const kernel = createKernel({ protocolVersion: 2 });

  assert.throws(
    () => executeKernelRequest(kernel.instance, validRequest()),
    /Unsupported kernel protocol version/,
  );

  assert.equal(kernel.state.allocCalls.length, 0);
  assert.equal(kernel.state.runCalls.length, 0);
  assert.equal(kernel.state.deallocCalls.length, 0);
});

test("throws loudly when any required kernel export is missing", () => {
  for (const exportName of Object.values(KERNEL_EXPORTS)) {
    const kernel = createKernel();
    delete kernel.exports[exportName];

    assert.throws(
      () => executeKernelRequest(kernel.instance, validRequest()),
      /Kernel/,
      `missing export ${exportName} must throw`,
    );

    assert.equal(kernel.state.protocolCalls, 0);
    assert.equal(kernel.state.allocCalls.length, 0);
    assert.equal(kernel.state.runCalls.length, 0);
    assert.equal(kernel.state.deallocCalls.length, 0);
  }
});

test("allocation failure returns memory_limit for both null and throwing alloc exports", () => {
  const cases = [
    ["returns zero", () => 0],
    [
      "throws",
      () => {
        throw new Error("allocation failure");
      },
    ],
  ];

  for (const [label, alloc] of cases) {
    const kernel = createKernel({ alloc });

    const result = executeKernelRequest(kernel.instance, validRequest());

    assertBoundedFailure(result, STATUS.MEMORY_LIMIT);
    assert.equal(kernel.state.runCalls.length, 0, label);
    assert.equal(kernel.state.deallocCalls.length, 0, label);
  }
});

test("null result pointer returns runtime_error and deallocates only the input buffer", () => {
  const kernel = createKernel({ run: () => 0 });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assertBoundedFailure(result, STATUS.RUNTIME_ERROR);
  assertInputReleased(kernel);
  assert.equal(kernel.state.deallocCalls.length, 1);
  assert.equal(
    kernel.state.deallocCalls.some((call) => call.ptr === 0),
    false,
  );
});

test("out-of-range result pointer or result frame returns runtime_error without unsafe dealloc", () => {
  {
    const invalidPointer = 2 * 1024 * 1024 - 2;
    const kernel = createKernel({
      run: (_pointer, _length, context) =>
        context.buffer.byteLength - 2,
    });

    const result = executeKernelRequest(kernel.instance, validRequest());

    assertBoundedFailure(result, STATUS.RUNTIME_ERROR);
    assertInputReleased(kernel);
    assert.equal(kernel.state.deallocCalls.length, 1);
    assert.equal(hasDealloc(kernel, invalidPointer, 4), false);
  }

  {
    let framePointer = 0;
    const kernel = createKernel({
      run: (_pointer, _length, context) => {
        framePointer = context.rawAlloc(4);
        context.state.resultPointer = framePointer;
        context.view.setUint32(framePointer, 0xffffffff, true);
        return framePointer;
      },
    });

    const result = executeKernelRequest(kernel.instance, validRequest());

    assertBoundedFailure(result, STATUS.RUNTIME_ERROR);
    assertInputReleased(kernel);
    assert.equal(kernel.state.deallocCalls.length, 1);
    assert.equal(hasDealloc(kernel, framePointer, 0xffffffff + 4), false);
  }
});

test("out-of-range request allocation pointer returns runtime_error without unsafe dealloc", () => {
  const kernel = createKernel({
    alloc: (_length, context) => context.buffer.byteLength - 1,
  });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assertBoundedFailure(result, STATUS.RUNTIME_ERROR);
  assert.equal(kernel.state.runCalls.length, 0);
  assert.equal(kernel.state.deallocCalls.length, 0);
});

test("result length above max memory returns memory_limit and safely deallocates the valid frame", () => {
  const kernel = createKernel({
    run: (_pointer, _length, context) =>
      context.writeBytes(new Uint8Array(2048).fill(0x20)),
  });

  const result = executeKernelRequest(
    kernel.instance,
    validRequest({
      limits: { maxMemoryBytes: 1024 },
    }),
  );

  assertBoundedFailure(result, STATUS.MEMORY_LIMIT);
  assert.equal(kernel.state.resultFrameLength, 2048 + 4);
  assertInputAndResultReleased(kernel);
});

test("invalid UTF-8, malformed JSON, non-object JSON, and protocol mismatch produce bounded failures", () => {
  const invalidUtf8 = new Uint8Array(4096);
  invalidUtf8.fill(0xff);

  const malformedJson = textEncoder.encode(`{${"x".repeat(4096)}`);
  const nonObjectJson = "x".repeat(4096);
  const mismatchedProtocol = {
    protocol: KERNEL_PROTOCOL + 1,
    status: OK_STATUS,
    stdout: "x".repeat(4096),
    diagnostics: [],
  };

  const cases = [
    {
      name: "invalid UTF-8",
      expected: STATUS.INVALID_UTF8,
      run: (_pointer, _length, context) =>
        context.writeBytes(invalidUtf8),
    },
    {
      name: "malformed JSON",
      expected: STATUS.RUNTIME_ERROR,
      run: (_pointer, _length, context) =>
        context.writeBytes(malformedJson),
    },
    {
      name: "non-object JSON",
      expected: STATUS.RUNTIME_ERROR,
      run: (_pointer, _length, context) =>
        context.writeJson(nonObjectJson),
    },
    {
      name: "protocol mismatch",
      expected: STATUS.RUNTIME_ERROR,
      run: (_pointer, _length, context) =>
        context.writeJson(mismatchedProtocol),
    },
  ];

  for (const testCase of cases) {
    const kernel = createKernel({ run: testCase.run });

    const result = executeKernelRequest(
      kernel.instance,
      validRequest({
        limits: { maxMemoryBytes: 1000000 },
      }),
    );

    assertBoundedFailure(result, testCase.expected);
    assertInputAndResultReleased(kernel);
    assert.equal(kernel.state.deallocCalls.length, 2, testCase.name);
  }
});

test("deallocates result and input buffers on a normal run, result first", () => {
  const kernel = createKernel({
    response: {
      protocol: KERNEL_PROTOCOL,
      status: OK_STATUS,
      stdout: "normal-output",
      diagnostics: [],
    },
  });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assert.equal(result.status, OK_STATUS);
  assert.equal(result.stdout, "normal-output");

  const resultCall = {
    ptr: kernel.state.resultPointer,
    len: kernel.state.resultFrameLength,
  };
  const inputCall = {
    ptr: kernel.state.inputPointer,
    len: kernel.state.inputLength,
  };

  assert.deepEqual(kernel.state.deallocCalls, [resultCall, inputCall]);
});

test("dealloc throwing does not mask a successful kernel result", () => {
  const kernel = createKernel({
    response: {
      protocol: KERNEL_PROTOCOL,
      status: OK_STATUS,
      stdout: "survives-dealloc-error",
      diagnostics: [],
    },
    dealloc() {
      throw new Error("dealloc exploded");
    },
  });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assert.equal(result.status, OK_STATUS);
  assert.equal(result.stdout, "survives-dealloc-error");
  assertInputAndResultReleased(kernel);
});

test("kernel run trap still deallocates the input buffer and returns runtime_error", () => {
  const kernel = createKernel({
    run() {
      throw new Error("kernel trap");
    },
  });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assertBoundedFailure(result, STATUS.RUNTIME_ERROR);
  assert.equal(kernel.state.runCalls.length, 1);
  assertInputReleased(kernel);
  assert.equal(kernel.state.deallocCalls.length, 1);
});

test("known kernel statuses round-trip through normalizeResult", () => {
  const statuses = [
    ["compile_error", STATUS.COMPILE_ERROR],
    ["call_depth_exhausted", STATUS.CALL_DEPTH_EXHAUSTED],
    ["macro_budget_exhausted", STATUS.MACRO_BUDGET_EXHAUSTED],
    ["input_too_large", STATUS.INPUT_TOO_LARGE],
    ["invalid_input", STATUS.INVALID_INPUT],
  ];

  for (const [label, status] of statuses) {
    assert.equal(typeof status, "string", `${label} status must exist`);

    const kernel = createKernel({
      response: {
        protocol: KERNEL_PROTOCOL,
        status,
        stdout: "",
        diagnostics: [],
      },
    });

    const result = executeKernelRequest(kernel.instance, validRequest());

    assert.equal(result.status, status, `${label} must round-trip`);
  }
});

test("unknown kernel status maps to runtime_error", () => {
  const kernel = createKernel({
    response: {
      protocol: KERNEL_PROTOCOL,
      status: "definitely_not_a_known_status",
      stdout: "",
      diagnostics: [],
    },
  });

  const result = executeKernelRequest(kernel.instance, validRequest());

  assert.equal(result.status, STATUS.RUNTIME_ERROR);
});

test("malformed, surrogate-containing, and bad-format requests are rejected before any kernel call", () => {
  const cases = [
    ["null request", null, STATUS.INVALID_REQUEST],
    ["array request", [], STATUS.INVALID_REQUEST],
    ["missing source", { format: "bv" }, STATUS.INVALID_REQUEST],
    [
      "non-string source",
      { source: 123, format: "bv" },
      STATUS.INVALID_REQUEST,
    ],
    [
      "bad format",
      { source: "fn main() {}", format: "wasm" },
      STATUS.INVALID_REQUEST,
    ],
    [
      "unpaired high surrogate",
      { source: "\ud800", format: "bv" },
      STATUS.INVALID_UTF8,
    ],
    [
      "unpaired low surrogate",
      { source: "abc\udc00", format: "bv" },
      STATUS.INVALID_UTF8,
    ],
  ];

  for (const [label, request, expectedStatus] of cases) {
    const kernel = createKernel();

    const result = executeKernelRequest(kernel.instance, request);

    assertBoundedFailure(result, expectedStatus);
    assert.equal(kernel.state.protocolCalls, 0, label);
    assert.equal(kernel.state.allocCalls.length, 0, label);
    assert.equal(kernel.state.runCalls.length, 0, label);
    assert.equal(kernel.state.deallocCalls.length, 0, label);
    assert.equal(kernel.state.capturedRequest, null, label);
  }
});

test("result framing larger than 65535 bytes is read as little-endian uint32", () => {
  const largeOutput = "x".repeat(70000);

  const kernel = createKernel({
    response: {
      protocol: KERNEL_PROTOCOL,
      status: OK_STATUS,
      stdout: largeOutput,
      diagnostics: [],
    },
  });

  const result = executeKernelRequest(
    kernel.instance,
    validRequest({
      limits: {
        maxMemoryBytes: 1000000,
        maxOutputBytes: 200000,
      },
    }),
  );

  const resultLength = kernel.state.resultFrameLength - 4;
  assert.ok(resultLength > 0xffff, "mock result payload must exceed 16-bit size");
  assert.equal(result.status, OK_STATUS);
  assert.equal(result.stdout.length, 70000);
  assert.equal(result.stdout, largeOutput);
  assertInputAndResultReleased(kernel);
});
