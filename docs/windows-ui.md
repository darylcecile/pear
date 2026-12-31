# Windows UI host (experimental)

The Windows target builds the UI host with Direct3D 12. It does not build a
Windows edition of the Pear compiler or its full C runtime. Those still need
Unix APIs for threads, terminals, networking and dynamic loading. In particular,
this is not a Windows `pear run` or `pear compile` distribution.

Use an x64 Visual Studio Developer Command Prompt with a Windows SDK, Clang
on `PATH`, and Rust 1.96 or newer for `x86_64-pc-windows-msvc`. From the
repository root, run:

```bat
cargo build --locked --release -p pear-ui-host
```

Include [pear_ui.h](../runtime/ui/pear_ui.h) in a C or C++ program. Link
`target\release\pear_ui_host.dll.lib` and put `pear_ui_host.dll` beside the
executable. Use the same DLL for [native GPU callbacks](native-gpu.md).
`pear_ui_host.lib` is a static archive, not the DLL import library. Do not
link a separate host copy into an extension. Load the DLL on the main thread
and keep it loaded. Open, use and close native windows on that thread.

## Check the host

On an interactive Windows desktop with a DX12 adapter, run:

```bat
.groundwork\scripts\check-ui-windows.cmd
```

The script builds in `target\windows-ui\release`. It links the C layout and
click test to the DLL. A C++ client then checks the DX12 device, command queue
and render target during a headless screenshot (`dx12.png`). It inspects
the handles without drawing. The native probe opens three windows in sequence,
checks idle CPU usage, resize, minimize and restore, and posts `WM_CLOSE`.
Inspect `native-ui.png` in the same folder. Do not interact with the probe
during the idle check.

The probe uses simulated input method and preference events. Check real IME
input, clipboard, Narrator, and changes between monitors separately. A
cross-target Rust check alone does not verify DLL linking or GPU presentation.
