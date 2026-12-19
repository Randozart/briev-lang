import test from "node:test";
import assert from "node:assert/strict";

import {
  DEFAULT_LIMITS,
  FORMATS,
  PROTOCOL,
  STATUS,
  createRunMessage,
  decodeUtf8Strict,
  defaultNotice,
  diagnosticsForDisplay,
  formatDiagnostic,
  hasUnpairedSurrogate,
  makeDiagnostic,
  normalizeLimits,
  normalizeResult,
  parseFormat,
  readLimitsFromAttributes,
  statusText,
  validateRunMessage,
  validateWorkerResult,
} from "../protocol.js";

test("normalizeLimits preserves approved ceilings and permits smaller host limits", () => {
  const limits = normalizeLimits({
    wallTimeMs: 50,
    fuel: 12,
    maxMemoryBytes: 1024,
    maxInputBytes: 32,
    maxOutputBytes: 16,
    maxCallDepth: 4,
    maxMacroSteps: 10,
  });
  assert.deepEqual(limits, {
    wallTimeMs: 50,
    fuel: 12,
    maxMemoryBytes: 1024,
    maxInputBytes: 32,
    maxOutputBytes: 16,
    maxCallDepth: 4,
    maxMacroSteps: 10,
  });

  const clamped = normalizeLimits({
    wallTimeMs: 999999,
    fuel: 999999,
    maxMemoryBytes: 999999999,
    maxInputBytes: 999999,
    maxOutputBytes: 999999,
    maxCallDepth: 999999,
    maxMacroSteps: 999999,
  });
  assert.deepEqual(clamped, DEFAULT_LIMITS);
  assert.deepEqual(normalizeLimits({ wallTimeMs: -1, fuel: "many" }), DEFAULT_LIMITS);
});

test("readLimitsFromAttributes reads only positive integer limit attributes", () => {
  const values = new Map([
    ["timeout-ms", "125"],
    ["fuel", "42"],
    ["max-memory-bytes", "4096"],
    ["max-input-bytes", "64"],
    ["max-output-bytes", "12"],
    ["max-depth", "3"],
    ["max-macro-steps", "8"],
    ["format", "f.bv"],
  ]);
  const limits = readLimitsFromAttributes((name) => values.get(name) ?? null);
  assert.deepEqual(limits, {
    wallTimeMs: 125,
    fuel: 42,
    maxMemoryBytes: 4096,
    maxInputBytes: 64,
    maxOutputBytes: 12,
    maxCallDepth: 3,
    maxMacroSteps: 8,
  });

  const ignored = readLimitsFromAttributes((name) => (name === "fuel" ? "12px" : name === "max-depth" ? "0" : null));
  assert.deepEqual(ignored, DEFAULT_LIMITS);
});

test("format parsing stays explicit", () => {
  assert.equal(parseFormat("bv"), FORMATS.BV);
  assert.equal(parseFormat("f.bv"), FORMATS.FBV);
  assert.equal(parseFormat("BV"), null);
  assert.equal(parseFormat(".bv"), null);
  assert.equal(parseFormat("println!(\";\")"), null);
});

test("UTF-8 helpers detect unpaired surrogates and strict byte failures", () => {
  assert.equal(hasUnpairedSurrogate("plain \u{1f600}"), false);
  assert.equal(hasUnpairedSurrogate("\ud800"), true);
  assert.equal(hasUnpairedSurrogate("\udc00"), true);
  assert.equal(hasUnpairedSurrogate("ok \ud83d\ude00 ok"), false);

  const valid = decodeUtf8Strict(new TextEncoder().encode("Hello\n"));
  assert.deepEqual(valid, { valid: true, text: "Hello\n" });

  const invalid = decodeUtf8Strict(new Uint8Array([0x66, 0x6f, 0xff, 0x6f]));
  assert.equal(invalid.valid, false);
  assert.equal(invalid.text, "fo\ufffdo");
});

test("normalizeResult preserves diagnostic locations and flags invalid Unicode", () => {
  const result = normalizeResult({
    status: STATUS.COMPLETED,
    stdout: "\ud800",
    diagnostics: [
      { severity: "error", message: "bad terminator", line: 1, column: 24 },
      "plain issue",
      { severity: "warning", message: "missing column", line: 3 },
    ],
  });

  assert.equal(result.status, STATUS.INVALID_UTF8);
  assert.equal(result.stdout, "\ufffd");
  assert.match(result.notice, /invalid Unicode/);
  assert.deepEqual(result.diagnostics[0], {
    severity: "error",
    message: "bad terminator",
    line: 1,
    column: 24,
  });
  assert.equal(result.diagnostics[1].message, "plain issue");
  assert.equal(result.diagnostics[2].line, 3);
});

