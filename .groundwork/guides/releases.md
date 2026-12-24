# Native snapshot release

## Scope and dependencies

The supported archive targets Ubuntu 24.04 x86_64 and uses system LLVM 20,
Clang 20, a native linker, libcurl and OpenSSL 3. See
[installation and release semantics](../../docs/releases.md).
The CLI embeds public Pear modules and resolves native runtime sources from
`../share/pear/runtime` beside its executable, with a source-tree fallback
for Cargo development.

Main snapshots use unique run/attempt/commit tags because the Cargo version
does not change with every main commit. They are prereleases, not stable
versioned releases. The workflow separates read-only building and smoke testing
from the write-enabled publish job. This avoids publishing an untested archive
or overwriting another push's release.

## Journey

Run `bash .groundwork/scripts/check-release.sh` from the repository root with
the documented build dependencies. It builds the release-profile CLI, compiles
the native runtime archive, packages the runtime sources, stdlib, examples and
docs, verifies the checksum and extracts the result into a new directory.
The packaged smoke driver checks version/help, embedded standard imports,
JIT output, and a compiled native executable with fresh caches.

Saved evidence includes build/package logs, checksums, archive contents, the version and help text,
check/run/compile JSON reports, and exact native output. The required output
is `55`, `ripe pear`, `pear`, `true` and `42` on separate lines. The last
two values check a Unicode pattern and a captured group in the installed runtime.
These observations establish the local native archive journey, not GitHub
Actions execution or release publication.

The workflow's smoke job runs on a separate Ubuntu runner without checking out
source. This prevents a build-agent runtime path from making a broken archive
appear usable. Its success is separate CI evidence; local tests alone must not
be described as a completed Actions run. WASI is optional and is not exercised
by the release smoke test.
