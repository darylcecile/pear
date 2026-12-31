# User interface verification and durable decisions

## Data flow

`std.ui` programs pass through four stages:

1. The parser reads `view`, child blocks and keyed loops as syntax nodes.
2. `crates/pear-checker/src/views.rs` lowers them to normal Pear functions.
   The complete checker then checks the lowered code.
3. `stdlib/std/ui.pr` calls typed runtime operations. Their C boundary is
   `runtime/ui/pear_ui.h`.
4. `crates/pear-ui-host` keeps the widget tree. It does layout, text,
   drawing, input and accessibility.

## Passes

An update pass runs one pending action, then stops building.
A build pass runs without actions and commits the frame.
Views can run many times. An action runs once for each event.
The checker rejects changes and effects while a view builds.

Each `ui.run`, `ui.draw` and `ui.test` call is a separate root.
State belongs to its root. A test must therefore reuse one `ui.draw` call.

## Boundary rules

The checker trusts the runtime binding. The binding must check each tag,
number, length and handle. A panic must not cross the C boundary.
The host never calls Pear code. Only the main task can use a window.

## Checks

`groundwork verify ui-gpu` runs the [GPU example](../../examples/ui/gpu.pr)
through `pear run` on an offscreen adapter. Inspect `waves.png` for the
heading and a luminous wave crossing the blue-to-green rectangle. Check
`coast.png` for a sunset, curved shoreline and clipped reflection. The
pixel test checks the order of ordinary widgets, a clipped triangle and an
image. A software adapter exercises WGSL, not Metal or DX12 interop.

Most `ui-*` checks use headless windows. Two checks open native windows:

- `ui-session-native` checks the window life cycle on macOS. It also replays
  input method, preference and scale events.
- `ui-linux-desktop` runs `bash .groundwork/scripts/check-ui-linux.sh`.
  Use the Ubuntu packages in the Linux desktop step of `release.yml`.
  The check starts Xvfb and a private D-Bus session. Mesa draws the window
  before and after the test destroys the GPU device. A separate AT-SPI client
  checks control names and roles and clicks **Add book**. IBus composes `é`
  in **New book**. The check reads the field bounds after an external resize
  and a change from 96 to 144 DPI. It does not move the window. The probe
  checks Pear's scale and the field width after the click.
  Inspect `native-ui.png` and `linux-ui.log`.

After an X11 DPI change, winit 0.30 `scale_factor()` keeps the old value until
the window moves. Thus Pear keeps the scale from the last `ScaleFactorChanged`.
The first move after the change makes winit send the scale again, and the
window grows by 1.5 times a second time. This is a winit fault. Do not hide
it in the driver. The fix is open upstream:
<https://github.com/rust-windowing/winit/pull/4852>.

Before a release, check spoken screen-reader output and live window resize on
physical Linux and macOS desktops. Move a window between monitors. Check
Wayland separately. The software GPU test does not cover hardware failure.

User documentation is in `docs/ui.md`. Its performance numbers are targets.
Do not change them to results without a saved measurement.
