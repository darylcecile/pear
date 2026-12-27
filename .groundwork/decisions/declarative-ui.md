# Declarative UI: checked views, retained host tree, Rust host

- Status: implemented and checked on macOS arm64. The Linux x86_64 code has not
  run on a real Linux desktop.
- Scope: `view` syntax, `crates/pear-checker/src/views.rs` and `views/**`,
  `stdlib/std/ui.pr`, `runtime/ui/`, `crates/pear-ui-host`.
- User guide: [docs/ui.md](../../docs/ui.md). Behaviour guide: [ui](../guides/ui.md).

## Decision 1: views lower to ordinary checked Pear

`lower_views` runs after `expand_macros` (`crates/pear-checker/src/lib.rs`).
It rewrites each `view`, widget call, child block, action and keyed `for` into
plain functions and `std.ui` calls. Then the complete normal checker runs on
the result.

- An action is an `if` statement in the view body, not a stored closure. It
  needs no captured variables and no allocation.
- View state is a `var` that `ui.restore` and `ui.keep` move in and out of the
  host. Each site id is exact, so a stored value always has the same type.
- View-only rules get their own codes, `P610` to `P619`. Spans point at the
  user's source.

Reason: ownership, borrowing, effects, refinements and contracts already exist.
Reusing them on lowered code means no second set of rules to keep correct.
A program without view syntax does not change.

Consequence: some mistakes in a view report an ordinary code, for example
`P204` for `ui.click(mut window, ui.find(window, ...))`. The docs show the fix.

## Decision 2: immediate-style builds with a retained native tree

Each pass runs the view from the top, like an immediate-mode UI. An update pass
runs the action that an event targets. A build pass then writes a complete frame.
The host keeps the previous tree, compares the new frame by site and key, and
repeats layout, text shaping and drawing only for changed parts.

Reason: the view code stays simple (no subscriptions and no manual invalidation),
and the host still keeps focus, scroll, text cursor, hover and animation state.
Those run in the host with no Pear code. An idle window draws no frames.

Consequences:

- A change runs the whole view again. `cached view`, `LazyColumn` and `Signal`
  limit that work. See [Performance](../../docs/ui.md#performance).
- Two rows with the same key are a runtime error, so state cannot move to the
  wrong row.
- The 4 ms target for 1,000 widgets in [performance](../../docs/performance.md#user-interface-targets)
  is a target. The ignored host test `measures_frames` measures the host only.

## Decision 3: a Rust host behind one C ABI

`crates/pear-ui-host` builds a static and a shared library. Pear calls it only
through `runtime/ui/pear_ui.h` (`PEAR_UI_ABI 1`) and `runtime/ui/bindings.c`.
`pear run` loads the shared library. `pear compile` links the static library.

Reason: Rust has maintained crates for each part: winit (windows and input),
wgpu (GPU drawing), taffy (layout), parley and swash (text) and AccessKit
(screen readers). Writing these in C or in Pear is a large and risky job.

Safety limits, because the checker cannot prove the host:

- Every module except `abi.rs` has `forbid(unsafe_code)`.
- `abi.rs` checks every tag, number, length and handle, and stops panics with
  `catch_unwind`.
- The host never calls Pear code. A native window opens only on the main thread.

## Not included

- WebAssembly. `pear compile --target wasm` rejects `std.ui`.
- Windows and mobile.
- Rich text with styled runs or inline links. `Text` draws one style.
- Menus, dialogs, file pickers, tables and drag and drop. `std.desktop` stays
  for native GTK and AppKit controls.
- Loading data in the background for a view.
- A dark theme or system motion settings in headless windows. They always use
  the light theme and reduced motion.

Successor: none.
