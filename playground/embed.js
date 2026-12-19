/**
 * Progressive-enhancement controller for <briev-playground> embeds.
 *
 * No worker, WASM kernel, or user program is executed on page load. The
 * authored <pre><code> fallback stays in the element's light DOM; on upgrade,
 * this module attaches an open shadow root with native controls and a
 * per-instance session. The first Run creates the embed's first worker.
 */

import {
  diagnosticsForDisplay,
  formatDiagnostic,
  normalizeResult,
  parseFormat,
  readLimitsFromAttributes,
  statusText,
} from "./protocol.js";
import { PlaygroundSession } from "./session.js";

export const TAG_NAME = "briev-playground";

const MODULE_URL = import.meta.url;
const STYLESHEET_URL = new URL("./playground.css", MODULE_URL).href;
const DEFAULT_WORKER_URL = new URL("./worker.js", MODULE_URL).href;
const DEFAULT_KERNEL_URL = new URL("./briev_playground_kernel.wasm", MODULE_URL).href;

let playgroundAssets = Object.freeze({
  workerUrl: DEFAULT_WORKER_URL,
  kernelUrl: DEFAULT_KERNEL_URL,
});

export function getPlaygroundAssets() {
  return { ...playgroundAssets };
}

function sameOriginAssetUrl(value, fieldName) {
  if (typeof value !== "string" || value.length === 0) {
    throw new TypeError(`${fieldName} must be a non-empty URL string.`);
  }
  const resolved = new URL(value, MODULE_URL);
  if (resolved.protocol !== "http:" && resolved.protocol !== "https:") {
    throw new TypeError(`${fieldName} must use http(s).`);
  }
  const moduleUrl = new URL(MODULE_URL);
  if ((moduleUrl.protocol === "http:" || moduleUrl.protocol === "https:") && resolved.origin !== moduleUrl.origin) {
    throw new TypeError(`${fieldName} must be same-origin with embed.js.`);
  }
  return resolved.href;
}

/**
 * Configure same-origin asset locations for a split static deployment. Call
 * before the first Run; assets default to siblings of embed.js.
 */
export function configurePlayground(options = {}) {
  const next = { ...playgroundAssets };
  if (options.workerUrl !== undefined) {
    next.workerUrl = sameOriginAssetUrl(options.workerUrl, "workerUrl");
  }
  if (options.kernelUrl !== undefined) {
    next.kernelUrl = sameOriginAssetUrl(options.kernelUrl, "kernelUrl");
  }
  playgroundAssets = Object.freeze(next);
  return getPlaygroundAssets();
}

export function extractAuthoredSource(element) {
  const code = element.querySelector("pre code");
  if (code) return code.textContent ?? "";
  const pre = element.querySelector("pre");
  if (pre) return pre.textContent ?? "";
  return "";
}

