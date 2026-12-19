import test from "node:test";
import assert from "node:assert/strict";

import { PlaygroundSession } from "../session.js";
import { DEFAULT_LIMITS, PROTOCOL, STATUS } from "../protocol.js";
import { FakeScheduler, FakeWorker, resultMessage } from "./helpers.mjs";

function makeHarness(overrides = {}) {
  const scheduler = new FakeScheduler();
  const workers = [];
  const changes = [];
  const settled = [];
  const session = new PlaygroundSession({
    createWorker: () => {
      const worker = new FakeWorker(`worker-${workers.length + 1}`);
      workers.push(worker);
      return worker;
    },
    kernelUrl: "https://docs.example/playground/kernel.wasm",
    limits: { ...DEFAULT_LIMITS, wallTimeMs: 500 },
    setTimeout: scheduler.setTimeout.bind(scheduler),
    clearTimeout: scheduler.clearTimeout.bind(scheduler),
    onChange: (event) => changes.push(event),
    onSettled: (event) => settled.push(event),
    requestPrefix: "embed-one",
    ...overrides,
  });
  return { session, scheduler, workers, changes, settled };
}

test("Run creates a fresh worker, posts a structured request, and terminates on result", () => {
  const { session, scheduler, workers, changes, settled } = makeHarness();
  const outcome = session.start({
    source: "println!(\"Hello World\");",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, wallTimeMs: 125, maxInputBytes: 4096 },
  });

  assert.equal(outcome.accepted, true);
  assert.equal(session.busy, true);
  assert.equal(workers.length, 1);
  assert.equal(workers[0].messages.length, 1);
  assert.equal(changes.length, 1);
  assert.equal(changes[0].state, "running");
  assert.deepEqual(scheduler.delays(), [125]);

  const request = workers[0].messages[0];
  assert.equal(request.protocol, PROTOCOL);
  assert.equal(request.type, "run");
  assert.equal(request.requestId, outcome.requestId);
  assert.equal(request.kernelUrl, "https://docs.example/playground/kernel.wasm");
  assert.equal(request.request.source, "println!(\"Hello World\");");
  assert.equal(request.request.format, "bv");
  assert.equal(request.request.limits.wallTimeMs, 125);
  assert.equal(request.request.limits.fuel, DEFAULT_LIMITS.fuel);

  workers[0].emitMessage(resultMessage(outcome.requestId, {
    status: STATUS.COMPLETED,
    stdout: "Hello World\n",
    diagnostics: [],
  }));

  assert.equal(settled.length, 1);
  assert.equal(settled[0].result.status, STATUS.COMPLETED);
  assert.equal(settled[0].result.stdout, "Hello World\n");
  assert.equal(workers[0].terminated, true);
  assert.equal(workers[0].terminateCalls, 1);
  assert.equal(session.busy, false);
  assert.equal(scheduler.size, 0);

  const second = session.start({ source: "println!(\"next\");", format: "bv" });
  assert.equal(second.accepted, true);
  assert.equal(workers.length, 2);
  assert.notEqual(second.requestId, outcome.requestId);
  assert.equal(workers[1].messages[0].requestId, second.requestId);
});

test("Stop terminates only the target embed and leaves another session running", () => {
  const first = makeHarness({ requestPrefix: "embed-one" });
  const second = makeHarness({ requestPrefix: "embed-two" });

  const firstRun = first.session.start({ source: "println!(\"one\");", format: "bv" });
  const secondRun = second.session.start({ source: "println!(\"two\");", format: "bv" });
  assert.equal(firstRun.accepted, true);
  assert.equal(secondRun.accepted, true);

  assert.equal(first.session.stop(), true);
  assert.equal(first.workers[0].terminated, true);
  assert.equal(first.settled.at(-1).result.status, STATUS.STOPPED);
  assert.equal(second.workers[0].terminated, false);
  assert.equal(second.session.busy, true);

  second.workers[0].emitMessage(resultMessage(secondRun.requestId, {
    status: STATUS.COMPLETED,
    stdout: "two\n",
    diagnostics: [],
  }));
  assert.equal(second.settled[0].result.stdout, "two\n");
  assert.equal(second.workers[0].terminated, true);
});

test("wall-clock timeout terminates the worker and late messages are discarded", () => {
  const { session, scheduler, workers, settled } = makeHarness();
  const outcome = session.start({
    source: "println!(\"hang\");",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, wallTimeMs: 37 },
  });

  assert.equal(scheduler.size, 1);
  scheduler.fire(1);
  assert.equal(settled.length, 1);
  assert.equal(settled[0].result.status, STATUS.TIMED_OUT);
  assert.equal(workers[0].terminated, true);
  assert.equal(session.busy, false);

  workers[0].emitMessage(resultMessage(outcome.requestId, {
    status: STATUS.COMPLETED,
    stdout: "late result",
    diagnostics: [],
  }));
  assert.equal(settled.length, 1);

  const next = session.start({ source: "println!(\"ok\");", format: "bv" });
  assert.equal(next.accepted, true);
  assert.equal(workers.length, 2);
});

