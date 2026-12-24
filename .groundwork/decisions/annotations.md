# Separate compiler bindings from application annotations

## Decision

Use `#runtime.bindings.<namespace>` only in trusted bundled source. It
selects `runtime` or an explicit alias. No application can define a directive.
This replaces the private import spelling in the
[source standard library decision](source-standard-library.md).
Keep the exact module, source and path check, public Pear bodies, native
identities and Files provider boundary. `uses` still lists effects.

Use `@` for source-defined metadata and additive, typed templates. The only
inputs are declarations, literal arguments and explicitly marked members.
Templates cannot execute the host compiler, invoke Pear code at build time,
rewrite bodies or recursively expand annotations. Limit each module to 4096
sites, 1 MiB of resolved arguments and 1 MiB of generated source.
Check names at the use site. Additions cannot hide core or prelude functions.
Generate before incremental queries. Keep normal checks and proof gates.
`pear expand` exposes the generated code and both source locations.

## Consequences

Applications start services explicitly. Controllers dispatch to ordinary
methods on the selected instance. The test runner recognizes the resolved
`std.testing.test` declaration, not a reserved spelling or a comment.
Each test gets its own runtime context. Propagate a result that can contain
`std.testing.AssertionError` or inspect it with `match`. A saved result must
not disappear on reassignment or scope exit. Other errors keep their usual rules.
Arguments belong to an execution, not an artifact. TCP listeners use linear
sockets. WASI keeps explicit network capability failures.

See [CLI journeys](../guides/cli.md#commands) and
[runtime checks](../guides/runtime.md#libraries-and-platforms).
