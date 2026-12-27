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

The `ui-*` checks need no display. They use headless windows.
Before a release, also use a real window with the keyboard and a screen reader
on Linux x86_64 and macOS arm64. Record these results separately.

User documentation is in `docs/ui.md`. Its performance numbers are targets.
Do not change them to results without a saved measurement.
