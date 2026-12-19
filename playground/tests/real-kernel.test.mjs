import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

import { executeKernelRequest } from "../kernel-adapter.js";
import { DEFAULT_LIMITS } from "../protocol.js";

const KERNEL_PATH = process.env.BRIEV_PLAYGROUND_KERNEL_WASM
  ? new URL(`file://${process.env.BRIEV_PLAYGROUND_KERNEL_WASM}`)
  : new URL("../../target/wasm32-unknown-unknown/release/briev_playground_kernel.wasm", import.meta.url);

const kernelAvailable = fs.existsSync(KERNEL_PATH);

async function instantiateKernel() {
  const bytes = fs.readFileSync(KERNEL_PATH);
  const module = await WebAssembly.compile(bytes);
  assert.equal(
    WebAssembly.Module.imports(module).length,
    0,
    "playground kernel must import zero host functions",
  );
  return WebAssembly.instantiate(module, {});
}

test(
  "real WASM kernel bridge returns greeting, compile diagnostics, and capability denial",
  { skip: kernelAvailable ? false : "build briev-playground-kernel for wasm32-unknown-unknown first" },
  async () => {
    const first = await instantiateKernel();
    assert.equal(Number(first.exports.briev_kernel_protocol_version()) >>> 0, 1);

    const greeting = executeKernelRequest(first, {
      source: 'println!("Hello World");',
      format: "bv",
      limits: DEFAULT_LIMITS,
    });
    assert.equal(greeting.status, "completed");
    assert.equal(greeting.stdout, "Hello World\n");

    const second = await instantiateKernel();
    const compileError = executeKernelRequest(second, {
      source: 'let x: Int = "no";',
      format: "bv",
      limits: DEFAULT_LIMITS,
    });
    assert.equal(compileError.status, "compile_error");
    assert.equal(compileError.stdout, "");
    assert.ok(compileError.diagnostics.length > 0);
    assert.match(compileError.diagnostics[0].message, /type mismatch/);

    const third = await instantiateKernel();
    const denied = executeKernelRequest(third, {
      source: 'import "std/io.bv";',
      format: "bv",
      limits: DEFAULT_LIMITS,
    });
    assert.equal(denied.status, "denied");
    assert.ok(denied.diagnostics.length > 0);
  },
);
