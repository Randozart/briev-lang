export class FakeWorker {
  static instances = [];

  constructor(label = "worker") {
    this.label = label;
    this.listeners = new Map();
    this.messages = [];
    this.terminated = false;
    this.terminateCalls = 0;
    FakeWorker.instances.push(this);
  }

  addEventListener(type, listener) {
    const entries = this.listeners.get(type) ?? [];
    entries.push(listener);
    this.listeners.set(type, entries);
  }

  postMessage(message) {
    if (this.terminated) throw new Error("Cannot post to a terminated worker.");
    this.messages.push(structuredClone(message));
  }

  terminate() {
    this.terminated = true;
    this.terminateCalls += 1;
  }

  emit(type, event) {
    for (const listener of this.listeners.get(type) ?? []) listener(event);
  }

  emitMessage(data) {
    this.emit("message", { data: structuredClone(data) });
  }

  emitError(message = "worker load failed") {
    this.emit("error", { message });
  }

  emitMessageError() {
    this.emit("messageerror", {});
  }
}

export class FakeScheduler {
  nextId = 1;
  timers = new Map();

  setTimeout(callback, delay) {
    const id = this.nextId;
    this.nextId += 1;
    this.timers.set(id, { callback, delay });
    return id;
  }

  clearTimeout(id) {
    this.timers.delete(id);
  }

  fire(id) {
    const timer = this.timers.get(id);
    if (!timer) throw new Error(`Timer ${id} is not pending.`);
    this.timers.delete(id);
    timer.callback();
  }

  delays() {
    return [...this.timers.values()].map((timer) => timer.delay);
  }

  get size() {
    return this.timers.size;
  }
}

export function resultMessage(requestId, result) {
  return {
    protocol: "briev-playground/1",
    type: "result",
    requestId,
    result,
  };
}
