// Node.js bridge benchmark via koffi FFI
// Usage: node benchmarks/multi_lang/bench_node.mjs

import { spawn } from 'child_process';
import { fileURLToPath } from 'url';
import path from 'path';
import fs from 'fs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const buildDir = path.resolve(__dirname, '../../target/multi_lang');
const soPath = path.join(buildDir, 'export_add.so');
const shimPath = path.join(buildDir, 'proto_shim');

// ── 1. Direct FFI ──────────────────────────────────────────────────────

// 2026-12-24 (WP-F): koffi is an optional Node.js prerequisite. Load it
// dynamically so its absence is reported as UNAVAILABLE (exit 77) rather than
// a module-load crash that the harness would count as FAIL. Any other import
// error and any load failure remain a real failure.
let koffi;
let lib;
let add_ffi;
function bench_ffi(a, b) {
    return add_ffi(a, b);
}

// ── 2. Protocol bridge subprocess ──────────────────────────────────────

function bench_protocol(a, b) {
    return new Promise((resolve, reject) => {
        const child = spawn(shimPath, [], { stdio: ['pipe', 'pipe', 'pipe'] });
        let stdout = '';
        child.stdout.on('data', (data) => { stdout += data.toString(); });
        child.on('close', (code) => {
            if (code !== 0) reject(new Error(`shim exited ${code}`));
            else resolve(parseInt(stdout.trim(), 10));
        });
        child.on('error', reject);
        child.stdin.write(`add ${a} ${b}\n`);
        child.stdin.end();
    });
}

// ── 3. Native reference ────────────────────────────────────────────────

function bench_native(a, b) {
    return a + b;
}

// ── Benchmark runner ────────────────────────────────────────────────────

function run_bench(name, fn, iterations = 10000, ...args) {
    // Warmup
    let result = fn(...args);

    let times = [];
    for (let i = 0; i < iterations; i++) {
        const t0 = process.hrtime.bigint();
        fn(...args);
        const t1 = process.hrtime.bigint();
        times.push(Number(t1 - t0));
    }

    times.sort((a, b) => a - b);
    const median = times[Math.floor(times.length / 2)];
    const mean = times.reduce((s, v) => s + v, 0) / times.length;
    const min = times[0];
    const max = times[times.length - 1];
    const fmt = (n) => n.toString().padStart(8);

    console.log(`  ${name.padEnd(30)}  median=${fmt(median)}ns  mean=${fmt(mean)}ns  min=${fmt(min)}ns  max=${fmt(max)}ns  result=${result}`);
}

async function run_bench_async(name, fn, iterations = 100, ...args) {
    let result = await fn(...args);

    let times = [];
    for (let i = 0; i < iterations; i++) {
        const t0 = process.hrtime.bigint();
        await fn(...args);
        const t1 = process.hrtime.bigint();
        times.push(Number(t1 - t0));
    }

    times.sort((a, b) => a - b);
    const median = times[Math.floor(times.length / 2)];
    const mean = times.reduce((s, v) => s + v, 0) / times.length;
    const min = times[0];
    const max = times[times.length - 1];
    const fmt = (n) => n.toString().padStart(8);

    console.log(`  ${name.padEnd(30)}  median=${fmt(median)}ns  mean=${fmt(mean)}ns  min=${fmt(min)}ns  max=${fmt(max)}ns  result=${result}`);
}

async function main() {
    console.log("=".repeat(65));
    console.log("Multi-Language Bridge Benchmark — Briev export defn from Node.js");
    console.log("=".repeat(65));

    if (!fs.existsSync(soPath) || !fs.existsSync(shimPath)) {
        console.log("UNAVAILABLE: missing target/multi_lang artifacts — build with make -C benchmarks/multi_lang");
        return 77;
    }

    try {
        const mod = await import('koffi');
        koffi = mod.default ?? mod;
    } catch (e) {
        if (e?.code === 'ERR_MODULE_NOT_FOUND' && /koffi/.test(e.message)) {
            console.log("UNAVAILABLE: Node koffi package is not installed (optional prerequisite)");
            console.log("  Install with: npm install --prefix benchmarks/multi_lang koffi@3.5.1");
            return 77;
        }
        throw e;
    }

    try {
        lib = koffi.load(soPath);
    } catch (e) {
        console.error(`Failed to load ${soPath}:`, e.message);
        return 1;
    }
    add_ffi = lib.func('add', 'int64_t', ['int64_t', 'int64_t']);

    const a = 3, b = 4;

    // Native reference
    console.log("\n[Pure Node.js]");
    run_bench("native add", bench_native, 50000, a, b);

    // Direct FFI via koffi
    console.log("\n[Node.js koffi FFI]");
    run_bench("koffi add", bench_ffi, 10000, a, b);

    // Protocol bridge subprocess
    console.log("\n[Protocol Bridge (subprocess)]");
    await run_bench_async("proto_shim add", bench_protocol, 100, a, b);

    // Correctness
    const ffi_result = bench_ffi(a, b);
    const native_result = bench_native(a, b);
    console.log(`\n[Correctness]`);
    console.log(`  koffi:   ${ffi_result}`);
    console.log(`  native:  ${native_result}`);
    const proto_result = await bench_protocol(a, b);
    console.log(`  proto:   ${proto_result}`);
    if (ffi_result === native_result && ffi_result === proto_result) {
        console.log("  ✅ All match");
        return 0;
    }
    // 2026-12-24 (WP-F): the verdict must be the process exit status.
    console.log("  ❌ MISMATCH");
    return 1;
}

main().then((code) => {
    process.exitCode = code ?? 0;
}).catch((e) => {
    console.error(e);
    process.exitCode = 1;
});
