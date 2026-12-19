/**
 * Shared protocol, validation, limit, status, and text-safety helpers for the
 * Briev playground controller and module worker.
 *
 * This file is intentionally dependency-free and DOM-free so the same rules
 * execute in a page, a module worker, and Node's built-in test runner.
 */

export const PROTOCOL = "briev-playground/1";
export const KERNEL_PROTOCOL = 1;

export const MESSAGE_TYPE = Object.freeze({
  RUN: "run",
  RESULT: "result",
});

export const FORMATS = Object.freeze({
  BV: "bv",
  FBV: "f.bv",
});

/**
 * Approved first-milestone ceilings. Host-authored limit attributes may lower
 * these values for a particular embed, but normalizeLimits clamps them back to
 * these maxima so neither page markup nor user source can widen the sandbox.
 */
export const DEFAULT_LIMITS = Object.freeze({
  wallTimeMs: 2000,
  fuel: 200000,
  maxMemoryBytes: 32 * 1024 * 1024,
  maxInputBytes: 64 * 1024,
  maxOutputBytes: 64 * 1024,
  maxCallDepth: 1000,
  maxMacroSteps: 200000,
});

export const LIMIT_ATTRIBUTES = Object.freeze({
  "timeout-ms": "wallTimeMs",
  fuel: "fuel",
  "max-memory-bytes": "maxMemoryBytes",
  "max-input-bytes": "maxInputBytes",
  "max-output-bytes": "maxOutputBytes",
  "max-depth": "maxCallDepth",
  "max-macro-steps": "maxMacroSteps",
});

export const SEVERITY = Object.freeze({
  ERROR: "error",
  WARNING: "warning",
  INFO: "info",
});

export const STATUS = Object.freeze({
  COMPLETED: "completed",
  COMPILE_ERROR: "compile_error",
  DENIED: "denied",
  FUEL_EXHAUSTED: "fuel_exhausted",
  CALL_DEPTH_EXHAUSTED: "call_depth_exhausted",
  MACRO_BUDGET_EXHAUSTED: "macro_budget_exhausted",
  OUTPUT_TRUNCATED: "output_truncated",
  INPUT_TOO_LARGE: "input_too_large",
  INVALID_INPUT: "invalid_input",
  MEMORY_LIMIT: "memory_limit",
  RUNTIME_ERROR: "runtime_error",
  INVALID_UTF8: "invalid_utf8",
  TIMED_OUT: "timed_out",
  STOPPED: "stopped",
  LOAD_FAILED: "load_failed",
  INVALID_REQUEST: "invalid_request",
});

const LIMIT_KEYS = Object.keys(DEFAULT_LIMITS);
const FORMAT_VALUES = new Set(Object.values(FORMATS));
const SEVERITY_VALUES = new Set(Object.values(SEVERITY));
const STATUS_VALUES = new Set(Object.values(STATUS));

export function parseFormat(value) {
  return typeof value === "string" && FORMAT_VALUES.has(value) ? value : null;
}

export function normalizeLimits(input = {}) {
  const limits = { ...DEFAULT_LIMITS };
  if (!input || typeof input !== "object") return limits;

  for (const key of LIMIT_KEYS) {
    const raw = input[key];
    if (typeof raw !== "number" || !Number.isFinite(raw)) continue;
    const integer = Math.floor(raw);
    if (integer >= 1) limits[key] = Math.min(integer, DEFAULT_LIMITS[key]);
  }
  return limits;
}

export function readLimitsFromAttributes(getAttribute) {
  const overrides = {};
  for (const [attribute, key] of Object.entries(LIMIT_ATTRIBUTES)) {
    const raw = getAttribute(attribute);
    if (typeof raw !== "string" || raw.trim() === "") continue;
    const value = Number(raw);
    if (Number.isInteger(value) && value >= 1) overrides[key] = value;
  }
  return normalizeLimits(overrides);
}

