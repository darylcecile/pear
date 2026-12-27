#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 4 || ! $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]]; then
  echo "Usage: bash scripts/package-release.sh TAG PEAR_BINARY PEAR_LSP_BINARY OUTPUT_DIRECTORY" >&2
  exit 2
fi
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tag=$1
binary=$(realpath "$2")
lsp=$(realpath "$3")
mkdir -p "$4"
output=$(realpath "$4")
flags=(-std=c11 -O2 -fPIC -D_POSIX_C_SOURCE=200809L -pthread)
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    platform=linux-x86_64
    clang=${PEAR_CLANG:-clang-20}
    ;;
  Darwin-arm64)
    platform=macos-arm64
    clang=${PEAR_CLANG:-"$(brew --prefix llvm@20)/bin/clang"}
    flags+=(-isystem "$(brew --prefix openssl@3)/include")
    lipo "$binary" -verify_arch arm64
    codesign --verify --strict "$binary"
    lipo "$lsp" -verify_arch arm64
    codesign --verify --strict "$lsp"
    export COPYFILE_DISABLE=1
    ;;
  *) echo "Unsupported release host: $(uname -sm)" >&2; exit 1 ;;
esac
name="pear-${tag}-${platform}"
stage="$output/.package-$tag"
[[ -x $binary && -x $lsp ]]
mkdir "$stage"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name/bin" "$stage/$name/lib" "$stage/$name/share/pear/runtime" \
  "$stage/$name/share/pear/tools" "$stage/scratch"
export TMPDIR="$stage/scratch"
toolkit="$stage/$name"
"$clang" --version | grep -q 'clang version 20\.'
cp "$binary" "$toolkit/bin/pear"
cp "$lsp" "$toolkit/bin/pear-lsp"
cp "$root/runtime/"{pear_runtime.c,pear_runtime.h,pear_scalar.h,pear_cli.c,pear_std.c,pear_packed.c,pear_document.c,pear_batch.c,pear_native.h,pear_process.c,pear_regex.c,pear_captures.c,pear_unicode.c,pear_categories.inc} \
  "$toolkit/share/pear/runtime/"
cp -R "$root/runtime/desktop" "$toolkit/share/pear/runtime/"
mkdir "$toolkit/share/pear/runtime/ui"
cp "$root/runtime/ui/"{bindings.c,pear_ui.h} "$toolkit/share/pear/runtime/ui/"
ui_lib=$(dirname "$binary")/libpear_ui_host
case "$platform" in
  linux-*) shared=so ;;
  macos-*) shared=dylib ;;
esac
if [[ $(dirname "$binary") == "$root/target/release" ]]; then
  (cd "$root" && cargo build --release -p pear-ui-host --locked)
fi
cp "$ui_lib.a" "$ui_lib.$shared" "$toolkit/share/pear/runtime/ui/"
"$clang" "${flags[@]}" \
  -c "$toolkit/share/pear/runtime/pear_runtime.c" -o "$stage/pear_runtime.o"
ar rcs "$toolkit/lib/libpear_runtime.a" "$stage/pear_runtime.o"
cp -R "$root/stdlib" "$root/examples" "$root/docs" "$toolkit/share/pear/"
mkdir "$toolkit/share/pear/benchmarks"
cp "$root/benchmarks/README.md" "$root/benchmarks/regex.c" "$toolkit/share/pear/benchmarks/"
cp "$root/scripts/smoke-release.sh" "$toolkit/share/pear/tools/"
cp "$root/docs/releases.md" "$toolkit/README.md"
chmod 755 "$toolkit/bin/pear" "$toolkit/bin/pear-lsp"
version=$("$toolkit/bin/pear" --version)
commit=$(git -C "$root" rev-parse HEAD)
{
  printf 'Release: %s\nCompiler: %s\nCommit: %s\n' "$tag" "$version" "$commit"
  if [[ -n $(git -C "$root" status --porcelain) ]]; then
    echo 'Working tree: modified (local validation package)'
  fi
  echo "Platform: $platform"
  "$clang" --version | head -n 1
} > "$toolkit/BUILD-INFO.txt"
tar -czf "$output/$name.tar.gz" -C "$stage" "$name"
(cd "$output" && shasum -a 256 "$name.tar.gz" > "$name.tar.gz.sha256")
cat > "$output/RELEASE-NOTES.md" <<EOF
This is an automated **main snapshot prerelease**, not a stable version.

- Source commit: \`$commit\`
- Compiler version: \`$version\`
- Snapshot tag: \`$tag\`
- Platforms: **Ubuntu 24.04 x86_64** and **macOS 15+ on Apple Silicon**.
- Includes the Pear CLI/compiler, matching \`pear-lsp\` language server, native runtime
  archive and sources, the native UI host, embedded standard modules, examples and documentation.
- Install the separate \`pear-language-$tag.vsix\` from this release with
  \`pear lsp install --vsix pear-language-$tag.vsix\`, or from VS Code directly.

Read the [installation guide](https://github.com/darylcecile/pear/blob/$commit/docs/releases.md).
Use the archive and checksum for your platform.

On macOS, install the Xcode Command Line Tools and run:

\`\`\`sh
brew install llvm@20 openssl@3
name=pear-$tag-macos-arm64
shasum -a 256 -c "\$name.tar.gz.sha256"
\`\`\`

On Ubuntu, run:

\`\`\`sh
sudo apt-get update
sudo apt-get install --no-install-recommends -y \\
  build-essential clang-20 llvm-20-dev libcurl4-openssl-dev libssl-dev \\
  libfontconfig-dev fonts-dejavu-core
name=pear-$tag-linux-x86_64
sha256sum --check "\$name.tar.gz.sha256"
\`\`\`

Extract the archive and add its bin directory to PATH:

\`\`\`sh
tar -xzf "\$name.tar.gz"
export PATH="\$PWD/\$name/bin:\$PATH"
pear --version
\`\`\`

Keep the extracted directory intact. The binary locates its runtime relative to
itself; do not copy only \`bin/pear\`. Read \`README.md\` in the archive for the
installation smoke test and optional WASI prerequisites. LLVM and native system
libraries are dependencies, not bundled assets. No Rust toolchain is needed to
use this download. Checksums detect damaged downloads; they are not signatures.

Every successful main push has its own run/attempt/commit tag. A full rerun
creates a distinct snapshot. A partial retry keeps the original tag.
These prereleases do not replace the repository's latest stable release.
EOF
printf 'Packaged %s\n' "$output/$name.tar.gz"
