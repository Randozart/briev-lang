/**
 * Dependency-injected worker request handler.
 *
 * worker.js supplies browser fetch/WebAssembly globals; Node tests supply
 * fakes. Keeping the logic here lets tests exercise loading, zero-import
 * enforcement, trap mapping, UTF-8 handling, and protocol validation without a
 * browser or a second Briev interpreter.
 */

import {
  STATUS,
  createResultMessage,
  errorMessage,
  makeDiagnostic,
  normalizeResult,
  validateRunMessage,
} from "./protocol.js";

function failResult(requestId, status, message) {
  return createResultMessage({
    requestId,
    result: normalizeResult({
      status,
      stdout: "",
      diagnostics: [makeDiagnostic("error", message)],
    }),
  });
}

async function compileWasm(response, WebAssemblyImpl) {
  if (typeof WebAssemblyImpl.compileStreaming === "function" && typeof response.clone === "function") {
    try {
      const stream = WebAssemblyImpl.compileStreaming(Promise.resolve(response.clone()));
      return await stream;
    } catch {
      // Servers may omit application/wasm or streaming may be disabled; parse
      // the already-cloned response bytes instead when cloning was available.
      // If clone() failed before consuming the original, arrayBuffer() below
      // still has the full body.
    }
  }
  return WebAssemblyImpl.compile(await response.arrayBuffer());
}

function isMemoryTrap(error) {
  return /memory limit|maximum memory|cannot grow|grow failed|failed to allocate/i.test(errorMessage(error));
}

function memoryExceeded(instance, maxMemoryBytes) {
  const memory = instance && instance.exports ? instance.exports.memory : undefined;
  return Boolean(memory && memory.buffer && memory.buffer.byteLength > maxMemoryBytes);
}

function truncateUtf8(text, maxBytes) {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= maxBytes) return { truncated: false, text };
  let end = maxBytes;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end -= 1;
  return { truncated: true, text: new TextDecoder().decode(bytes.subarray(0, end)) };
}

export async function handleRunMessage(data, deps) {
  const fallbackRequestId = data && typeof data.requestId === "string" && data.requestId.length > 0
    ? data.requestId
    : "invalid";
  const validation = validateRunMessage(data);
  if (!validation.ok) {
    const status = validation.status ?? STATUS.INVALID_REQUEST;
    return failResult(fallbackRequestId, status, validation.message);
  }

  const { requestId, source, format, limits } = validation.value;
  let resolvedKernelUrl;
  try {
    const resolveKernelUrl = deps.resolveKernelUrl ?? ((value) => {
      if (typeof value !== "string" || value.length === 0) throw new Error("Kernel URL is missing.");
      return value;
    });
    resolvedKernelUrl = resolveKernelUrl(validation.value.kernelUrl ?? deps.defaultKernelUrl);
    if (typeof resolvedKernelUrl !== "string" || resolvedKernelUrl.length === 0) {
      throw new Error("Kernel URL is missing.");
    }
  } catch (error) {
    return failResult(requestId, STATUS.LOAD_FAILED, `Kernel URL is invalid: ${errorMessage(error)}`);
  }

  let module;
  try {
    const response = await deps.fetch(resolvedKernelUrl, {
      method: "GET",
      mode: "same-origin",
      credentials: "same-origin",
      redirect: "error",
    });
    if (!response || !response.ok) {
      const status = response && response.status !== undefined ? `HTTP ${response.status}` : "network error";
      throw new Error(status);
    }
    module = await compileWasm(response, deps.WebAssembly);
  } catch (error) {
    return failResult(requestId, STATUS.LOAD_FAILED, `Could not load the playground kernel: ${errorMessage(error)}`);
  }

  try {
    if (deps.WebAssembly.Module && typeof deps.WebAssembly.Module.imports === "function") {
      const imports = deps.WebAssembly.Module.imports(module);
      if (imports.length !== 0) {
        throw new Error(`Kernel must have zero host imports; received ${imports.length}.`);
      }
    }
  } catch (error) {
    return failResult(requestId, STATUS.LOAD_FAILED, `Could not validate the playground kernel: ${errorMessage(error)}`);
  }

  let instance;
  try {
    // Empty import object is defense in depth: a kernel with imports must fail.
    const instantiated = await deps.WebAssembly.instantiate(module, {});
    instance = instantiated && instantiated.instance ? instantiated.instance : instantiated;
  } catch (error) {
    return failResult(requestId, STATUS.LOAD_FAILED, `Could not instantiate the playground kernel: ${errorMessage(error)}`);
  }

  const memory = instance && instance.exports ? instance.exports.memory : undefined;
  if (!memory || !memory.buffer || typeof memory.buffer.byteLength !== "number") {
    return failResult(requestId, STATUS.LOAD_FAILED, 'Playground kernel must export a WebAssembly.Memory named "memory".');
  }
  if (memory.buffer.byteLength > limits.maxMemoryBytes) {
    return failResult(
      requestId,
      STATUS.MEMORY_LIMIT,
      `Playground kernel initialized with ${memory.buffer.byteLength} bytes, above the ${limits.maxMemoryBytes} byte limit.`,
    );
  }

  let result;
  try {
    const raw = await deps.executeKernel(instance, { source, format, limits });
    result = normalizeResult(raw);
  } catch (error) {
    if (isMemoryTrap(error)) {
      return failResult(
        requestId,
        STATUS.MEMORY_LIMIT,
        `The playground kernel exceeded its memory limit: ${errorMessage(error)}`,
      );
    }
    return failResult(
      requestId,
      STATUS.RUNTIME_ERROR,
      `The playground kernel stopped with a trap: ${errorMessage(error)}`,
    );
  }

  if (memoryExceeded(instance, limits.maxMemoryBytes) && result.status === STATUS.COMPLETED) {
    result = normalizeResult({
      ...result,
      status: STATUS.MEMORY_LIMIT,
      diagnostics: [
        ...result.diagnostics,
        makeDiagnostic("error", "The playground kernel grew its linear memory beyond the configured limit."),
      ],
    });
  }

  const cappedOutput = truncateUtf8(result.stdout, limits.maxOutputBytes);
  if (cappedOutput.truncated) {
    result = normalizeResult({
      ...result,
      stdout: cappedOutput.text,
      status: result.status === STATUS.COMPLETED ? STATUS.OUTPUT_TRUNCATED : result.status,
      diagnostics: [
        ...result.diagnostics,
        makeDiagnostic("warning", `Output exceeded the ${limits.maxOutputBytes} byte limit and was truncated.`),
      ],
      notice: result.notice ?? `Output was truncated at ${limits.maxOutputBytes} bytes.`,
    });
  }

  return createResultMessage({ requestId, result });
}
