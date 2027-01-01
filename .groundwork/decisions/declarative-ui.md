# Declarative UI: checked views, retained host tree, Rust host

- Status: implemented and checked on macOS arm64 and Linux arm64 (X11 under
  Xvfb). The Linux x86_64 CI job includes the same X11 check. It uses Mesa,
  AT-SPI and IBus. It checks resize, DPI changes and simulated device loss.
  After an X11 DPI change, the first window move grows the window again. This
  is a winit fault. See the [ui guide](../guides/ui.md#checks).
  Wayland, spoken output and physical monitor changes still need manual checks.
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

Text contrast:

- `Tree::aim` stores one backdrop per node: the solid colour behind its content,
  and its opacity. The painter, field hints and `ui.audit` read this value.
- Pick theme text against the fill blended over the backdrop. Check hover and
  press shades against the composited colour.
- For a stack child, use the topmost earlier sibling that paints a visible fill
  and covers it. Otherwise use the parent. Search at most 8 filled layers, so
  `aim` stays linear.
- After layout or a finished move, re-aim looks only if a filled stack layer was
  compared. Idle frames do no extra work.
- Known approximations: partly covering layers, canvas drawings and fills inside
  a layer are not modelled.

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

Window scale:

- Pear keeps its own scale from `ScaleFactorChanged`. It uses that scale for
  resize, pointer, wheel, AccessKit and the IME area (in physical pixels).
- Reason: winit 0.30.13 on X11 keeps a stale `scale_factor()` after an in-place
  DPI change. The [winit fix](https://github.com/rust-windowing/winit/pull/4852)
  is open at time of writing.

## Decision 4: composite vector commands in canvas-local layers

Keep the existing paint struct and the fast GPU path for simple canvases.
When a canvas uses a vector command, rasterize its visible 2D layer with
tiny-skia at the window scale. This keeps paths, clipping and blend modes
consistent across backends. A GPU command ends the current layer so that
its pixels stay in command order. Blend modes do not sample other widgets
or earlier GPU draws. The cost is a pixel buffer and texture upload per
visible layer. The [Painter guide](../../docs/ui.md#paths-gradients-and-images)
describes the input format and layer boundaries.

## GPU drawings share the compositor

The host records shader draws at their position in the scene. It binds the
canvas pipeline between ordinary UI batches, so a shader cannot clear the
window or cover a later widget. On animated frames the host updates time
without running a Pear view or action. A device replacement discards GPU
objects and rebuilds them from the retained scene. Trusted native callbacks
draw into a separate texture on the same queue; Pear never holds a native
pointer. See [GPU drawing](../../docs/gpu.md).

## Not included

- WebAssembly. `pear compile --target wasm` rejects `std.ui`.
- Mobile and a Windows compiler distribution. The experimental
  [Windows host](../../docs/windows-ui.md) uses DX12 only so that native GPU
  callbacks receive DX12 objects even if Vulkan is installed. Its C clients
  share one host DLL and one thread-local callback registry. The general C
  runtime still needs Unix APIs.
- Rich text with styled runs or inline links. `Text` draws one style.
- Menus, dialogs, file pickers, tables and drag and drop. `std.desktop` stays
  for native GTK and AppKit controls.
- Loading data in the background for a view.
- A dark theme or system motion settings in headless windows. They always use
  the light theme and reduced motion.

Successor: none.