export function hasUnpairedSurrogate(text) {
  for (let index = 0; index < text.length; index += 1) {
    const codeUnit = text.charCodeAt(index);
    if (codeUnit >= 0xd800 && codeUnit <= 0xdbff) {
      const next = text.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) return true;
      index += 1;
    } else if (codeUnit >= 0xdc00 && codeUnit <= 0xdfff) {
      return true;
    }
  }
  return false;
}

export function sanitizeUnpairedSurrogates(text) {
  let output = "";
  for (let index = 0; index < text.length; index += 1) {
    const codeUnit = text.charCodeAt(index);
    if (codeUnit >= 0xd800 && codeUnit <= 0xdbff) {
      const next = text.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        output += text[index] + text[index + 1];
        index += 1;
      } else {
        output += "\ufffd";
      }
    } else if (codeUnit >= 0xdc00 && codeUnit <= 0xdfff) {
      output += "\ufffd";
    } else {
      output += text[index];
    }
  }
  return output;
}

export function encodeUtf8(text) {
  return new TextEncoder().encode(text);
}

export function decodeUtf8Strict(bytes) {
  try {
    const text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    return { valid: true, text };
  } catch {
    const text = new TextDecoder("utf-8").decode(bytes);
    return { valid: false, text };
  }
}

export function makeDiagnostic(severity, message, line, column) {
  const normalizedSeverity = SEVERITY_VALUES.has(severity) ? severity : SEVERITY.ERROR;
  const diagnostic = {
    severity: normalizedSeverity,
    message: sanitizeUnpairedSurrogates(String(message ?? "")),
  };
  if (Number.isInteger(line) && line >= 0) diagnostic.line = line;
  if (Number.isInteger(column) && column >= 0) diagnostic.column = column;
  return diagnostic;
}

function normalizeDiagnostics(value) {
  if (!Array.isArray(value)) return [];
  const diagnostics = [];
  for (const item of value) {
    if (typeof item === "string") {
      diagnostics.push(makeDiagnostic(SEVERITY.ERROR, item));
      continue;
    }
    if (!item || typeof item !== "object" || typeof item.message !== "string") continue;
    diagnostics.push(makeDiagnostic(item.severity, item.message, item.line, item.column));
  }
  return diagnostics;
}

export function normalizeResult(raw) {
  const value = raw && typeof raw === "object" ? raw : {};
  const diagnostics = normalizeDiagnostics(value.diagnostics);
  let status = STATUS_VALUES.has(value.status) ? value.status : STATUS.RUNTIME_ERROR;
  if (!STATUS_VALUES.has(value.status)) {
    diagnostics.unshift(makeDiagnostic(SEVERITY.ERROR, "The playground worker returned an unknown status."));
  }

  let stdout = typeof value.stdout === "string" ? value.stdout : "";
  let notice = typeof value.notice === "string" ? value.notice : "";

  if (hasUnpairedSurrogate(stdout)) {
    stdout = sanitizeUnpairedSurrogates(stdout);
    status = STATUS.INVALID_UTF8;
    if (!notice) {
      notice = "Output contained invalid Unicode; invalid values are shown as \ufffd.";
    }
  }
  if (hasUnpairedSurrogate(notice)) notice = sanitizeUnpairedSurrogates(notice);

  const result = { status, stdout, diagnostics };
  if (notice) result.notice = notice;
  return result;
}

export function makeResult(status, diagnostics = [], notice = "") {
  return normalizeResult({ status, stdout: "", diagnostics, notice });
}

export function validateEmbedInput({ source, format, limits }) {
  const normalizedLimits = normalizeLimits(limits);
  if (typeof source !== "string") {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Source must be text." };
  }
  if (parseFormat(format) === null) {
    return {
      ok: false,
      status: STATUS.INVALID_REQUEST,
      message: 'The embed format must be either "bv" or "f.bv".',
    };
  }
  if (hasUnpairedSurrogate(source)) {
    return {
      ok: false,
      status: STATUS.INVALID_UTF8,
      message: "Source contains an unpaired UTF-16 surrogate and cannot be encoded as strict UTF-8.",
    };
  }
  const sourceBytes = encodeUtf8(source).length;
  if (sourceBytes > normalizedLimits.maxInputBytes) {
    return {
      ok: false,
      status: STATUS.INVALID_REQUEST,
      message: `Source is ${sourceBytes} bytes; the input limit is ${normalizedLimits.maxInputBytes} bytes.`,
    };
  }
  return { ok: true, limits: normalizedLimits, sourceBytes };
}

