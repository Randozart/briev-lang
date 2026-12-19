/**
 * Pure run-session state machine for one playground embed.
 *
 * The session owns worker lifetime, request ids, the wall-clock backstop, and
 * result validation. It has no DOM dependency: the custom element supplies
 * worker creation and (for tests) timer functions.
 */

import {
  DEFAULT_LIMITS,
  STATUS,
  createRunMessage,
  errorMessage,
  makeDiagnostic,
  makeResult,
  normalizeLimits,
  validateEmbedInput,
  validateWorkerResult,
} from "./protocol.js";

export class PlaygroundSession {
  #createWorker;
  #kernelUrl;
  #limits;
  #setTimeout;
  #clearTimeout;
  #onChange;
  #onSettled;
  #requestPrefix;
  #worker = null;
  #timer = null;
  #runSequence = 0;
  #active = null;

  constructor(options = {}) {
    if (typeof options.createWorker !== "function") {
      throw new TypeError("PlaygroundSession requires a createWorker function.");
    }
    this.#createWorker = options.createWorker;
    this.#kernelUrl = typeof options.kernelUrl === "string" ? options.kernelUrl : undefined;
    this.#limits = normalizeLimits(options.limits ?? DEFAULT_LIMITS);
    this.#setTimeout = options.setTimeout ?? ((callback, delay) => setTimeout(callback, delay));
    this.#clearTimeout = options.clearTimeout ?? ((timer) => clearTimeout(timer));
    this.#onChange = options.onChange ?? (() => {});
    this.#onSettled = options.onSettled ?? (() => {});
    this.#requestPrefix = options.requestPrefix ?? "briev-playground";
  }

  get busy() {
    return this.#active !== null;
  }

  get limits() {
    return this.#limits;
  }

  setLimits(limits) {
    if (this.busy) return false;
    this.#limits = normalizeLimits(limits);
    return true;
  }

  start({ source, format, limits = this.#limits, kernelUrl = this.#kernelUrl }) {
    if (this.busy) {
      return {
        accepted: false,
        result: makeResult(STATUS.INVALID_REQUEST, [
          makeDiagnostic("error", "A run is already in progress for this playground."),
        ]),
      };
    }

    const runLimits = normalizeLimits(limits);
    const input = validateEmbedInput({ source, format, limits: runLimits });
    if (!input.ok) {
      return {
        accepted: false,
        result: makeResult(input.status, [makeDiagnostic("error", input.message)]),
      };
    }

    let worker;
    try {
      worker = this.#createWorker();
    } catch (error) {
      return {
        accepted: false,
        result: makeResult(STATUS.LOAD_FAILED, [
          makeDiagnostic("error", `Could not start the playground worker: ${errorMessage(error)}`),
        ]),
      };
    }

    const runId = ++this.#runSequence;
    const requestId = `${this.#requestPrefix}-run-${runId}`;
    this.#active = { runId, requestId, limits: runLimits };
    this.#worker = worker;
    this.#onChange({ state: "running", runId, requestId, limits: runLimits });

    try {
      this.#timer = this.#setTimeout(() => {
        if (!this.#isCurrent(runId)) return;
        this.#finish(
          runId,
          makeResult(STATUS.TIMED_OUT, [], `Execution exceeded the ${runLimits.wallTimeMs} ms wall-clock limit.`),
          { requestId },
        );
      }, runLimits.wallTimeMs);

      worker.addEventListener("message", (event) => this.#handleMessage(runId, event));
      worker.addEventListener("messageerror", () => {
        if (!this.#isCurrent(runId)) return;
        this.#finish(
          runId,
          makeResult(STATUS.RUNTIME_ERROR, [
            makeDiagnostic("error", "The playground worker returned a message that could not be copied."),
          ]),
          { requestId },
        );
      });
      worker.addEventListener("error", (event) => {
        if (!this.#isCurrent(runId)) return;
        const detail = event && typeof event.message === "string" && event.message.length > 0
          ? `: ${event.message}`
          : ".";
        this.#finish(
          runId,
          makeResult(STATUS.LOAD_FAILED, [
            makeDiagnostic("error", `Could not load or run the playground worker${detail}`),
          ]),
          { requestId },
        );
      });

      const message = createRunMessage({
        requestId,
        source,
        format,
        limits: runLimits,
        kernelUrl,
      });
      worker.postMessage(message);
    } catch (error) {
      this.#finish(
        runId,
        makeResult(STATUS.LOAD_FAILED, [
          makeDiagnostic("error", `Could not start the playground run: ${errorMessage(error)}`),
        ]),
        { requestId },
      );
    }

    return { accepted: true, runId, requestId };
  }

  stop() {
    if (!this.#active) return false;
    const { runId, requestId } = this.#active;
    this.#finish(runId, makeResult(STATUS.STOPPED, [], "Stopped by the user."), { requestId });
    return true;
  }

  /**
   * Reset uses cancel: tear down the active worker and invalidate its result
   * without invoking onSettled, so a late message cannot repaint reset UI.
   */
  cancel() {
    if (!this.#active) return false;
    this.#active = null;
    this.#runSequence += 1;
    this.#clearTimer();
    this.#terminateWorker();
    return true;
  }

  #isCurrent(runId) {
    return this.#active !== null && this.#active.runId === runId;
  }

  #handleMessage(runId, event) {
    if (!this.#isCurrent(runId)) return;
    const active = this.#active;
    const validation = validateWorkerResult(event?.data);
    if (!validation.ok) {
      this.#finish(
        runId,
        makeResult(STATUS.RUNTIME_ERROR, [makeDiagnostic("error", validation.message)]),
        { requestId: active.requestId },
      );
      return;
    }
    if (validation.value.requestId !== active.requestId) {
      this.#finish(
        runId,
        makeResult(STATUS.RUNTIME_ERROR, [
          makeDiagnostic("error", "The playground worker returned a result for a different run."),
        ]),
        { requestId: active.requestId },
      );
      return;
    }
    this.#finish(runId, validation.value.result, { requestId: active.requestId });
  }

  #finish(runId, result, { requestId }) {
    if (!this.#isCurrent(runId)) return;
    this.#active = null;
    this.#runSequence += 1;
    this.#clearTimer();
    this.#terminateWorker();
    this.#onSettled({ result, requestId });
  }

  #clearTimer() {
    if (this.#timer === null) return;
    this.#clearTimeout(this.#timer);
    this.#timer = null;
  }

  #terminateWorker() {
    if (!this.#worker) return;
    const worker = this.#worker;
    this.#worker = null;
    try {
      worker.terminate();
    } catch {
      // Termination is best-effort after the worker has already failed.
    }
  }
}
