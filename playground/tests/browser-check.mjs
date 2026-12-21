/**
 * Real-browser qualification for the Briev playground controller.
 *
 * Requires Playwright and a Chromium executable. Set PLAYWRIGHT_MODULE_PATH to
 * a Playwright package directory when it is not resolvable from this worktree,
 * and CHROMIUM_EXECUTABLE when Playwright's bundled browser is unavailable.
 * Success-path UI coverage uses a deterministic mock worker fixture; a second
 * fixture configures a missing kernel to exercise the real worker's failed-load
 * path. When the built WASM artifact is present, a third fixture runs the real
 * worker and kernel adapter end to end under the same strict CSP.
 */

import assert from "node:assert/strict";
import { createServer } from "node:http";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const scriptDirectory = path.dirname(fileURLToPath(import.meta.url));
const repositoryRoot = path.resolve(scriptDirectory, "../..");
const KERNEL_ARTIFACT = process.env.BRIEV_PLAYGROUND_KERNEL_WASM
  ? path.resolve(process.env.BRIEV_PLAYGROUND_KERNEL_WASM)
  : path.resolve(repositoryRoot, "target/wasm32-unknown-unknown/release/briev_playground_kernel.wasm");
const realKernelAvailable = existsSync(KERNEL_ARTIFACT);

const CSP = [
  "default-src 'self'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "worker-src 'self'",
  "connect-src 'self'",
  "style-src 'self'",
  "img-src 'none'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join("; ");

const MIME_TYPES = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".mjs", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json; charset=utf-8"],
  [".wasm", "application/wasm"],
]);

function loadPlaywright() {
  try {
    if (process.env.PLAYWRIGHT_MODULE_PATH) {
      return require(path.resolve(process.env.PLAYWRIGHT_MODULE_PATH));
    }
    return require("playwright");
  } catch (error) {
    console.error("SKIP: Playwright is not installed; browser qualification was not run.");
    console.error(String(error && error.message ? error.message : error));
    process.exit(2);
  }
}

function startStaticServer(requestedPaths) {
  const server = createServer(async (request, response) => {
    const requestUrl = new URL(request.url, "http://127.0.0.1");
    const pathname = decodeURIComponent(requestUrl.pathname);
    requestedPaths.push(pathname);

    if (pathname === "/favicon.ico") {
      response.writeHead(204);
      response.end();
      return;
    }

    if (pathname === "/playground/briev_playground_kernel.wasm") {
      if (realKernelAvailable) {
        const body = await readFile(KERNEL_ARTIFACT);
        response.writeHead(200, {
          "content-type": "application/wasm",
          "content-security-policy": CSP,
          "cache-control": "no-store",
        });
        response.end(body);
      } else {
        response.writeHead(404, {
          "content-type": "text/plain; charset=utf-8",
          "content-security-policy": CSP,
          "cache-control": "no-store",
        });
        response.end("real kernel artifact not built");
      }
      return;
    }

    const relative = pathname.replace(/^\/+/, "");
    const absolute = path.resolve(repositoryRoot, relative);
    if (absolute !== repositoryRoot && !absolute.startsWith(repositoryRoot + path.sep)) {
      response.writeHead(403);
      response.end("forbidden");
      return;
    }

    try {
      const body = await readFile(absolute);
      response.writeHead(200, {
        "content-type": MIME_TYPES.get(path.extname(absolute)) ?? "application/octet-stream",
        "content-security-policy": CSP,
        "cache-control": "no-store",
      });
      response.end(body);
    } catch {
      response.writeHead(404, {
        "content-type": "text/plain; charset=utf-8",
        "content-security-policy": CSP,
        "cache-control": "no-store",
      });
      response.end("not found");
    }
  });

  return new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => resolve(server));
  });
}

