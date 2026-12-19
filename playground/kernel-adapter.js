/**
 * Isolated worker-to-WASM kernel adapter for the Briev kernel bridge v1.
 *
 * Real kernel ABI:
 *   exports.memory
 *   exports.briev_kernel_protocol_version() -> u32 (must be 1)
 *   exports.briev_kernel_alloc(len:u32) -> ptr:u32 (0 on failure)
 *   exports.briev_kernel_dealloc(ptr:u32, len:u32)
 *   exports.briev_kernel_run(ptr:u32, len:u32) -> result_ptr:u32
 *
 * Request JSON:
 *   {"protocol":1,"source":string,"format":"bv"|"f.bv","limits":{...snake_case...}}
 *
 * Result buffer:
 *   [u32 little-endian N][N bytes UTF-8 JSON]
 *
 * Result JSON:
 *   {"protocol":1,"status":string,"stdout":string,"diagnostics":[...]}
 */

import {
  KERNEL_PROTOCOL,
  STATUS,
  DEFAULT_LIMITS,
  decodeUtf8Strict,
  encodeUtf8,
  hasUnpairedSurrogate,
  makeDiagnostic,
  normalizeLimits,
  normalizeResult,
} from "./protocol.js";

export const KERNEL_EXPORTS = Object.freeze({
  memory: "memory",
  protocolVersion: "briev_kernel_protocol_version",
  alloc: "briev_kernel_alloc",
  dealloc: "briev_kernel_dealloc",
  run: "briev_kernel_run",
});

const REQUIRED_PROTOCOL_VERSION = 1;

const WIRE_LIMIT_KEYS = Object.freeze([
  "fuel_steps",
  "max_call_depth",
  "max_macro_steps",
  "max_input_bytes",
  "max_output_bytes",
  "max_memory_bytes",
  "wall_time_ms",
]);

function normalizedError(status, message) {
  return normalizeResult({
    status,
    stdout: "",
    diagnostics: [makeDiagnostic("error", message)],
  });
}

function invalidRequestResult(message) {
  return normalizedError(STATUS.INVALID_REQUEST, message);
}

function invalidUtf8Result(message) {
  return normalizedError(STATUS.INVALID_UTF8, message);
}

function memoryLimitResult(message) {
  return normalizedError(STATUS.MEMORY_LIMIT, message);
}

function runtimeErrorResult(message) {
  return normalizedError(STATUS.RUNTIME_ERROR, message);
}

function isRangeInside(buffer, pointer, length) {
  if (!buffer || typeof buffer.byteLength !== "number") return false;
  if (!Number.isInteger(pointer) || !Number.isInteger(length)) return false;
  if (pointer < 0 || length < 0) return false;
  if (pointer > buffer.byteLength) return false;
  return length <= buffer.byteLength - pointer;
}

function pickLimit(limits, snakeKey, camelKey) {
  if (limits && typeof limits === "object") {
    if (limits[snakeKey] !== undefined) return limits[snakeKey];
    if (limits[camelKey] !== undefined) return limits[camelKey];
  }
  if (DEFAULT_LIMITS && typeof DEFAULT_LIMITS === "object") {
    if (DEFAULT_LIMITS[snakeKey] !== undefined) return DEFAULT_LIMITS[snakeKey];
    if (DEFAULT_LIMITS[camelKey] !== undefined) return DEFAULT_LIMITS[camelKey];
  }
  return undefined;
}

function serializeLimits(limits) {
  return {
    fuel_steps: pickLimit(limits, "fuel_steps", "fuel"),
    max_call_depth: pickLimit(limits, "max_call_depth", "maxCallDepth"),
    max_macro_steps: pickLimit(limits, "max_macro_steps", "maxMacroSteps"),
    max_input_bytes: pickLimit(limits, "max_input_bytes", "maxInputBytes"),
    max_output_bytes: pickLimit(limits, "max_output_bytes", "maxOutputBytes"),
    max_memory_bytes: pickLimit(limits, "max_memory_bytes", "maxMemoryBytes"),
    wall_time_ms: pickLimit(limits, "wall_time_ms", "wallTimeMs"),
  };
}

function ensureKernelExports(instance) {
  const exports = instance && instance.exports;
  if (!exports || typeof exports !== "object") {
    throw new Error("Kernel instance has no exports.");
  }

  const memory = exports[KERNEL_EXPORTS.memory];
  if (
    !memory ||
    typeof memory !== "object" ||
    !memory.buffer ||
    typeof memory.buffer.byteLength !== "number"
  ) {
    throw new Error('Kernel must export a WebAssembly.Memory named "memory".');
  }

  for (const name of [
    KERNEL_EXPORTS.protocolVersion,
    KERNEL_EXPORTS.alloc,
    KERNEL_EXPORTS.dealloc,
    KERNEL_EXPORTS.run,
  ]) {
    if (typeof exports[name] !== "function") {
      throw new Error(`Kernel is missing required export "${name}".`);
    }
  }

  let version;
  try {
    version = exports[KERNEL_EXPORTS.protocolVersion]() >>> 0;
  } catch {
    throw new Error("Kernel protocol version export trapped.");
  }

  if (version !== REQUIRED_PROTOCOL_VERSION) {
    throw new Error(
      `Unsupported kernel protocol version ${version}; expected ${REQUIRED_PROTOCOL_VERSION}.`,
    );
  }

  return exports;
}

