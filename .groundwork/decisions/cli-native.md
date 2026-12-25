# Stream input and call host-selected native adapters

Status: implemented for CLI programs.

The main task owns a bounded input buffer and the normal exit status.
Returning a status after cleanup keeps errors, task joins, destructors and
recording intact, including in the embedded JIT. Remove detached owners from
frames in order so stream loops do not scan a growing history of dead values.

Pear cannot check the calling convention or lifetimes of arbitrary C symbols.
Use one versioned, synchronous byte interface per host-enabled library. Cache
each handle for one execution. This requires a trusted adapter for an existing
library, not a new dependency for Pear. It does not isolate C code. WASI has
no native loader. See [the public contract](../../docs/cli-programs.md).
