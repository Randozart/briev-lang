/**
 * Isolated worker-to-WASM kernel adapter (issue #289, slice 3).
 *
 * This is the only browser asset that knows the kernel's ABI. Worker A's
 * implementation can be matched here without changing the controller or the
 * worker message protocol.
 *
 * Expected zero-import WASM ABI (all pointers/lengths are unsigned 32-bit
 * linear-memory byte counts, represented as JS numbers):
 *
 *   exports.memory            WebAssembly.Memory
 *   exports.briev_alloc(n)    -> pointer, or 0 on allocation failure
 *   exports.briev_free(p, n)  optional; called after briev_run if present
 *   exports.briev_run(p, n)   -> return code (table below)
 *   exports.briev_result_ptr()-> pointer to UTF-8 JSON result bytes
 *   exports.briev_result_len()-> byte length of the UTF-8 JSON result
 *
 * Request bytes: UTF-8 JSON
 *   {"protocol":"briev-playground-kernel/1","source":string,
 *    "format":"bv"|"f.bv","limits":{...}}
 *
 * Response bytes: UTF-8 JSON
 *   {"status":string,"stdout":string,"diagnostics":[...],"notice"?:string}
 *
 * Return codes: 0 = result JSON available; 1 = runtime_error;
 * 2 = fuel_exhausted; 3 = memory_limit; 4 = output_truncated; 5 = denied;
 * 6 = invalid_request. The kernel must declare linear memory with an upper
 * bound no greater than limits.maxMemoryBytes (32 MiB by default).
 */

import {
  KERNEL_PROTOCOL,
  KERNEL_RETURN_STATUS,
  STATUS,
  decodeUtf8Strict,
  encodeUtf8,
  hasUnpairedSurrogate,
  makeDiagnostic,
  normalizeResult,
} from "./protocol.js";

export const KERNEL_EXPORTS = Object.freeze({
  memory: "memory",
  alloc: "briev_alloc",
  free: "briev_free",
  run: "briev_run",
  resultPointer: "briev_result_ptr",
  resultLength: "briev_result_len",
});

const RETURN_CODE_MESSAGES = Object.freeze({
  1: "The playground kernel stopped because of a runtime error.",
  2: "Execution reached the step fuel limit.",
  3: "Execution reached the memory limit.",
  4: "Output reached the output limit and was truncated.",
  5: "The program attempted an operation denied by the playground sandbox.",
  6: "The run request was rejected before execution.",
});

function statusForReturnCode(returnCode) {
  if (returnCode === 0) return null;
  const mapped = KERNEL_RETURN_STATUS[returnCode];
  return mapped ?? STATUS.RUNTIME_ERROR;
}

function resultForReturnCode(returnCode) {
  const status = statusForReturnCode(returnCode) ?? STATUS.RUNTIME_ERROR;
  const message = RETURN_CODE_MESSAGES[returnCode] ?? `The kernel returned unexpected code ${returnCode}.`;
  return normalizeResult({
    status,
    stdout: "",
    diagnostics: [makeDiagnostic("error", message)],
  });
}

function invalidResult(message) {
  return normalizeResult({
    status: STATUS.RUNTIME_ERROR,
    stdout: "",
    diagnostics: [makeDiagnostic("error", message)],
  });
}

function memoryLimitResult(message) {
  return normalizeResult({
    status: STATUS.MEMORY_LIMIT,
    stdout: "",
    diagnostics: [makeDiagnostic("error", message)],
  });
}

function isRangeInside(buffer, pointer, length) {
  return (
    Number.isInteger(pointer) &&
    Number.isInteger(length) &&
    pointer >= 0 &&
    length >= 0 &&
    pointer + length <= buffer.byteLength
  );
}

function ensureExports(instance) {
  const exports = instance && instance.exports;
  if (!exports || typeof exports !== "object") {
    throw new Error("Kernel instance has no exports.");
  }
  if (!exports[KERNEL_EXPORTS.memory] || !(exports[KERNEL_EXPORTS.memory].buffer instanceof ArrayBuffer)) {
    throw new Error('Kernel must export a WebAssembly.Memory named "memory".');
  }
  for (const name of [KERNEL_EXPORTS.alloc, KERNEL_EXPORTS.run, KERNEL_EXPORTS.resultPointer, KERNEL_EXPORTS.resultLength]) {
    if (typeof exports[name] !== "function") {
      throw new Error(`Kernel is missing required export "${name}".`);
    }
  }
  return exports;
}