function safeDealloc(exports, pointer, length) {
  if (!pointer) return;
  try {
    exports[KERNEL_EXPORTS.dealloc](pointer, length);
  } catch {
    // Deallocation errors must not replace the run result.
  }
}

function readAndReleaseResult(exports, memory, resultPointer, maxMemoryBytes) {
  if (resultPointer === 0) {
    return { error: runtimeErrorResult("Kernel returned a null result pointer.") };
  }

  const buffer = memory.buffer;
  if (!isRangeInside(buffer, resultPointer, 4)) {
    return { error: runtimeErrorResult("Kernel result frame is outside its linear memory.") };
  }

  const resultLength = new DataView(buffer, resultPointer, 4).getUint32(0, true);
  const frameLength = 4 + resultLength;

  if (!isRangeInside(buffer, resultPointer, frameLength)) {
    return { error: runtimeErrorResult("Kernel result frame is outside its linear memory.") };
  }

  if (resultLength > maxMemoryBytes) {
    safeDealloc(exports, resultPointer, frameLength);
    return {
      error: memoryLimitResult("Kernel result length exceeded the configured memory limit."),
    };
  }

  let bytes;
  try {
    bytes = new Uint8Array(buffer, resultPointer + 4, resultLength).slice();
  } catch {
    safeDealloc(exports, resultPointer, frameLength);
    return {
      error: runtimeErrorResult("Kernel result could not be read from linear memory."),
    };
  }

  safeDealloc(exports, resultPointer, frameLength);
  return { bytes };
}

export function executeKernelRequest(instance, request) {
  if (!request || typeof request !== "object" || Array.isArray(request)) {
    return invalidRequestResult("Kernel request is malformed.");
  }
  if (typeof request.source !== "string") {
    return invalidRequestResult("Kernel request is malformed.");
  }
  if (hasUnpairedSurrogate(request.source)) {
    return invalidUtf8Result("Source is not valid UTF-8 text.");
  }
  if (request.format !== "bv" && request.format !== "f.bv") {
    return invalidRequestResult('Kernel request format must be "bv" or "f.bv".');
  }

  let normalizedLimits;
  try {
    normalizedLimits = normalizeLimits(request.limits);
  } catch {
    return invalidRequestResult("Kernel limits are invalid.");
  }

  if (
    !normalizedLimits ||
    typeof normalizedLimits !== "object" ||
    normalizedLimits.valid === false
  ) {
    return invalidRequestResult("Kernel limits are invalid.");
  }

  const limits =
    normalizedLimits.limits && typeof normalizedLimits.limits === "object"
      ? normalizedLimits.limits
      : normalizedLimits;

  let wireLimits;
  try {
    wireLimits = serializeLimits(limits);
  } catch {
    return invalidRequestResult("Kernel limits are invalid.");
  }

  for (const key of WIRE_LIMIT_KEYS) {
    const value = wireLimits[key];
    if (!Number.isFinite(value) || value < 0) {
      return invalidRequestResult("Kernel limits are invalid.");
    }
  }

  let requestBytes;
  try {
    requestBytes = encodeUtf8(
      JSON.stringify({
        protocol: KERNEL_PROTOCOL,
        source: request.source,
        format: request.format,
        limits: wireLimits,
      }),
    );
  } catch {
    return invalidRequestResult("Kernel request could not be encoded.");
  }

  if (requestBytes.length > 0xffffffff) {
    return invalidRequestResult("Kernel request is too large for the kernel ABI.");
  }

  const exports = ensureKernelExports(instance);
  const memory = exports[KERNEL_EXPORTS.memory];
  const inputLength = requestBytes.length;

  let inputPointer;
  try {
    inputPointer = exports[KERNEL_EXPORTS.alloc](inputLength) >>> 0;
  } catch {
    return memoryLimitResult("Kernel allocation failed.");
  }

  if (inputPointer === 0) {
    return memoryLimitResult("Kernel could not allocate the request buffer.");
  }

  if (!isRangeInside(memory.buffer, inputPointer, inputLength)) {
    return runtimeErrorResult("Kernel returned a request buffer outside its linear memory.");
  }

  try {
    try {
      new Uint8Array(memory.buffer, inputPointer, inputLength).set(requestBytes);
    } catch {
      return runtimeErrorResult("Kernel request buffer could not be written.");
    }

    let resultPointer;
    try {
      resultPointer = exports[KERNEL_EXPORTS.run](inputPointer, inputLength) >>> 0;
    } catch {
      return runtimeErrorResult("Kernel trapped during execution.");
    }

    const payload = readAndReleaseResult(
      exports,
      memory,
      resultPointer,
      wireLimits.max_memory_bytes,
    );
    if (payload.error) {
      return payload.error;
    }

    const decoded = decodeUtf8Strict(payload.bytes);
    if (!decoded.valid) {
      return invalidUtf8Result("The kernel returned a result that was not valid UTF-8.");
    }

    let parsed;
    try {
      parsed = JSON.parse(decoded.text);
    } catch {
      return runtimeErrorResult("The kernel returned a malformed JSON result.");
    }

    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return runtimeErrorResult("The kernel result must be a JSON object.");
    }

    if (parsed.protocol !== KERNEL_PROTOCOL) {
      return runtimeErrorResult("Kernel response protocol mismatch.");
    }

    return normalizeResult({
      status: parsed.status,
      stdout: parsed.stdout,
      diagnostics: parsed.diagnostics,
      notice: parsed.notice,
    });
  } finally {
    safeDealloc(exports, inputPointer, inputLength);
  }
}
