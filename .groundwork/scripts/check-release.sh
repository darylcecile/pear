#!/usr/bin/env bash
set -euo pipefail

root=$(pwd)
work="$root/.groundwork/cache/release-check-$$"
mkdir -p "$work/compiler-scratch"
export TMPDIR="$work/compiler-scratch"
save_evidence() {
  local status=$?
  if [[ -n ${GROUNDWORK_EVIDENCE_DIR:-} ]]; then
    for file in build.log package.log smoke.log checksum.txt contents.txt version.txt help.txt check.json run.json compile.json native.txt legacy-fib.txt legacy-desktop.txt legacy-async-run.txt legacy-async-compile.txt async-jit.txt async-native.txt ui-async-jit.txt ui-async-native.txt linkage.txt; do
      for source in "$work/$file" "$work/smoke/$file"; do
        if [[ -f $source ]]; then cp "$source" "$GROUNDWORK_EVIDENCE_DIR/$file"; fi
      done
    done
  fi
  if (( status != 0 )); then
    tail -n 40 "$work/"*.log >&2
    echo "Release check retained at $work" >&2
  else
    rm -rf "$work"
  fi
}
trap save_evidence EXIT
for script in scripts/package-release.sh scripts/smoke-release.sh .groundwork/scripts/check-{release,macos}.sh; do
  bash -n "$script"
done
cargo build --locked --release -p pear-cli -p pear-lsp --bins > "$work/build.log" 2>&1
tag="local-$(git rev-parse --short=12 HEAD)-$$"
bash scripts/package-release.sh "$tag" target/release/pear target/release/pear-lsp "$work/dist" > "$work/package.log" 2>&1
archives=("$work/dist/pear-$tag-"*.tar.gz)
[[ ${#archives[@]} == 1 ]]
archive=${archives[0]##*/}
(
  cd "$work/dist"
  shasum -a 256 -c "$archive.sha256" | tee "$work/checksum.txt"
  tar -tzf "$archive" > "$work/contents.txt"
  mkdir unpacked
  tar -xzf "$archive" -C unpacked
)
# Move the toolkit away from its build and extraction paths.
toolkit="$work/installed toolkit"
mv "$work/dist/unpacked/${archive%.tar.gz}" "$toolkit"
bash "$toolkit/share/pear/tools/smoke-release.sh" "$toolkit" "$work/smoke" > "$work/smoke.log" 2>&1
cat "$work/smoke.log"