function makeRequestBytes(request) {
  return encodeUtf8(JSON.stringify({
    protocol: KERNEL_PROTOCOL,
    source: request.source,
    format: request.format,
    limits: request.limits,
  }));
}

export function executeKernelRequest(instance, request) {
  if (!request || typeof request !== "object" || typeof request.source !== "string") {
    return normalizeResult({
      status: STATUS.INVALID_REQUEST,
      stdout: "",
      diagnostics: [makeDiagnostic("error", "Kernel request is malformed.")],
    });
  }
  if (hasUnpairedSurrogate(request.source)) {
    return normalizeResult({
      status: STATUS.INVALID_UTF8,
      stdout: "",
      diagnostics: [makeDiagnostic("error", "Source is not valid UTF-8 text.")],
    });
  }

  const exports = ensureExports(instance);
  const memory = exports[KERNEL_EXPORTS.memory];
  const limits = request.limits;
  const requestBytes = makeRequestBytes(request);

  const requestPointer = Number(exports[KERNEL_EXPORTS.alloc](requestBytes.length));
  if (requestPointer <= 0) {
    return memoryLimitResult("Kernel could not allocate the request buffer.");
  }
  if (!isRangeInside(memory.buffer, requestPointer, requestBytes.length)) {
    return invalidResult("Kernel returned a request buffer outside its linear memory.");
  }
  new Uint8Array(memory.buffer, requestPointer, requestBytes.length).set(requestBytes);

  let returnCode = 0;
  try {
    returnCode = Number(exports[KERNEL_EXPORTS.run](requestPointer, requestBytes.length)) | 0;
  } finally {
    if (typeof exports[KERNEL_EXPORTS.free] === "function") {
      try {
        exports[KERNEL_EXPORTS.free](requestPointer, requestBytes.length);
      } catch {
        // A trap in free does not replace the run outcome.
      }
    }
  }

  const resultPointer = Number(exports[KERNEL_EXPORTS.resultPointer]()) | 0;
  const resultLength = Number(exports[KERNEL_EXPORTS.resultLength]()) | 0;
  const mappedStatus = statusForReturnCode(returnCode);

  if (resultLength === 0) {
    if (returnCode !== 0) return resultForReturnCode(returnCode);
    return invalidResult("Kernel returned no result payload.");
  }
  if (resultLength < 0 || resultLength > limits.maxMemoryBytes) {
    return invalidResult("Kernel returned an invalid result length.");
  }
  if (!isRangeInside(memory.buffer, resultPointer, resultLength)) {
    return invalidResult("Kernel returned a result outside its linear memory.");
  }

  const maxEnvelopeBytes = Math.min(
    limits.maxMemoryBytes,
    limits.maxOutputBytes * 6 + 64 * 1024,
  );
  if (resultLength > maxEnvelopeBytes) {
    return normalizeResult({
      status: STATUS.OUTPUT_TRUNCATED,
      stdout: "",
      diagnostics: [makeDiagnostic("error", "Kernel result exceeded the bounded output envelope.")],
    });
  }

  const resultBytes = new Uint8Array(memory.buffer, resultPointer, resultLength).slice();
  const decoded = decodeUtf8Strict(resultBytes);
  if (!decoded.valid) {
    return normalizeResult({
      status: STATUS.INVALID_UTF8,
      stdout: decoded.text,
      diagnostics: [makeDiagnostic("error", "The kernel returned a result that was not valid UTF-8.")],
      notice: "The kernel result was not valid UTF-8; invalid bytes are shown as \ufffd.",
    });
  }

  let parsed;
  try {
    parsed = JSON.parse(decoded.text);
  } catch {
    return invalidResult("The kernel returned a malformed JSON result.");
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return invalidResult("The kernel result must be a JSON object.");
  }

  if (mappedStatus !== null && (parsed.status === undefined || parsed.status === STATUS.COMPLETED)) {
    parsed.status = mappedStatus;
    const message = RETURN_CODE_MESSAGES[returnCode] ?? `The kernel returned unexpected code ${returnCode}.`;
    const diagnostics = Array.isArray(parsed.diagnostics) ? parsed.diagnostics : [];
    parsed.diagnostics = [...diagnostics, makeDiagnostic("error", message)];
  }

  return normalizeResult(parsed);
}
