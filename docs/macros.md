# Annotations and macros

Use a function for work that the program must do.
Use an annotation to describe a declaration.
Use a macro when several declarations need the same extra code.

| Form | Purpose | When it takes effect |
| --- | --- | --- |
| `annotation flag(spelling: String) on field` | Define data for a field. | The compiler checks each use. |
| `macro get(path: String) on function { ... }` | Add functions to a module. | The compiler generates and checks the functions. |
| `@get("/health")` | Apply the macro to the next declaration. | The program calls the generated functions explicitly. |
| `#runtime.bindings.net` | Bind native operations in a bundled module. | The compiler resolves the binding. Application code cannot use it. |

## Add a function

Save this example as `main.pr`:

```pear
macro http.get(path: String) on function {
  fn matches_$target(method: String, url: String) -> Bool {
    method == "GET" and url == $path
  }
}

@http.get("/health")
fn health() -> String {
  "ok"
}

if matches_health("GET", "/health") {
  log(health())
}
```

Run `pear run main.pr`. The program prints `ok`.
The macro adds this function. It does not change `health`.

```pear
fn matches_health(method: String, url: String) -> Bool {
  method == "GET" and url == "/health"
}
```

`$target` inserts the original name. A prefix such as `matches_` forms a new name.
`$name` inserts the name as a string. `$path` inserts the argument as a literal.
Text inside a string is not a slot. For example, `"$path"` stays `"$path"`.

The annotation does not open a socket or register a route.
See the [web example](services.md) for a router that uses this pattern.

## Describe fields and methods

Use `annotation` when you need data but no additional code.
This example makes a list of flags for a help message:

```pear
annotation flag(spelling: String) on field

macro help on class {
  fn flags() -> List[String] {
    $values(flag, spelling)
  }
}

@help
class Options {
  @flag("--port")
  let port: Nat = 8080
}

log(Options().flags()[0])  // --port
```

`$members(flag)` gives the names of marked fields or methods as strings.
`$values(flag, spelling)` gives their `spelling` arguments.
Both use declaration order. Only a class macro can read this data.
Define the member annotation in the same module as the class macro.

To generate one block of statements per member, use `$each`.
This part of [the router](../examples/web/router.pr) adds a check for each
method with `@http.get`:

```pear
$each(get) {
  if path == $prefix + $value(path) {
    return http.response("200 OK", self.$member())
  }
}
```

`$member` inserts the method name. `$value(path)` inserts the path from `@http.get`.
`$prefix` comes from `@http.controller`. No matching members means no statements.
Do not nest member queries. See [Define a controller](services.md#define-a-controller).

Use `on field` or `on method` to add a method to the enclosing class.
Use `self.$target` to read the field or `self.$target()` to call a method.
Use `on class` to add methods once per class.
An annotation goes before an explicit field, not a constructor parameter.

Read [the definitions](../examples/macros/options.pr) and
[their uses](../examples/macros/main.pr). Run them together:

```sh
pear run examples/macros/main.pr
```

Expect `--verbose`, `port`, `verbose=false` and `10` on separate lines.

## Share a macro

Use `export macro` or `export annotation` to share a declaration.
Import its module with `import options as cli`. Use `@cli.help`.
Alternatively, use `import options.{help}` and `@help`.

Names in a generated function resolve where you **use** the macro.
Make its dependencies available in that module.
Use a distinctive prefix for generated names. Duplicate declarations fail the check.
Use `export fn` in a function template only to expose the new function to other modules.

## Inspect the result

```sh
pear expand examples/web/main.pr
pear expand examples/web/main.pr --json
```

The text shows the additions, not a replacement for the file.
Each JSON `expansions` item identifies the annotation, arguments, target,
source range, definition, generated names and Pear source.
A metadata annotation generates no source.
Errors in generated bodies point to the annotation. Check the template before editing.

## Limits

Pass positional `String`, `Bool`, `Int` or `Nat` literals. Do not pass calls.
For example, use `@http.get("/health")`, not `@http.get(readPath())`.
Optional parameters need literal defaults. Put them after required parameters.
Do not use `mut` or `take` in a macro parameter list.
The names `target`, `name`, `members`, `values`, `each` and `member` are reserved for slots.
Import [`test`](testing.md) from `std.testing` to mark a test.

A template contains only function definitions. It cannot run a build script,
read files, call a service, or expand another annotation.
One module can have up to 4096 annotations. The compiler limits argument
text, including defaults, to 1 MiB. Generated source has a separate 1 MiB limit.

Generated code can do work **when called**. Normal ownership, effect,
failure and proof checks apply. Put `uses` on a generated function that
needs an effect. A module such as `std.net` is not an effect.

## Runtime bindings

In [the bundled network module](../stdlib/std/net.pr),
`#runtime.bindings.net` gives the native operations the local name `runtime`.
`#runtime.bindings.convert as conversion` selects a different name in the prelude.
This is a compiler directive, not a macro or a file import.

In an application, use `import std.net as net`. The compiler checks and
compiles the public Pear functions. You cannot define a `#` directive,
import `pear.runtime.net`, or obtain a binding by naming your module `std.net`.
