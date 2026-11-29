#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# Build a native release artifact tree and compressed archive.
# The archive contains the compiler, stdlib/config data, release notes,
# license text, and detached SHA-256 sums.
#
# Usage: scripts/package_release.sh <vX.Y.Z[-suffix]> [output-dir]
# Example: scripts/package_release.sh v1.0.0-rc.1 target/release-package
set -euo pipefail

cd "$(dirname "$0")/.."

version="${1:?supply a candidate or release version}"
output="${2:-target/release-package}"
if [[ ! "$version" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
    echo "expected a version such as v1.0.0 or v1.0.0-rc.1" >&2
    exit 2
fi
name="briev-${version}"
staging="$output/$name"

cargo build --locked --release --bin brievc

rm -rf "$staging"
mkdir -p "$staging/lib" "$staging/config"
install -m 0755 target/release/brievc "$staging/brievc"
# Stage tracked runtime resources from the checkout. The generator executable
# and archived protocol definitions are development artifacts.
inventory=$(mktemp)
trap 'rm -f "$inventory"' EXIT
git ls-files -z -- lib config plugins ':!lib/glue/generator' ':!*.archive' > "$inventory"
[[ -s "$inventory" ]]
while IFS= read -r -d '' resource; do
    install -D -m 0644 "$resource" "$staging/$resource"
done < "$inventory"
# .abv build and run share the linked standalone GPU runner.
for archive in libbriev_accel_rt.a libbriev_gpu_rt.a; do
    install -D -m 0644 "target/compiler-in-briv/$archive" "$staging/lib/runtime/$archive"
done
# One runnable native example and one split-view example support the smoke test.
mkdir -p "$staging/examples"
cp examples/hello.bv "$staging/examples/hello.bv"
cp examples/counter.rbv "$staging/examples/counter.rbv"
cp LICENSE NOTICE README.md CHANGELOG.md RELEASE_NOTES.md "$staging/"

(
    cd "$output"
    tar --sort=name --mtime='UTC 2026-10-28 00:00:00' --owner=0 --group=0 \
        -cf - "$(basename "$staging")" | gzip -n > "$name.tar.gz"
)

(
    cd "$output"
    sha256sum "$name.tar.gz" > "$name.tar.gz.sha256"
)

echo "artifact: $output/$name.tar.gz"
sha256sum "$output/$name.tar.gz"