export function validateRunMessage(data) {
  if (!data || typeof data !== "object") {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Worker request must be an object." };
  }
  if (data.protocol !== PROTOCOL) {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Worker request protocol version is not supported." };
  }
  if (data.type !== MESSAGE_TYPE.RUN) {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Worker request type must be \"run\"." };
  }
  if (typeof data.requestId !== "string" || data.requestId.length === 0) {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Worker request is missing a requestId." };
  }
  if (data.kernelUrl !== undefined && (typeof data.kernelUrl !== "string" || data.kernelUrl.length === 0)) {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "kernelUrl must be a non-empty string when supplied." };
  }
  const request = data.request;
  if (!request || typeof request !== "object") {
    return { ok: false, status: STATUS.INVALID_REQUEST, message: "Worker request payload is missing." };
  }

  const input = validateEmbedInput({
    source: request.source,
    format: request.format,
    limits: request.limits,
  });
  if (!input.ok) return input;

  const value = {
    requestId: data.requestId,
    source: request.source,
    format: request.format,
    limits: input.limits,
  };
  if (typeof data.kernelUrl === "string") value.kernelUrl = data.kernelUrl;
  return { ok: true, value };
}

export function validateWorkerResult(data) {
  if (!data || typeof data !== "object") {
    return { ok: false, message: "The playground worker returned a non-object message." };
  }
  if (data.protocol !== PROTOCOL) {
    return { ok: false, message: "The playground worker returned an unsupported protocol version." };
  }
  if (data.type !== MESSAGE_TYPE.RESULT) {
    return { ok: false, message: "The playground worker returned an unexpected message type." };
  }
  if (typeof data.requestId !== "string" || data.requestId.length === 0) {
    return { ok: false, message: "The playground worker result is missing a requestId." };
  }
  if (!data.result || typeof data.result !== "object") {
    return { ok: false, message: "The playground worker result payload is missing." };
  }
  return {
    ok: true,
    value: {
      requestId: data.requestId,
      result: normalizeResult(data.result),
    },
  };
}

export function createRunMessage({ requestId, source, format, limits, kernelUrl }) {
  const message = {
    protocol: PROTOCOL,
    type: MESSAGE_TYPE.RUN,
    requestId,
    request: {
      source,
      format,
      limits: normalizeLimits(limits),
    },
  };
  if (typeof kernelUrl === "string" && kernelUrl.length > 0) message.kernelUrl = kernelUrl;
  return message;
}

export function createResultMessage({ requestId, result }) {
  return {
    protocol: PROTOCOL,
    type: MESSAGE_TYPE.RESULT,
    requestId,
    result: normalizeResult(result),
  };
}

export function statusText(status, limits = DEFAULT_LIMITS) {
  const normalizedLimits = normalizeLimits(limits);
  switch (status) {
    case STATUS.COMPLETED:
      return "Completed";
    case STATUS.COMPILE_ERROR:
      return "Stopped: compile error";
    case STATUS.DENIED:
      return "Execution denied";
    case STATUS.FUEL_EXHAUSTED:
      return "Stopped: step limit reached";
    case STATUS.CALL_DEPTH_EXHAUSTED:
      return "Stopped: call depth limit reached";
    case STATUS.MACRO_BUDGET_EXHAUSTED:
      return "Stopped: macro budget reached";
    case STATUS.INPUT_TOO_LARGE:
      return "Run rejected: input too large";
    case STATUS.INVALID_INPUT:
      return "Run rejected: invalid input";
    case STATUS.OUTPUT_TRUNCATED:
      return "Completed with truncated output";
    case STATUS.MEMORY_LIMIT:
      return "Stopped: memory limit reached";
    case STATUS.RUNTIME_ERROR:
      return "Stopped: runtime error";
    case STATUS.INVALID_UTF8:
      return "Invalid UTF-8 encountered";
    case STATUS.TIMED_OUT:
      return `Timed out after ${normalizedLimits.wallTimeMs} ms`;
    case STATUS.STOPPED:
      return "Stopped";
    case STATUS.LOAD_FAILED:
      return "Playground runtime could not be loaded";
    case STATUS.INVALID_REQUEST:
      return "Run rejected";
    default:
      return "Finished";
  }
}