test("validateRunMessage validates protocol, request, format, and input caps", () => {
  const message = createRunMessage({
    requestId: "embed-1-run-1",
    source: "println!(\"Hello World\");",
    format: "bv",
    limits: { wallTimeMs: 100, maxInputBytes: 100 },
    kernelUrl: "https://docs.example/playground/kernel.wasm",
  });
  const valid = validateRunMessage(message);
  assert.equal(valid.ok, true);
  assert.equal(valid.value.requestId, "embed-1-run-1");
  assert.equal(valid.value.limits.wallTimeMs, 100);
  assert.equal(valid.value.kernelUrl, "https://docs.example/playground/kernel.wasm");

  assert.equal(validateRunMessage({ ...message, protocol: "wrong" }).ok, false);
  assert.equal(validateRunMessage({ ...message, type: "other" }).ok, false);
  assert.equal(validateRunMessage({ ...message, requestId: "" }).ok, false);
  assert.equal(validateRunMessage({ ...message, kernelUrl: 42 }).ok, false);
  assert.equal(
    validateRunMessage({
      ...message,
      request: { ...message.request, source: "\ud800" },
    }).status,
    STATUS.INVALID_UTF8,
  );
  const oversized = validateRunMessage({
    ...message,
    request: { ...message.request, source: "x".repeat(101) },
  });
  assert.equal(oversized.ok, false);
  assert.equal(oversized.status, STATUS.INVALID_REQUEST);
  assert.match(oversized.message, /input limit/);
});

test("worker result validation rejects malformed envelopes", () => {
  assert.equal(validateWorkerResult(null).ok, false);
  assert.equal(validateWorkerResult({ protocol: PROTOCOL, type: "result", requestId: "x" }).ok, false);
  const valid = validateWorkerResult({
    protocol: PROTOCOL,
    type: "result",
    requestId: "x",
    result: { status: STATUS.COMPLETED, stdout: "ok\n", diagnostics: [] },
  });
  assert.equal(valid.ok, true);
  assert.equal(valid.value.result.stdout, "ok\n");
});

test("status text, notices, and diagnostic formatting expose limits and locations", () => {
  const limits = { wallTimeMs: 125, fuel: 77, maxMemoryBytes: 2 * 1024 * 1024, maxOutputBytes: 99 };
  assert.equal(statusText(STATUS.TIMED_OUT, limits), "Timed out after 125 ms");
  assert.match(defaultNotice(STATUS.FUEL_EXHAUSTED, limits), /77 step fuel limit/);
  assert.match(defaultNotice(STATUS.MEMORY_LIMIT, limits), /2 MiB/);
  assert.match(defaultNotice(STATUS.OUTPUT_TRUNCATED, limits), /99 bytes/);

  assert.equal(statusText(STATUS.COMPILE_ERROR, limits), "Stopped: compile error");
  assert.equal(statusText(STATUS.CALL_DEPTH_EXHAUSTED, limits), "Stopped: call depth limit reached");
  assert.equal(statusText(STATUS.MACRO_BUDGET_EXHAUSTED, limits), "Stopped: macro budget reached");
  assert.equal(statusText(STATUS.INPUT_TOO_LARGE, limits), "Run rejected: input too large");
  assert.equal(statusText(STATUS.INVALID_INPUT, limits), "Run rejected: invalid input");
  assert.match(defaultNotice(STATUS.CALL_DEPTH_EXHAUSTED, limits), /call depth limit/);
  assert.match(defaultNotice(STATUS.MACRO_BUDGET_EXHAUSTED, limits), /macro step limit/);
  assert.match(defaultNotice(STATUS.INPUT_TOO_LARGE, limits), /input limit/);
  assert.match(defaultNotice(STATUS.INVALID_INPUT, limits), /invalid input/);

  assert.equal(
    formatDiagnostic(makeDiagnostic("error", "invalid expression", 1, 24)),
    "ERROR (line 1, column 24): invalid expression",
  );

  const diagnostics = diagnosticsForDisplay(
    { status: STATUS.FUEL_EXHAUSTED, stdout: "", diagnostics: [], notice: "" },
    limits,
  );
  assert.equal(diagnostics.length, 1);
  assert.match(diagnostics[0].message, /fuel limit/);
});