async function main() {
  const { chromium } = loadPlaywright();
  const requestedPaths = [];
  const server = await startStaticServer(requestedPaths);
  const address = server.address();
  const baseUrl = `http://127.0.0.1:${address.port}`;

  let browser;
  try {
    browser = await chromium.launch({
      headless: true,
      executablePath: process.env.CHROMIUM_EXECUTABLE || undefined,
    });
  } catch (error) {
    console.error("SKIP: Chromium could not be launched; browser qualification was not run.");
    console.error(String(error && error.message ? error.message : error));
    server.close();
    process.exit(2);
  }

  let checks = 0;
  function check(condition, message) {
    checks += 1;
    assert.ok(condition, message);
  }
  function checkEqual(actual, expected, message) {
    checks += 1;
    assert.deepEqual(actual, expected, message);
  }

  async function statusText(embed) {
    return embed.locator(".briev-playground__status").textContent();
  }

  async function clickAction(embed, action) {
    await embed.locator(`button[data-action="${action}"]`).click();
  }

  async function waitStatus(embed, text, timeout = 5000) {
    await embed.locator(".briev-playground__status", { hasText: text }).waitFor({ state: "visible", timeout });
  }

  try {
    const page = await browser.newPage();
    const pageErrors = [];
    page.on("pageerror", (error) => pageErrors.push(`pageerror: ${error.message}`));
    page.on("console", (message) => {
      if (message.type() === "error") pageErrors.push(`console: ${message.text()}`);
    });

    const mainRequestStart = requestedPaths.length;
    await page.goto(`${baseUrl}/playground/tests/fixtures/two-embeds.html`, { waitUntil: "networkidle" });

    const one = page.locator("#one");
    const two = page.locator("#two");
    await one.locator("textarea").waitFor({ state: "visible" });
    await two.locator("textarea").waitFor({ state: "visible" });

    checkEqual(
      await page.evaluate(() => document.querySelector("#one pre code").textContent),
      'println!("first");',
      "authored bv fallback remains in light DOM",
    );
    checkEqual(
      await page.evaluate(() => document.querySelector("#two pre code").textContent),
      'println!("second")',
      "authored f.bv fallback remains in light DOM",
    );
    checkEqual(await one.locator("textarea").inputValue(), 'println!("first");', "bv editor initialized from fallback");
    checkEqual(await two.locator("textarea").inputValue(), 'println!("second")', "f.bv editor initialized from fallback");
    checkEqual(await statusText(one), "Ready", "initial status is Ready");
    checkEqual(await statusText(two), "Ready", "second embed initial status is Ready");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "", "initial output is empty");
    checkEqual(await one.locator(".briev-playground__diagnostics").textContent(), "", "initial diagnostics are empty");
    check(await one.locator('button[data-action="run"]').isEnabled(), "Run is enabled initially");
    check(!(await one.locator('button[data-action="stop"]').isEnabled()), "Stop is disabled initially");

    const instanceInfo = await page.evaluate(() => ["one", "two"].map((id) => {
      const root = document.getElementById(id).shadowRoot;
      const textarea = root.querySelector("textarea");
      const label = root.querySelector("label");
      return {
        textareaId: textarea.id,
        labelFor: label.htmlFor,
        outputId: root.querySelector(".briev-playground__output").id,
        statusId: root.querySelector(".briev-playground__status").id,
        diagnosticsId: root.querySelector(".briev-playground__diagnostics").id,
      };
    }));
    check(instanceInfo[0].textareaId.length > 0 && instanceInfo[0].textareaId !== instanceInfo[1].textareaId, "textarea ids are instance-local and distinct");
    check(instanceInfo[0].labelFor === instanceInfo[0].textareaId, "source label points at its own textarea");
    check(instanceInfo[0].outputId !== instanceInfo[1].outputId, "output ids are instance-local and distinct");
    check(instanceInfo[0].statusId !== instanceInfo[1].statusId, "status ids are instance-local and distinct");
    check(instanceInfo[0].diagnosticsId !== instanceInfo[1].diagnosticsId, "diagnostics ids are instance-local and distinct");

    const focusInfo = await page.evaluate(() => ({
      bodyFocused: document.activeElement === document.body,
      oneShadow: document.getElementById("one").shadowRoot.activeElement !== null,
      twoShadow: document.getElementById("two").shadowRoot.activeElement !== null,
    }));
    check(focusInfo.bodyFocused && !focusInfo.oneShadow && !focusInfo.twoShadow, "no embed autofocuses on load");

    checkEqual(await page.getByRole("button", { name: "Run" }).count(), 2, "both native Run buttons expose accessible names");
    checkEqual(await page.getByRole("button", { name: "Stop" }).count(), 2, "both native Stop buttons expose accessible names");
    checkEqual(await page.getByRole("button", { name: "Reset" }).count(), 2, "both native Reset buttons expose accessible names");

    const beforeFirstRun = requestedPaths.slice(mainRequestStart);
    check(!beforeFirstRun.some((pathname) => pathname.endsWith("/mock-worker.js")), "worker is not fetched before first Run");
    check(!beforeFirstRun.some((pathname) => pathname.endsWith(".wasm")), "kernel WASM is not fetched before first Run");

    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "first\n", "Run renders exact output including newline");
    checkEqual(await two.locator(".briev-playground__output").textContent(), "", "running one embed does not change the other");
    checkEqual(await statusText(two), "Ready", "running one embed leaves the other ready");
    check(requestedPaths.slice(mainRequestStart).some((pathname) => pathname.endsWith("/mock-worker.js")), "first Run lazily loads the worker");

    await clickAction(two, "run");
    await waitStatus(two, "Completed");
    checkEqual(await two.locator(".briev-playground__output").textContent(), "second\n", "second embed runs independently");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "first\n", "second Run does not overwrite first output");

    await one.locator("textarea").fill('LITERAL:<img src=x onerror="window.__xss=1">');
    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(
      await one.locator(".briev-playground__output").textContent(),
      '<img src=x onerror="window.__xss=1">',
      "HTML-like stdout is rendered as literal text",
    );
    const injection = await page.evaluate(() => {
      const root = document.getElementById("one").shadowRoot;
      return { images: root.querySelectorAll("img").length, xss: window.__xss };
    });
    checkEqual(injection.images, 0, "output does not create DOM elements");
    checkEqual(injection.xss, undefined, "HTML-like output does not execute page script");

    await one.locator("textarea").fill("LITERAL:keyboard");
    await one.locator('button[data-action="run"]').focus();
    await page.keyboard.press("Enter");
    await waitStatus(one, "Completed");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "keyboard", "keyboard Enter activates Run");

    await one.locator("textarea").fill("println!();");
    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "\n", "single blank-line output is preserved");

    await one.locator("textarea").fill("STATUS:denied");
    await clickAction(one, "run");
    await waitStatus(one, "Execution denied");
    const deniedDiagnostics = await one.locator(".briev-playground__diagnostics").textContent();
    check(deniedDiagnostics.includes("line 2, column 5"), "diagnostic line and column are visible");
    check(deniedDiagnostics.includes("denied by test sandbox"), "diagnostic message is visible");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "", "denied result has no output");

    await two.locator("textarea").fill("STATUS:denied");
    await clickAction(two, "run");
    await waitStatus(two, "Execution denied");
    await two.locator("textarea").fill('println!("second")');
    await clickAction(two, "run");
    await waitStatus(two, "Completed");
    checkEqual(await two.locator(".briev-playground__output").textContent(), "second\n", "second formatted editor corrected rerun outputs expected result");
    checkEqual(await two.locator(".briev-playground__diagnostics").textContent(), "", "second formatted editor corrected rerun clears diagnostics");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "", "second formatted editor run leaves first output unchanged");

    await one.locator("textarea").fill("STATUS:fuel_exhausted");
    await clickAction(one, "run");
    await waitStatus(one, "Stopped: step limit reached");
    check((await one.locator(".briev-playground__diagnostics").textContent()).includes("fuel limit"), "fuel exhaustion has a visible notice");

    await one.locator("textarea").fill("STATUS:output_truncated");
    await clickAction(one, "run");
    await waitStatus(one, "Completed with truncated output");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "truncated-prefix", "truncated stdout remains safely renderable");
    check((await one.locator(".briev-playground__diagnostics").textContent()).includes("truncated"), "truncation has a visible notice");

    await one.locator("textarea").fill("STATUS:invalid_utf8");
    await clickAction(one, "run");
    await waitStatus(one, "Invalid UTF-8 encountered");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "ok\ufffd", "invalid UTF-8 output is rendered with replacement character");
    check((await one.locator(".briev-playground__diagnostics").textContent()).includes("UTF-8"), "invalid UTF-8 has a visible notice");

    await one.locator("textarea").fill("HANG");
    await clickAction(one, "run");
    await waitStatus(one, "Running");
    await two.locator("textarea").fill('println!("second")');
    await clickAction(two, "run");
    await waitStatus(two, "Completed");
    await clickAction(one, "stop");
    await waitStatus(one, "Stopped");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "", "Stop discards output");
    checkEqual(await two.locator(".briev-playground__output").textContent(), "second\n", "Stop does not disturb the other embed");
    check(!(await two.locator('button[data-action="stop"]').isEnabled()), "other embed remains idle");

    await one.locator("textarea").fill("LITERAL:after-stop");
    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "after-stop", "fresh worker works after Stop");

    await one.locator("textarea").fill("HANG");
    await clickAction(one, "run");
    await waitStatus(one, "Timed out after 300 ms", 4000);
    check((await one.locator(".briev-playground__diagnostics").textContent()).includes("wall-clock limit"), "timeout has a visible notice");
    check(!(await one.locator('button[data-action="stop"]').isEnabled()), "timeout re-enables idle controls");

    await one.locator("textarea").fill("LITERAL:after-timeout");
    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "after-timeout", "fresh worker works after timeout");

    await two.locator("textarea").fill("LITERAL:two-before-reset");
    await clickAction(two, "run");
    await waitStatus(two, "Completed");
    await one.locator("textarea").fill("CHANGED");
    await clickAction(one, "reset");
    checkEqual(await one.locator("textarea").inputValue(), 'println!("first");', "Reset restores authored source");
    checkEqual(await statusText(one), "Ready", "Reset restores Ready status");
    checkEqual(await one.locator(".briev-playground__output").textContent(), "", "Reset clears output");
    checkEqual(await one.locator(".briev-playground__diagnostics").textContent(), "", "Reset clears diagnostics");
    check(await one.locator('button[data-action="run"]').isEnabled(), "Reset re-enables Run");
    check(!(await one.locator('button[data-action="stop"]').isEnabled()), "Reset disables Stop");
    checkEqual(await two.locator(".briev-playground__output").textContent(), "two-before-reset", "Reset does not disturb the other embed");

    await clickAction(one, "run");
    await waitStatus(one, "Completed");
    checkEqual(
      [
        await one.locator(".briev-playground__output").textContent(),
        await two.locator(".briev-playground__output").textContent(),
      ],
      ["first\n", "two-before-reset"],
      "Run after Reset recovers independently without disturbing the other embed",
    );

    checkEqual(pageErrors, [], "no console/page errors or CSP violations on main fixture");
    await page.close();

    const fallbackPage = await browser.newPage();
    const fallbackErrors = [];
    fallbackPage.on("pageerror", (error) => fallbackErrors.push(`pageerror: ${error.message}`));
    fallbackPage.on("console", (message) => {
      if (message.type() === "error" && message.text().includes("Content Security Policy")) {
        fallbackErrors.push(`csp: ${message.text()}`);
      }
    });
    const fallbackRequestStart = requestedPaths.length;
    await fallbackPage.goto(`${baseUrl}/playground/tests/fixtures/fallback.html`, { waitUntil: "networkidle" });
    const bvEmbed = fallbackPage.locator("#bv-embed");
    await bvEmbed.locator("textarea").waitFor({ state: "visible" });
    checkEqual(await bvEmbed.locator("textarea").inputValue(), 'println!("Hello World");', "fallback fixture initializes editor");

    const beforeFailureRun = requestedPaths.slice(fallbackRequestStart);
    check(!beforeFailureRun.some((pathname) => pathname.endsWith("/playground/worker.js")), "real worker not fetched before first Run");
    check(!beforeFailureRun.some((pathname) => pathname.endsWith("missing-kernel.wasm")), "configured kernel not fetched before first Run");

    await clickAction(bvEmbed, "run");
    await waitStatus(bvEmbed, "Playground runtime could not be loaded", 5000);
    const failureDiagnostics = await bvEmbed.locator(".briev-playground__diagnostics").textContent();
    check(failureDiagnostics.includes("Could not load the playground kernel"), "failed kernel fetch reports visible diagnostic");
    checkEqual(await bvEmbed.locator("textarea").inputValue(), 'println!("Hello World");', "source remains readable after load failure");
    check(await bvEmbed.locator('button[data-action="run"]').isEnabled(), "Run remains available after load failure");
    check(await bvEmbed.locator('button[data-action="reset"]').isEnabled(), "Reset remains available after load failure");

    const afterFailureRun = requestedPaths.slice(fallbackRequestStart);
    check(afterFailureRun.some((pathname) => pathname.endsWith("/playground/worker.js")), "first Run loads the real worker");
    check(afterFailureRun.some((pathname) => pathname.endsWith("missing-kernel.wasm")), "first Run attempts the configured kernel fetch");
    checkEqual(fallbackErrors, [], "no CSP violations on failed-load fixture");
    await fallbackPage.close();

    let realKernelQualified = false;
    if (realKernelAvailable) {
      const realPage = await browser.newPage();
      const realErrors = [];
      realPage.on("pageerror", (error) => realErrors.push(`pageerror: ${error.message}`));
      realPage.on("console", (message) => {
        if (message.type() === "error") realErrors.push(`console: ${message.text()}`);
      });
      await realPage.goto(`${baseUrl}/playground/tests/fixtures/real-kernel.html`, { waitUntil: "networkidle" });
      const real = realPage.locator("#real");
      await real.locator("textarea").waitFor({ state: "visible" });
      await clickAction(real, "run");
      await waitStatus(real, "Completed", 10000);
      checkEqual(
        await real.locator(".briev-playground__output").textContent(),
        "Hello from real kernel\n",
        "real WASM kernel executes through worker and adapter",
      );
      checkEqual(realErrors, [], "no page errors or CSP violations on real-kernel fixture");

      await real.locator("textarea").fill('println!("wrong terminator")');
      await clickAction(real, "run");
      await real.locator(".briev-playground__diagnostics", { hasText: /.+/ }).waitFor({ state: "visible", timeout: 10000 });
      check((await real.locator(".briev-playground__diagnostics").textContent()).trim().length > 0, "real kernel reports a diagnostic for invalid source before corrected rerun");

      await real.locator("textarea").fill('println!("corrected real kernel rerun");');
      await clickAction(real, "run");
      await real.locator(".briev-playground__output", { hasText: "corrected real kernel rerun" }).waitFor({ state: "visible", timeout: 10000 });
      checkEqual(
        await real.locator(".briev-playground__output").textContent(),
        "corrected real kernel rerun\n",
        "corrected source reruns successfully through the real kernel without mocks",
      );
      await waitStatus(real, "Completed", 10000);
      checkEqual(
        await real.locator(".briev-playground__diagnostics").textContent(),
        "",
        "corrected rerun clears previous real-kernel diagnostics",
      );
      checkEqual(realErrors, [], "no page errors or CSP violations during real-kernel corrected rerun");
      realKernelQualified = true;
      await realPage.close();
    } else {
      console.error("SKIP: real-kernel browser check (build the wasm kernel artifact first)");
    }

    const noJsContext = await browser.newContext({ javaScriptEnabled: false });
    const noJsPage = await noJsContext.newPage();
    await noJsPage.goto(`${baseUrl}/playground/tests/fixtures/fallback.html`);
    const noJsCode = await noJsPage.locator("briev-playground pre code").allTextContents();
    checkEqual(noJsCode, ['println!("Hello World");', 'println!("Hello World")'], "no-JS authored fallback remains visible and intact");
    check(await noJsPage.locator("briev-playground pre code").first().isVisible(), "no-JS fallback code is visible");
    await noJsContext.close();

    check(checks >= 45, `browser check keeps a positive assertion floor (observed ${checks})`);
    check(requestedPaths.length >= 12, `browser check observed a positive request floor (${requestedPaths.length})`);
    console.log(`browser-check: PASS (${checks} checks, ${requestedPaths.length} network requests, Chromium ${browser.version()}, real-kernel ${realKernelQualified ? "qualified" : "unrun"})`);
  } finally {
    await browser.close();
    await new Promise((resolve) => server.close(resolve));
  }
}

main().catch((error) => {
  console.error("browser-check: FAIL");
  console.error(error && error.stack ? error.stack : error);
  process.exitCode = 1;
});
