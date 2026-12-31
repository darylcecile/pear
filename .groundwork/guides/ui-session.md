# Host session and native checks

## Boundary and identity

`runtime/ui/pear_ui.h` defines the C layout. `abi.rs::c_contract` compiles
C size, alignment and field-offset assertions against Rust's `repr(C)` types.
With `PEAR_UI_C_LIB` set, it also links and runs the C program. Unix builds add
AddressSanitizer and UndefinedBehaviorSanitizer. The [Windows check](../../docs/windows-ui.md#check-the-host)
uses the MSVC import library and a separate DX12 callback client.
C callers must provide valid readable input
buffers and writable outputs; the host cannot prove arbitrary address validity.
It checks nulls, alignment, bounds, tags, UTF-8 and finite numeric values.

An opaque window handle belongs to its opening thread. Native windows open on
the main thread. No function dereferences a handle. Each boundary call catches
panics and marks its window unusable after a panic.

Event text belongs to the current pass and lives until the next `pear_ui_pass`
or close. Accessibility snapshots live at least until the next host call.

Scopes use exact parent/site/key identities. Each event runs an update pass and
then a build pass. The build prunes removed nodes before the next queued event.
An update can stop with open scopes; a build must be balanced. Reusing a scope
replays its flat retained log. Node kinds cannot change at an existing identity.

## Native presentation

`window.rs` uses winit 0.30's event pump with `ControlFlow::Wait`. A wake delay
comes only from `Tree::tick`. GPU presentation runs inside `RedrawRequested`,
as required by macOS's synchronous `drawRect` callback. The window retains the
last scene for OS redraws. An unchanged commit does not request presentation.
Occlusion cancels timed wakeups. The next visible event resumes rendering.

The accesskit adapter is installed before the window becomes visible.
Mundy supplies initial preferences and subsequent preference notifications.
The native clipboard is opened only for an explicit copy, cut or paste.

Source references for non-local platform behavior:
- winit 0.30.13: `platform/pump_events.rs`,
  `platform_impl/linux/{wayland/event_loop/mod.rs,x11/mod.rs}`. Both Linux
  pumps combine `ControlFlow::Wait` with the caller's optional timeout.
- accesskit_winit 0.34.3: `Adapter::with_event_loop_proxy`.
- arboard 3.7.0: `common.rs::Error` and text-only feature configuration.

## Reproduce

Run `groundwork verify ui-session-contract ui-session-quality ui-session-frame`.
On macOS also run `groundwork verify ui-session-native`.

`ui-session-native` opens three probe-owned windows and closes each. It measures
process CPU and frame count for three idle seconds, uses native size/minimize
requests and the close-button action, and activates accesskit through our own
NSView. Native mutations run inside a user-event callback: AppKit can emit
events synchronously, so winit's pump must have its handler installed.
The check never reads or writes the user's clipboard. Clipboard behavior uses
the private headless clipboard. Tab and Return are AppKit key events which the
probe sends to its own window. Pointer, wheel, focus, IME, preference and
scale-change payloads are synthetic; they use the production handlers. The saved
PNG uses the same scene and renderer as the native window. Inspect it separately
from the command result.

The probe is the test target `tests/native.rs`, behind the feature `native-check`.
`cargo test --all-features` and the coverage check thus open its windows and need a
display. Plain `cargo test` does not. Without a path the probe writes its PNG to a
temporary folder.

`tests/gallery.rs` draws each widget kind and state in each theme, without a window.
To see the pictures, give an existing folder with an absolute path:
`PEAR_UI_GALLERY="$PWD/target" cargo test -p pear-ui-host --test gallery`.

Linux runtime behavior, a physical live-resize drag, real monitor switching,
real IME selection and user system-preference changes need separate observation.
Do not report the synthetic checks as those observations.

## Frame workload

`cargo bench -p pear-ui-host --bench frame -- 1000 240` measures
process CPU across session calls, commit, tick and scene creation. It excludes
GPU presentation. A clipped column contains 1,000 retained labels and one parent.
One label changes each frame. Thirty warmup frames precede 240 measured frames.
Repeat with `10000` to check scaling. The benchmark reports p50 and p95, not just
an average. Keep machine/workload details with any reported measurements.
