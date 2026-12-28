# Immutable structs and value storage

Status: accepted.

## Decision

Use `struct` for a distinct, copyable type with named, read-only fields.
Keep `class` for custom construction, mutable state and resource cleanup.
The [language reference](../../docs/language.md#03-structs-classes-and-prototypes)
shows both forms.

The parser sets `is_struct` on the existing `StmtKind::Class` declaration.
This keeps one path for type names, constructor arguments, field access,
`with` and prototype methods. The checker enforces immutability through
nested fields. It rejects cycles so that each value has a finite layout.
Structs cannot own resources or have custom destructors.
An implicit copy must not create another owner of a resource.

## Consequences

The backend can use scalar fields directly for small structs and plain
classes. It can also store eligible struct elements inline in a typed list.
This avoids a separate runtime object for each such value.
Other uses keep the boxed ABI. The runtime allocates a boxed object and
its field slots together to avoid a separate allocation for the slots.
The storage choice does not change the copy or ownership rules.

See [constructor and ownership rules](language-gaps.md),
[checked field types](checker-call-contracts.md) and
[backend and runtime ABI](llvm-backends.md).