function createElement(doc, tagName, className, text) {
  const element = doc.createElement(tagName);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

function createButton(doc, id, label, action, controls) {
  const button = createElement(doc, "button", "briev-playground__button", label);
  button.type = "button";
  button.id = id;
  button.dataset.action = action;
  button.setAttribute("aria-controls", controls);
  return button;
}

const HTMLElementBase = typeof HTMLElement === "undefined" ? class {} : HTMLElement;
let nextInstanceNumber = 0;

export class BrievPlaygroundElement extends HTMLElementBase {
  #authoredSource = "";
  #instancePrefix = "";
  #shadow = null;
  #root = null;
  #editor = null;
  #runButton = null;
  #stopButton = null;
  #resetButton = null;
  #status = null;
  #output = null;
  #diagnostics = null;
  #session = null;

  connectedCallback() {
    if (this.#shadow) return;
    this.#authoredSource = extractAuthoredSource(this);
    this.#instancePrefix = `briev-playground-${++nextInstanceNumber}`;
    this.#buildUi();
    this.#session = new PlaygroundSession({
      requestPrefix: this.#instancePrefix,
      createWorker: () => {
        const { workerUrl } = getPlaygroundAssets();
        return new Worker(workerUrl, {
          type: "module",
          name: `${this.#instancePrefix}-worker`,
        });
      },
      onChange: () => this.#onRunning(),
      onSettled: ({ result }) => this.#renderResult(result),
    });
    this.#renderIdle();
  }

  #buildUi() {
    const doc = this.ownerDocument;
    const shadow = this.attachShadow({ mode: "open" });
    const wrapper = createElement(doc, "div", "briev-playground");
    wrapper.setAttribute("role", "group");
    wrapper.setAttribute("aria-label", "Briev playground");

    const stylesheet = doc.createElement("link");
    stylesheet.rel = "stylesheet";
    stylesheet.href = STYLESHEET_URL;
    shadow.append(stylesheet);

    const sourceLabel = createElement(doc, "label", "briev-playground__label", "Source");
    sourceLabel.htmlFor = `${this.#instancePrefix}-source`;

    const editor = createElement(doc, "textarea", "briev-playground__editor");
    editor.id = `${this.#instancePrefix}-source`;
    editor.value = this.#authoredSource;
    editor.rows = 8;
    editor.wrap = "off";
    editor.spellcheck = false;
    editor.autocomplete = "off";
    editor.autocapitalize = "off";
    editor.setAttribute("aria-describedby", `${this.#instancePrefix}-status ${this.#instancePrefix}-diagnostics`);

    const controls = createElement(doc, "div", "briev-playground__controls");
    controls.setAttribute("role", "group");
    controls.setAttribute("aria-label", "Program controls");

    const controlsTarget = `${this.#instancePrefix}-output ${this.#instancePrefix}-diagnostics ${this.#instancePrefix}-status`;
    const runButton = createButton(doc, `${this.#instancePrefix}-run`, "Run", "run", controlsTarget);
    const stopButton = createButton(doc, `${this.#instancePrefix}-stop`, "Stop", "stop", controlsTarget);
    const resetButton = createButton(doc, `${this.#instancePrefix}-reset`, "Reset", "reset", controlsTarget);
    runButton.addEventListener("click", () => this.#run());
    stopButton.addEventListener("click", () => this.#stop());
    resetButton.addEventListener("click", () => this.#reset());
    controls.append(runButton, stopButton, resetButton);

    const status = createElement(doc, "p", "briev-playground__status", "Ready");
    status.id = `${this.#instancePrefix}-status`;
    status.setAttribute("role", "status");
    status.setAttribute("aria-live", "polite");
    status.setAttribute("aria-atomic", "true");

    const outputSection = createElement(doc, "section", "briev-playground__section");
    const outputLabel = createElement(doc, "p", "briev-playground__section-label", "Output");
    outputLabel.id = `${this.#instancePrefix}-output-label`;
    const output = createElement(doc, "pre", "briev-playground__output");
    output.id = `${this.#instancePrefix}-output`;
    output.tabIndex = 0;
    output.setAttribute("role", "region");
    output.setAttribute("aria-labelledby", outputLabel.id);
    outputSection.setAttribute("aria-labelledby", outputLabel.id);
    outputSection.append(outputLabel, output);

    const diagnosticsSection = createElement(doc, "section", "briev-playground__section");
    const diagnosticsLabel = createElement(doc, "p", "briev-playground__section-label", "Diagnostics");
    diagnosticsLabel.id = `${this.#instancePrefix}-diagnostics-label`;
    const diagnostics = createElement(doc, "div", "briev-playground__diagnostics");
    diagnostics.id = `${this.#instancePrefix}-diagnostics`;
    diagnostics.setAttribute("role", "region");
    diagnostics.setAttribute("aria-labelledby", diagnosticsLabel.id);
    diagnostics.setAttribute("aria-live", "polite");
    diagnostics.setAttribute("aria-atomic", "true");
    diagnosticsSection.setAttribute("aria-labelledby", diagnosticsLabel.id);
    diagnosticsSection.append(diagnosticsLabel, diagnostics);

    wrapper.append(sourceLabel, editor, controls, status, outputSection, diagnosticsSection);
    shadow.append(wrapper);

    this.#shadow = shadow;
    this.#root = wrapper;
    this.#editor = editor;
    this.#runButton = runButton;
    this.#stopButton = stopButton;
    this.#resetButton = resetButton;
    this.#status = status;
    this.#output = output;
    this.#diagnostics = diagnostics;
  }

  #readLimits() {
    return readLimitsFromAttributes((name) => this.getAttribute(name));
  }

  #run() {
    if (!this.#session || this.#session.busy) return;
    const limits = this.#readLimits();
    const format = parseFormat(this.getAttribute("format"));
    const outcome = this.#session.start({
      source: this.#editor.value,
      format,
      limits,
      kernelUrl: getPlaygroundAssets().kernelUrl,
    });
    if (!outcome.accepted) this.#renderResult(outcome.result);
  }

  #stop() {
    if (!this.#session) return;
    this.#session.stop();
  }

  #reset() {
    if (this.#session) this.#session.cancel();
    this.#editor.value = this.#authoredSource;
    this.#output.textContent = "";
    this.#diagnostics.replaceChildren();
    this.#status.textContent = "Ready";
    this.#setBusy(false);
  }

  #onRunning() {
    this.#setBusy(true);
    this.#output.textContent = "";
    this.#diagnostics.replaceChildren();
    this.#status.textContent = "Running\u2026";
  }

  #renderIdle() {
    this.#setBusy(false);
    this.#status.textContent = "Ready";
  }

  #renderResult(rawResult) {
    const result = normalizeResult(rawResult);
    const limits = this.#readLimits();
    const diagnostics = diagnosticsForDisplay(result, limits);
    const diagnosticElements = diagnostics.map((diagnostic) => {
      const item = createElement(
        this.ownerDocument,
        "p",
        `briev-playground__diagnostic briev-playground__diagnostic--${diagnostic.severity}`,
        formatDiagnostic(diagnostic),
      );
      return item;
    });

    this.#setBusy(false);
    this.#output.textContent = result.stdout;
    this.#diagnostics.replaceChildren(...diagnosticElements);
    this.#status.textContent = statusText(result.status, limits);
  }

  #setBusy(busy) {
    this.#root.setAttribute("aria-busy", busy ? "true" : "false");
    this.#runButton.disabled = busy;
    this.#stopButton.disabled = !busy;
    this.#resetButton.disabled = false;
  }
}

if (typeof customElements !== "undefined" && !customElements.get(TAG_NAME)) {
  customElements.define(TAG_NAME, BrievPlaygroundElement);
}
