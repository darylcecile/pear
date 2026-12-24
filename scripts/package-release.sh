#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 || ! $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
  echo "Usage: bash scripts/package-release.sh TAG PEAR_BINARY OUTPUT_DIRECTORY" >&2
  exit 2
fi
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tag=$1
binary=$(realpath "$2")
mkdir -p "$3"
output=$(realpath "$3")
name="pear-${tag}-linux-x86_64"
stage="$output/.package-$tag"
[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]]
[[ -x $binary ]]
mkdir "$stage"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/bin" "$stage/$name/lib" "$stage/$name/share/pear/runtime" \
  "$stage/$name/share/pear/tools" "$stage/scratch"
export TMPDIR="$stage/scratch"
toolkit="$stage/$name"
clang=${PEAR_CLANG:-clang-20}
"$clang" --version | grep -q 'clang version 20\.'
cp "$binary" "$toolkit/bin/pear"
cp "$root/runtime/"{pear_runtime.c,pear_runtime.h,pear_process.c,pear_regex.c,pear_captures.c,pear_unicode.c,pear_categories.inc} \
  "$toolkit/share/pear/runtime/"
"$clang" -std=c11 -O2 -fPIC -D_POSIX_C_SOURCE=200809L -pthread \
  -c "$toolkit/share/pear/runtime/pear_runtime.c" -o "$stage/pear_runtime.o"
ar rcs "$toolkit/lib/libpear_runtime.a" "$stage/pear_runtime.o"
cp -R "$root/stdlib" "$root/examples" "$root/docs" "$toolkit/share/pear/"
mkdir "$toolkit/share/pear/benchmarks"
cp "$root/benchmarks/README.md" "$root/benchmarks/regex.c" "$toolkit/share/pear/benchmarks/"
cp "$root/scripts/smoke-release.sh" "$toolkit/share/pear/tools/"
cp "$root/docs/releases.md" "$toolkit/README.md"
chmod 755 "$toolkit/bin/pear"
version=$("$toolkit/bin/pear" --version)
commit=$(git -C "$root" rev-parse HEAD)
{
  printf 'Release: %s\nCompiler: %s\nCommit: %s\n' "$tag" "$version" "$commit"
  if [[ -n $(git -C "$root" status --porcelain) ]]; then
    echo 'Working tree: modified (local validation package)'
  fi
  echo 'Platform: Ubuntu 24.04 x86_64'
  "$clang" --version | head -n 1
} > "$toolkit/BUILD-INFO.txt"
tar -czf "$output/$name.tar.gz" -C "$stage" "$name"
(cd "$output" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
cat > "$output/RELEASE-NOTES.md" <<EOF
This is an automated **main snapshot prerelease**, not a stable version.

- Source commit: \`$commit\`
- Compiler version: \`$version\`
- Snapshot tag: \`$tag\`
- Supported platform: **Ubuntu 24.04, Linux x86_64**.
- Includes the Pear CLI/compiler, native runtime archive and C/header sources,
  embedded standard modules plus readable sources, examples and documentation.

Install the system dependencies before running Pear:

\`\`\`sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \\
  build-essential clang-20 llvm-20-dev libcurl4-openssl-dev libssl-dev
sha256sum --check $name.tar.gz.sha256
tar -xzf $name.tar.gz
export PATH="\$PWD/$name/bin:\$PATH"
pear --version
\`\`\`

Keep the extracted directory intact. The binary locates its runtime relative to
itself; do not copy only \`bin/pear\`. Read \`README.md\` in the archive for the
installation smoke test and optional WASI prerequisites. LLVM and native system
libraries are dependencies, not bundled assets. No Rust toolchain is needed to
use this download. Checksums detect damaged downloads; they are not signatures.

Every successful main push has its own run/attempt/commit tag. Rebuilding in a
new attempt creates a distinct snapshot. Retrying only a failed test or publish
job uses that build's existing candidate and never overwrites a published release.
These prereleases do not replace the repository's latest stable release.
EOF
printf 'Packaged %s\n' "$output/$name.tar.gz"
