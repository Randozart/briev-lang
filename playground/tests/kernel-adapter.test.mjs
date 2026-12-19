import test from "node:test";
import assert from "node:assert/strict";

import { executeKernelRequest, KERNEL_EXPORTS } from "../kernel-adapter.js";
import { DEFAULT_LIMITS, KERNEL_PROTOCOL, STATUS } from "../protocol.js";

function encodeJson(value) {
  return new TextEncoder().encode(JSON.stringify(value));
}

function makeKernelInstance({
  response = { status: STATUS.COMPLETED, stdout: "Hello\n", diagnostics: [] },
  responseBytes = null,
  returnCode = 0,
  allocationFailure = false,
  memoryBytes = 64 * 1024,
  resultPointer = 128,
  resultLengthOverride = null,
  omitFree = false,
  freeThrows = false,
  missingExport = null,
} = {}) {
  const buffer = new ArrayBuffer(memoryBytes);
  const view = new Uint8Array(buffer);
  const payload = responseBytes ?? encodeJson(response);
  let requestBytes = new Uint8Array();
  let resultLength = 0;
  let freed = false;

  const exports = {
    memory: { buffer },
    briev_alloc(allocationLength) {
      if (allocationFailure) return 0;
      assert.ok(allocationLength > 0);
      return 16;
    },
    briev_run(pointer, length) {
      requestBytes = view.slice(pointer, pointer + length);
      resultLength = resultLengthOverride ?? payload.length;
      if (resultPointer >= 0 && resultPointer + payload.length <= memoryBytes) {
        view.set(payload, resultPointer);
      }
      return returnCode;
    },
    briev_result_ptr() {
      return resultPointer;
    },
    briev_result_len() {
      return resultLength;
    },
  };
  if (!omitFree) {
    exports[KERNEL_EXPORTS.free] = () => {
      if (freeThrows) throw new Error("free trapped");
      freed = true;
    };
  }
  if (missingExport) delete exports[missingExport];

  return {
    instance: { exports },
    get request() {
      return JSON.parse(new TextDecoder().decode(requestBytes));
    },
    get freed() {
      return freed;
    },
  };
}

function makeRequest(overrides = {}) {
  return {
    source: "println!(\"Hello World\");",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, maxOutputBytes: 1024 },
    ...overrides,
  };
}

test("adapter encodes the kernel request and decodes the JSON result", () => {
  const kernel = makeKernelInstance({
    response: {
      status: STATUS.COMPLETED,
      stdout: "Hello World\n",
      diagnostics: [{ severity: "warning", message: "note", line: 1, column: 24 }],
    },
  });
  const result = executeKernelRequest(kernel.instance, makeRequest());

  assert.equal(result.status, STATUS.COMPLETED);
  assert.equal(result.stdout, "Hello World\n");
  assert.deepEqual(result.diagnostics, [{ severity: "warning", message: "note", line: 1, column: 24 }]);
  assert.equal(kernel.freed, true);
  assert.equal(kernel.request.protocol, KERNEL_PROTOCOL);
  assert.equal(kernel.request.source, "println!(\"Hello World\");");
  assert.equal(kernel.request.format, "bv");
  assert.equal(kernel.request.limits.maxOutputBytes, 1024);
});

test("allocation failure and invalid result frames become bounded visible errors", () => {
  const allocationFailure = makeKernelInstance({ allocationFailure: true });
  assert.equal(executeKernelRequest(allocationFailure.instance, makeRequest()).status, STATUS.MEMORY_LIMIT);

  const invalidLength = makeKernelInstance({ resultLengthOverride: DEFAULT_LIMITS.maxMemoryBytes + 1 });
  const badLength = executeKernelRequest(invalidLength.instance, makeRequest());
  assert.equal(badLength.status, STATUS.RUNTIME_ERROR);
  assert.match(badLength.diagnostics[0].message, /invalid result length/);

  const outsideMemory = makeKernelInstance({ resultPointer: 64 * 1024 - 2 });
  const out = executeKernelRequest(outsideMemory.instance, makeRequest());
  assert.equal(out.status, STATUS.RUNTIME_ERROR);
  assert.match(out.diagnostics[0].message, /outside its linear memory/);
});

test("kernel return codes map to protocol statuses with or without a JSON body", () => {
  const noPayload = makeKernelInstance({
    responseBytes: new Uint8Array(),
    returnCode: 2,
  });
  const fuel = executeKernelRequest(noPayload.instance, makeRequest());
  assert.equal(fuel.status, STATUS.FUEL_EXHAUSTED);
  assert.ok(fuel.diagnostics.length > 0);

  const completedPayload = makeKernelInstance({ returnCode: 3 });
  const memory = executeKernelRequest(completedPayload.instance, makeRequest());
  assert.equal(memory.status, STATUS.MEMORY_LIMIT);
  assert.match(memory.diagnostics.at(-1).message, /memory limit/);

  const denied = makeKernelInstance({ responseBytes: new Uint8Array(), returnCode: 5 });
  assert.equal(executeKernelRequest(denied.instance, makeRequest()).status, STATUS.DENIED);
});

test("malformed and invalid UTF-8 kernel payloads are handled explicitly", () => {
  const malformed = makeKernelInstance({
    responseBytes: new TextEncoder().encode("{not json"),
  });
  const jsonError = executeKernelRequest(malformed.instance, makeRequest());
  assert.equal(jsonError.status, STATUS.RUNTIME_ERROR);
  assert.match(jsonError.diagnostics[0].message, /malformed JSON/);

  const invalidBytes = makeKernelInstance({
    responseBytes: new Uint8Array([0x7b, 0xff, 0x7d]),
  });
  const utf8Error = executeKernelRequest(invalidBytes.instance, makeRequest());
  assert.equal(utf8Error.status, STATUS.INVALID_UTF8);
  assert.ok(utf8Error.notice);
  assert.ok(utf8Error.stdout.includes("\ufffd"));

  const surrogatePayload = new TextEncoder().encode('{"status":"completed","stdout":"\\ud800","diagnostics":[]}');
  const surrogate = makeKernelInstance({ responseBytes: surrogatePayload });
  const invalidUnicode = executeKernelRequest(surrogate.instance, makeRequest());
  assert.equal(invalidUnicode.status, STATUS.INVALID_UTF8);
  assert.equal(invalidUnicode.stdout, "\ufffd");
});

test("missing exports fail loudly and optional free failures do not mask results", () => {
  const missing = makeKernelInstance({ missingExport: KERNEL_EXPORTS.run });
  assert.throws(
    () => executeKernelRequest(missing.instance, makeRequest()),
    /missing required export "briev_run"/,
  );

  const freeTrap = makeKernelInstance({ freeThrows: true });
  const result = executeKernelRequest(freeTrap.instance, makeRequest());
  assert.equal(result.status, STATUS.COMPLETED);
  assert.equal(result.stdout, "Hello\n");

  const noFree = makeKernelInstance({ omitFree: true });
  assert.equal(executeKernelRequest(noFree.instance, makeRequest()).status, STATUS.COMPLETED);
});
