"""Drive the native Pear probe on a private X11 desktop."""
from contextlib import ExitStack
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib


def wait_for(what, read, expected):
    deadline = time.monotonic() + 15
    while True:
        while GLib.MainContext.default().iteration(False):
            pass
        actual = read()
        if actual == expected:
            return
        if time.monotonic() >= deadline:
            raise TimeoutError(f"{what}: expected {expected!r}, got {actual!r}")
        time.sleep(0.05)


def output(*command):
    return subprocess.run(command, text=True, stdout=subprocess.PIPE).stdout.strip()


def desktop(start, config):
    start("openbox")
    wait_for("window manager", lambda: "_NET_WM" in output("xprop", "-root", "_NET_SUPPORTED"), True)
    config.write_text("Xft/DPI 98304\n")  # XSETTINGS uses 1024 units per DPI.
    settings = start("xsettingsd", "-c", config)
    start("ibus-daemon", "--xim", "--single", "--emoji-extension=disable")
    wait_for("96 DPI", lambda: output("dump_xsettings"), "Xft/DPI 98304")
    wait_for("XIM server", lambda: "@server=ibus" in output("xprop", "-root", "XIM_SERVERS"), True)
    subprocess.run(["ibus", "engine", "xkb:us::eng"], check=True)
    subprocess.run([
        "dbus-send", "--session", "--print-reply", "--dest=org.a11y.Bus",
        "/org/a11y/bus", "org.freedesktop.DBus.Properties.Set",
        "string:org.a11y.Status", "string:IsEnabled", "variant:boolean:true",
    ], check=True)
    return settings


def children(node):
    return (node.get_child_at_index(i) for i in range(node.get_child_count()))


def controls():
    for app in children(Atspi.get_desktop(0)):
        for window in children(app):
            if window.get_name() == "Pear Linux probe":
                assert window.get_role() == Atspi.Role.FRAME
                return {node.get_name(): node for node in children(window)}
    return {}


def check_tree():
    wait_for("AT-SPI tree", lambda: "Add book" in controls(), True)
    nodes = controls()
    field = nodes["New book"]
    button = nodes["Add book"]
    assert nodes["My reading list"].get_role() == Atspi.Role.HEADING
    assert nodes["Try Pear's native widgets"].get_role() == Atspi.Role.CHECK_BOX
    assert field.get_role() == Atspi.Role.ENTRY
    assert button.get_role() == Atspi.Role.PUSH_BUTTON
    assert button.get_localized_name(0) == "click"
    print("linux: AT-SPI heading My reading list, entry New book, "
          "checkbox Try Pear's native widgets, button Add book (click)")
    return field, button


def xdotool(*args):
    subprocess.run(["xdotool", *args], check=True)


def compose(window, field):
    xdotool("windowactivate", "--sync", window)
    wait_for("New book focus", lambda: field.get_state_set().contains(Atspi.StateType.FOCUSED), True)
    xdotool("key", "ctrl+shift+u", "e", "9")
    wait_for("preedit", lambda: Atspi.Text.get_text(field, 0, -1), "Read one chapterue9")
    xdotool("key", "space")
    wait_for("commit", lambda: Atspi.Text.get_text(field, 0, -1), "Read one chapteré")


def resize(window, field, config, settings):
    def width():
        return field.get_extents(Atspi.CoordType.WINDOW).width

    assert width() == 592
    xdotool("windowsize", window, "800", "480")
    wait_for("resized entry width", width, 752)
    print("linux: X11 resize 640x400 -> 800x480; New book width 592 -> 752")
    config.write_text("Xft/DPI 147456\n")
    settings.send_signal(signal.SIGHUP)
    wait_for("144 DPI", lambda: output("dump_xsettings"), "Xft/DPI 147456")
    wait_for("scaled entry inset", lambda: field.get_extents(Atspi.CoordType.WINDOW).x, 36)
    wait_for("scaled entry width", width, 1128)
    print("linux: Xft/DPI 96 -> 144; New book width 752 -> 1128")


def exercise(config, settings):
    field, button = check_tree()
    window = output("xdotool", "search", "--onlyvisible", "--name", "^Pear Linux probe$")
    compose(window, field)
    resize(window, field, config, settings)
    assert button.do_action(0)


def stop(child):
    child.terminate()
    try:
        child.wait(timeout=3)
    except subprocess.TimeoutExpired:
        child.kill()


def main(out):
    with (out / "native-build.jsonl").open() as log:
        artifacts = map(json.loads, log)
        binary = next(
            a["executable"] for a in artifacts
            if a.get("executable") and a["target"]["name"] == "native"
        )
    config = Path(os.environ["XDG_RUNTIME_DIR"]) / "xsettings"
    with ExitStack() as stack:
        def start(*args):
            child = stack.enter_context(subprocess.Popen(args))
            stack.callback(stop, child)
            return child

        settings = desktop(start, config)
        probe = start(binary, out / "native-ui.png")
        exercise(config, settings)
        if probe.wait(timeout=15) != 0:
            raise RuntimeError(f"native probe exited with {probe.returncode}")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
