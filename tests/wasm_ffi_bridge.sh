#!/usr/bin/env bash
# ===----------------------------------------------------------------------===//
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------===//
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
compiler=$(realpath -- "${1:-$root/target/release/brievc}")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
export BRIEV_HOME="$root"

cat > bridge.bv <<'EOF'
import "ffi/gen_wasm";
export defn noargs() -> Int { term 19; };
export defn add(a: Int, b: Int) -> Int { term a + b; };
export defn six(a: Int, b: Int, c: Int, d: Int, e: Int, f: Int) -> Int {
    term a + 2*b + 3*c + 4*d + 5*e + 6*f;
};
export defn seven(a: Int, b: Int, c: Int, d: Int, e: Int, f: Int, g: Int) -> Int {
    term a + 2*b + 3*c + 4*d + 5*e + 6*f + 7*g;
};
export defn wide(value: Int64) -> Int64 { term value; };
EOF

flags=(--llvm --triple wasm32-unknown-wasi)
if "$compiler" build bridge.bv "${flags[@]}" --out denied >denied.log 2>&1; then
    echo "The generator wrote without permission" >&2
    exit 1
fi
grep -q 'FileWrite.*DiskWrite' denied.log || { cat denied.log >&2; exit 1; }
test ! -e ffi-out

"$compiler" build bridge.bv "${flags[@]}" --allow-write --out "generated IR"
test -s ffi-out/wasm/bridge.mjs
test -s ffi-out/wasm/build.sh
test ! -e ffi-out/wasm/briev_bridge.wasm
(cd / && bash "$work/ffi-out/wasm/build.sh" "$work/generated IR/bridge.ll")
test -s ffi-out/wasm/briev_bridge.wasm

node --input-type=module <<'EOF'
import assert from 'node:assert/strict';
import { renameSync } from 'node:fs';
import { add, init, noargs, six, seven, wide } from './ffi-out/wasm/bridge.mjs';

assert.throws(() => noargs(), /await init/);
await init();
assert.equal(noargs(), 19);
assert.equal(add(11, -3), 8);
assert.equal(six(1, 2, 3, 4, 5, 6), 91);
assert.equal(seven(1, 2, 3, 4, 5, 6, 7), 140);
assert.throws(() => seven(1, 2, 3, 4, 5, 6), /expects 7 arguments/);
const big = 9007199254740993n;
assert.equal(wide(big), big);
assert.throws(() => wide(Number(big)), TypeError);
renameSync('ffi-out/wasm/briev_bridge.wasm', 'ffi-out/wasm/original.wasm');
await init();
assert.equal(noargs(), 19);
EOF

sed '1d; s/export defn noargs()/export defn noargs(extra: Int)/' bridge.bv > mismatch.bv
"$compiler" build mismatch.bv "${flags[@]}" --out "mismatched IR"
bash ffi-out/wasm/build.sh "mismatched IR/mismatch.ll"
node --input-type=module <<'EOF'
import assert from 'node:assert/strict';
import { add, init } from './ffi-out/wasm/bridge.mjs';

await assert.rejects(init(), /export noargs must be a state-free function with 0 parameters/);
assert.throws(() => add(1, 2), /await init/);
EOF

mkdir unsupported
cd unsupported
cat > bridge.bv <<'EOF'
import "ffi/gen_wasm";
export defn floating(value: Float64) -> Float64 { term value; };
EOF
if "$compiler" build bridge.bv "${flags[@]}" --allow-write --out out >failed.log 2>&1; then
    echo "The generator accepted an unsupported signature" >&2
    exit 1
fi
grep -q "export 'floating' requires a fixed integer signature" failed.log ||
    { cat failed.log >&2; exit 1; }
test ! -e ffi-out
echo "WASM FFI bridge passed with i32 and i64 exports at arities 0, 1, 2, 6 and 7"
