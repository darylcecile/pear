#!/usr/bin/env bash
set -euo pipefail

root=$(pwd)
work="$root/.groundwork/cache/release-check-$$"
mkdir -p "$work/compiler-scratch"
export TMPDIR="$work/compiler-scratch"
save_evidence() {
  local status=$?
  if [[ -n ${GROUNDWORK_EVIDENCE_DIR:-} ]]; then
    for file in build.log package.log smoke.log checksum.txt contents.txt version.txt help.txt check.json run.json compile.json native.txt; do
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
bash -n scripts/package-release.sh scripts/smoke-release.sh .groundwork/scripts/check-release.sh
cargo build --locked --release -p pear-cli --bin pear > "$work/build.log" 2>&1
tag="local-$(git rev-parse --short=12 HEAD)-$$"
bash scripts/package-release.sh "$tag" target/release/pear "$work/dist" > "$work/package.log" 2>&1
(
  cd "$work/dist"
  sha256sum --check "pear-$tag-linux-x86_64.tar.gz.sha256" | tee "$work/checksum.txt"
  tar -tzf "pear-$tag-linux-x86_64.tar.gz" > "$work/contents.txt"
  mkdir unpacked
  tar -xzf "pear-$tag-linux-x86_64.tar.gz" -C unpacked
)
toolkit="$work/dist/unpacked/pear-$tag-linux-x86_64"
bash "$toolkit/share/pear/tools/smoke-release.sh" "$toolkit" "$work/smoke" > "$work/smoke.log" 2>&1
cat "$work/smoke.log"
