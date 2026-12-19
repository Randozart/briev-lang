import test from "node:test";
import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const playgroundDirectory = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const PRODUCTION_JS = [
  "embed.js",
  "protocol.js",
  "session.js",
  "worker.js",
  "worker-core.js",
  "kernel-adapter.js",
];

const FORBIDDEN_PATTERNS = [
  [/\binnerHTML\b/, "innerHTML"],
  [/\bouterHTML\b/, "outerHTML"],
  [/\binsertAdjacentHTML\b/, "insertAdjacentHTML"],
  [/\bdocument\.write\b/, "document.write"],
  [/\beval\s*\(/, "eval("],
  [/\bnew\s+Function\b/, "new Function"],
  [/\bSharedArrayBuffer\b/, "SharedArrayBuffer"],
  [/\blocalStorage\b/, "localStorage"],
  [/\bsessionStorage\b/, "sessionStorage"],
  [/\bdocument\.cookie\b/, "document.cookie"],
  [/\bwindow\.location\b/, "window.location"],
  [/\blocation\.(?:search|hash)\b/, "location query/hash"],
  [/\bdocument\.(?:URL|referrer)\b/, "document URL data"],
  [/\bimportScripts\b/, "importScripts"],
];

test("production playground assets avoid DOM injection, eval, host storage, shared memory, and page-data reads", async () => {
  assert.ok(PRODUCTION_JS.length >= 6, "positive floor: production file list is not empty");
  const files = [];
  for (const fileName of PRODUCTION_JS) {
    const content = await readFile(path.join(playgroundDirectory, fileName), "utf8");
    assert.ok(content.length > 100, `${fileName} has substantive content`);
    files.push({ fileName, content });
  }

  let scanned = 0;
  for (const { fileName, content } of files) {
    scanned += 1;
    for (const [pattern, label] of FORBIDDEN_PATTERNS) {
      assert.equal(pattern.test(content), false, `${fileName} must not contain ${label}`);
    }
  }
  assert.equal(scanned, PRODUCTION_JS.length, "positive floor: every production JS file was scanned");

  const embed = files.find((file) => file.fileName === "embed.js").content;
  assert.equal(/\bwindow\./.test(embed), false, "embed.js does not read window globals");
  assert.equal(/\blocation\./.test(embed), false, "embed.js does not read page location state");
  assert.equal(/\bdocument\./.test(embed), false, "embed.js uses its ownerDocument instead of the global document");
  assert.match(embed, /\.textContent\s*=\s*result\.stdout/, "stdout is assigned through textContent");
  assert.match(embed, /briev-playground__diagnostic/, "diagnostics render as text nodes in the shadow DOM");

  const workerCore = files.find((file) => file.fileName === "worker-core.js").content;
  assert.match(workerCore, /WebAssembly\.instantiate\(module,\s*\{\}\)/, "kernel instantiation uses an empty import object");
});

test("browser fixtures provide two independent embeds and a no-kernel fallback page", async () => {
  const fixturesDirectory = path.join(playgroundDirectory, "tests", "fixtures");
  const fixtureNames = await readdir(fixturesDirectory);
  assert.ok(fixtureNames.includes("two-embeds.html"), "two-embed fixture exists");
  assert.ok(fixtureNames.includes("fallback.html"), "fallback fixture exists");
  assert.ok(fixtureNames.includes("mock-worker.js"), "protocol-compatible mock worker exists");

  const twoEmbeds = await readFile(path.join(fixturesDirectory, "two-embeds.html"), "utf8");
  assert.equal((twoEmbeds.match(/<briev-playground\b/g) ?? []).length, 2, "fixture contains exactly two embeds");
  assert.match(twoEmbeds, /<pre><code>/);
  assert.equal(/<script(?![^>]*\bsrc=)[^>]*>/i.test(twoEmbeds), false, "fixture uses external module scripts under CSP");

  const fallback = await readFile(path.join(fixturesDirectory, "fallback.html"), "utf8");
  assert.equal((fallback.match(/<briev-playground\b/g) ?? []).length, 2, "fallback fixture contains both format examples");
});
