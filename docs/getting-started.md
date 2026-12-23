# Start with Pear

Pear uses Rust for the compiler and LLVM for generated code.
Install Rust and an LLVM 20.1 toolchain.
The LLVM development files must include `llvm-config`.
Use the backend tool paths described in [Tools](tools.md).

Build the command:

```sh
cargo build -p pear-cli --bin pear
```

Create `main.pr`:

```pear
fn fib(n: Nat) -> Nat {
  var (a, b) = (0, 1)
  repeat n {
    (a, b) = (b, a + b)
  }
  return a
}

log(fib(10))
```

Check and run the source:

```sh
target/debug/pear check main.pr
target/debug/pear run main.pr
```

The required output is `55`.
`run` uses LLVM ORC. It does not use a source interpreter.

Build a native executable:

```sh
target/debug/pear compile main.pr -o ./main
./main
```

Build a WebAssembly module:

```sh
target/debug/pear compile main.pr --target wasm -o main.wasm
wasmtime main.wasm
```

WebAssembly needs `wasm-ld`, a WASI sysroot, and a WASI host.
The compiler reports a tool failure if a required component is not available.
Do not treat a successful source check as evidence of a working target.

Read [Language](language.md) for syntax.
Read the [standard-library source](standard-library.md#read-the-source) for
module, function, effect, and String prototype examples.
The compiler bundles these Pear modules. Imports work outside the source checkout.
Try [beginner_values.pr](../examples/beginner_values.pr) for text cleanup,
checked number conversion, and non-mutating Int, Nat, and Bool methods:

```sh
target/debug/pear run examples/beginner_values.pr
```

For UTC dates and non-mutating date arithmetic, read [DateTime](datetime.md)
and run `target/debug/pear run examples/datetime_values.pr`.

Read [Tools](tools.md) for diagnostics, proof results and cache options.
Run the acceptance tests to check the current build:

```sh
cargo test -p pear-cli --test acceptance
```

These tests include every case in `examples/expected.json`.
The manifest contains requirements, not saved test results.