test("cancel for Reset invalidates a run without emitting a settlement", () => {
  const { session, scheduler, workers, settled } = makeHarness();
  const outcome = session.start({ source: "println!(\"stop\");", format: "bv" });
  assert.equal(session.cancel(), true);
  assert.equal(workers[0].terminated, true);
  assert.equal(session.busy, false);
  assert.equal(scheduler.size, 0);

  workers[0].emitMessage(resultMessage(outcome.requestId, {
    status: STATUS.COMPLETED,
    stdout: "stale",
    diagnostics: [],
  }));
  assert.equal(settled.length, 0);

  const next = session.start({ source: "println!(\"fresh\");", format: "bv" });
  assert.equal(next.accepted, true);
  assert.equal(workers.length, 2);
});

test("input validation rejects bad format, invalid UTF-8, and oversized source without creating a worker", () => {
  const { session, workers, settled } = makeHarness();
  const badFormat = session.start({ source: "println!(\"x\");", format: "txt" });
  assert.equal(badFormat.accepted, false);
  assert.equal(badFormat.result.status, STATUS.INVALID_REQUEST);

  const badUtf8 = session.start({ source: "\ud800", format: "bv" });
  assert.equal(badUtf8.accepted, false);
  assert.equal(badUtf8.result.status, STATUS.INVALID_UTF8);

  const tooLarge = session.start({
    source: "123456",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, maxInputBytes: 5 },
  });
  assert.equal(tooLarge.accepted, false);
  assert.equal(tooLarge.result.status, STATUS.INVALID_REQUEST);

  assert.equal(workers.length, 0);
  assert.equal(settled.length, 0);

  const exact = session.start({
    source: "12345",
    format: "bv",
    limits: { ...DEFAULT_LIMITS, maxInputBytes: 5 },
  });
  assert.equal(exact.accepted, true);
  assert.equal(workers.length, 1);
});

test("a second concurrent Run in the same embed is refused", () => {
  const { session, workers } = makeHarness();
  const first = session.start({ source: "println!(\"first\");", format: "bv" });
  const second = session.start({ source: "println!(\"second\");", format: "bv" });
  assert.equal(first.accepted, true);
  assert.equal(second.accepted, false);
  assert.equal(second.result.status, STATUS.INVALID_REQUEST);
  assert.equal(workers.length, 1);
  assert.equal(session.busy, true);
});

test("worker error, messageerror, malformed results, and mismatched ids become visible errors", () => {
  const { session, workers, settled } = makeHarness();

  session.start({ source: "println!(\"a\");", format: "bv" });
  workers[0].emitError("script load failed");
  assert.equal(settled[0].result.status, STATUS.LOAD_FAILED);
  assert.match(settled[0].result.diagnostics[0].message, /script load failed/);
  assert.equal(workers[0].terminated, true);

  const second = session.start({ source: "println!(\"b\");", format: "bv" });
  workers[1].emitMessageError();
  assert.equal(settled[1].result.status, STATUS.RUNTIME_ERROR);
  assert.equal(workers[1].terminated, true);

  const third = session.start({ source: "println!(\"c\");", format: "bv" });
  workers[2].emitMessage({ protocol: PROTOCOL, type: "result", requestId: third.requestId, result: null });
  assert.equal(settled[2].result.status, STATUS.RUNTIME_ERROR);
  assert.equal(workers[2].terminated, true);

  const fourth = session.start({ source: "println!(\"d\");", format: "bv" });
  workers[3].emitMessage(resultMessage("different-request", {
    status: STATUS.COMPLETED,
    stdout: "wrong",
    diagnostics: [],
  }));
  assert.equal(settled[3].result.status, STATUS.RUNTIME_ERROR);
  assert.match(settled[3].result.diagnostics[0].message, /different run/);
  assert.equal(workers[3].terminated, true);
  assert.notEqual(fourth.requestId, "different-request");
});

test("result diagnostics retain line and column fields through settlement", () => {
  const { session, workers, settled } = makeHarness();
  const outcome = session.start({ source: "println!(\"x\");", format: "f.bv" });
  workers[0].emitMessage(resultMessage(outcome.requestId, {
    status: STATUS.DENIED,
    stdout: "",
    diagnostics: [{ severity: "error", message: "forbidden operation", line: 2, column: 7 }],
  }));

  const diagnostic = settled[0].result.diagnostics[0];
  assert.equal(diagnostic.line, 2);
  assert.equal(diagnostic.column, 7);
});
