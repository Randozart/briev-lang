#!/bin/bash
# Run counsel-check over src/, fail on Violated, print a clean census.
# Installs counsel-check from crates.io if not found.
set -euo pipefail

find_cc() {
    if command -v counsel-check &>/dev/null; then
        echo counsel-check
        return 0
    fi
    if command -v cargo &>/dev/null; then
        # Try to use counsel from this workspace, else fetch from crates.io
        if cargo metadata --no-deps -q /home/randozart/Desktop/Projects/counsel-crate/Cargo.toml &>/dev/null 2>&1; then
            echo "cargo run -q --release --manifest-path /home/randozart/Desktop/Projects/counsel-crate/Cargo.toml --features static --bin counsel-check --"
            return 0
        fi
        echo "cargo install counsel --quiet --no-default-features --features static 2>/dev/null && counsel-check"
        return 1
    fi
    return 1
}

CC_ARGS=()
# Resolve the counsel-check binary: an explicit path ($1, e.g. CI's fresh
# build of counsel-crate) always wins over discovery. Without one, fall
# back to the local counsel-crate checkout, else crates.io.
# 2026-12-08 (Counsel graduation): the pre-fix script silently ignored $1, so
# CI's locally-built counsel-check was never the one that ran — the crates.io
# 0.5.0 binary decided the census instead.
if [ $# -ge 1 ] && [ -n "${1:-}" ]; then
    CC="$1"
    echo "Using counsel-check: $CC"
elif ! CC=$(find_cc 2>/dev/null); then
    echo "Installing counsel-check from crates.io..." >&2
    cargo install counsel --quiet --no-default-features --features static 2>/dev/null || true
    CC=counsel-check
fi

echo "Running counsel-check over src/ (per file) ..."
WORKDIR=$(pwd)
JSON=$(mktemp)
trap 'rm -f "$JSON"' EXIT

# 2026-11-16: scan PER FILE, as this script and the CI step have always claimed.
# A whole-tree scan stops at the first unadmittable file — today
# `src/backend/llvm/emit_expr.rs`, whose `#[post(...)]` attribute counsel cannot
# parse — and produces no census at all. Per file, that file is merely one
# refused entry and every other file is still verified.
PER_FILE_DIR=$(mktemp -d)
trap 'rm -rf "$PER_FILE_DIR"' EXIT
FILE_COUNT=0
while IFS= read -r f; do
    FILE_COUNT=$((FILE_COUNT + 1))
    out="$PER_FILE_DIR/$(echo "$f" | tr '/' '_').json"
    $CC --format json "$f" > "$out" 2>/dev/null || true
done < <(find src -name '*.rs' -type f | sort)

# Concatenate the per-file `files` arrays into one census document.
python3 - "$PER_FILE_DIR" "$JSON" << 'MERGE'
import glob, json, sys

out_dir, dest = sys.argv[1], sys.argv[2]
files = []
for path in sorted(glob.glob(out_dir + "/*.json")):
    try:
        with open(path) as f:
            doc = json.load(f)
    except Exception:
        continue          # refused/unparseable file: no census entry
    files.extend(doc.get("files", []))

with open(dest, "w") as f:
    json.dump({"files": files}, f)

print("scanned files with a census entry: {}".format(len(files)), file=sys.stderr)
MERGE

# Parse census from JSON
python3 - "$JSON" << 'EOF'
import json, os, sys
path = sys.argv[1]
try:
    with open(path) as f: data = json.load(f)
except Exception as e:
    print("error: failed to parse counsel-check JSON: {}".format(e), file=sys.stderr)
    sys.exit(2)

proven = unproven = skipped = violated = 0
for fi in data.get("files", []):
    for v in fi.get("verdicts", []):
        o = v.get("outcome", "unknown")
        if o == "proven":     proven += 1
        elif o == "unproven": unproven += 1
        elif o == "violated": violated += 1
        elif fi.get("skip_reason") or v.get("skip_reason"): skipped += 1

print("counsel-check census:")
print("  proven   : {}".format(proven))
print("  unproven : {}".format(unproven))
print("  skipped  : {}".format(skipped))
print("  violated : {}".format(violated))

if violated > 0:
    print("\nVIOLATED contracts found (false proofs):", file=sys.stderr)
    for fi in data.get("files", []):
        for v in fi.get("verdicts", []):
            if v.get("outcome") == "violated":
                print("  {} in {}".format(v["name"], fi.get("file","?")), file=sys.stderr)
    sys.exit(1)

# Positive floor: a census that proves almost nothing is a gate that inspects
# almost nothing (BUGS #2, the Stage 1 golden-floor rule). A proven contract
# count below this floor means contracts were removed or files stopped being
# admitted — fail, so the gate cannot silently shrink to a green tick.
FLOOR = int(os.environ.get("COUNSEL_PROVEN_FLOOR", "2"))
if proven < FLOOR:
    print("\nerror: proven contracts {} below floor {} — contracts removed or "
          "files refused? (COUNSEL_PROVEN_FLOOR to override)".format(proven, FLOOR),
          file=sys.stderr)
    sys.exit(1)

sys.exit(0)
EOF
