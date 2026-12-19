/**
 * Per-Run module Web Worker for the Briev playground.
 *
 * The controller creates a fresh worker for every Run and terminates it after
 * the result, Stop, timeout, or Reset. This worker fetches and instantiates the
 * configurable same-origin WASM kernel with an empty import object.
 */

import { STATUS, createResultMessage, errorMessage, makeDiagnostic, normalizeResult } from "./protocol.js";
import { handleRunMessage } from "./worker-core.js";
import { executeKernelRequest } from "./kernel-adapter.js";

const DEFAULT_KERNEL_URL = new URL("./briev_playground_kernel.wasm", import.meta.url).href;

function resolveSameOriginKernelUrl(value) {
  const url = new URL(value ?? DEFAULT_KERNEL_URL, self.location.href);
  if (url.origin !== self.location.origin) {
    throw new Error("Kernel URL must be same-origin.");
  }
  return url.href;
}

self.addEventListener("message", (event) => {
  const message = event.data;
  void handleRunMessage(message, {
    fetch: (...args) => self.fetch(...args),
    WebAssembly: self.WebAssembly,
    executeKernel: executeKernelRequest,
    defaultKernelUrl: DEFAULT_KERNEL_URL,
    resolveKernelUrl: resolveSameOriginKernelUrl,
  }).then((response) => {
    self.postMessage(response);
  }).catch((error) => {
    const requestId = message && typeof message.requestId === "string" && message.requestId.length > 0
      ? message.requestId
      : "invalid";
    self.postMessage(createResultMessage({
      requestId,
      result: normalizeResult({
        status: STATUS.RUNTIME_ERROR,
        stdout: "",
        diagnostics: [makeDiagnostic("error", `The playground worker failed: ${errorMessage(error)}`)],
      }),
    }));
  });
});