export function defaultNotice(status, limits = DEFAULT_LIMITS) {
  const normalizedLimits = normalizeLimits(limits);
  switch (status) {
    case STATUS.COMPILE_ERROR:
      return "The program could not be compiled.";
    case STATUS.DENIED:
      return "The program attempted an operation that the playground sandbox does not allow.";
    case STATUS.FUEL_EXHAUSTED:
      return `Execution reached the ${normalizedLimits.fuel} step fuel limit.`;
    case STATUS.CALL_DEPTH_EXHAUSTED:
      return `Execution reached the ${normalizedLimits.maxCallDepth} call depth limit.`;
    case STATUS.MACRO_BUDGET_EXHAUSTED:
      return `Execution reached the ${normalizedLimits.maxMacroSteps} macro step limit.`;
    case STATUS.INPUT_TOO_LARGE:
      return `Source exceeds the ${normalizedLimits.maxInputBytes} byte input limit.`;
    case STATUS.INVALID_INPUT:
      return "The kernel rejected the run request as invalid input.";
    case STATUS.OUTPUT_TRUNCATED:
      return `Output was truncated at ${normalizedLimits.maxOutputBytes} bytes.`;
    case STATUS.MEMORY_LIMIT:
      return `Execution reached the ${Math.floor(normalizedLimits.maxMemoryBytes / (1024 * 1024))} MiB memory limit.`;
    case STATUS.RUNTIME_ERROR:
      return "The playground runtime stopped because of a runtime error.";
    case STATUS.INVALID_UTF8:
      return "Text at the runtime boundary was not valid UTF-8; invalid values are shown as \ufffd.";
    case STATUS.TIMED_OUT:
      return `Execution exceeded the ${normalizedLimits.wallTimeMs} ms wall-clock limit.`;
    case STATUS.LOAD_FAILED:
      return "The playground runtime could not be loaded or initialized.";
    case STATUS.INVALID_REQUEST:
      return "The run request was rejected before execution.";
    default:
      return "";
  }
}

function severityForStatus(status) {
  if (status === STATUS.OUTPUT_TRUNCATED || status === STATUS.INVALID_UTF8) return SEVERITY.WARNING;
  if (status === STATUS.STOPPED) return SEVERITY.INFO;
  return SEVERITY.ERROR;
}

export function diagnosticsForDisplay(rawResult, limits = DEFAULT_LIMITS) {
  const result = normalizeResult(rawResult);
  const diagnostics = result.diagnostics.slice();
  const notice = result.notice || (
    result.status !== STATUS.COMPLETED ? defaultNotice(result.status, limits) : ""
  );
  if (notice && !diagnostics.some((diagnostic) => diagnostic.message === notice)) {
    diagnostics.push(makeDiagnostic(severityForStatus(result.status), notice));
  }
  return diagnostics;
}

export function formatDiagnostic(diagnostic) {
  const severity = SEVERITY_VALUES.has(diagnostic.severity)
    ? diagnostic.severity.toUpperCase()
    : SEVERITY.ERROR.toUpperCase();
  const location = [];
  if (Number.isInteger(diagnostic.line)) location.push(`line ${diagnostic.line}`);
  if (Number.isInteger(diagnostic.column)) location.push(`column ${diagnostic.column}`);
  const locationText = location.length > 0 ? ` (${location.join(", ")})` : "";
  return `${severity}${locationText}: ${diagnostic.message}`;
}

export function errorMessage(error) {
  if (error instanceof Error && error.message) return error.message;
  return String(error ?? "Unknown error");
}
