"""Read process memory, CPU use and thread names from outside the process."""

import ctypes
import os
import pathlib
import sys
import time

MACOS = sys.platform == "darwin"


class Unavailable(Exception):
    """A necessary build, program or host observation does not exist."""


class _Usage(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (name, ctypes.c_uint64)
        for name in (
            "user", "system", "package_wakeups", "interrupt_wakeups", "pageins", "wired",
            "resident", "footprint", "started", "exited", "child_user", "child_system",
            "child_package_wakeups", "child_interrupt_wakeups", "child_pageins", "child_elapsed",
            "disk_read", "disk_written", "qos_default", "qos_maintenance", "qos_background",
            "qos_utility", "qos_legacy", "qos_initiated", "qos_interactive", "billed", "serviced",
            "logical_writes", "peak_footprint", "instructions", "cycles", "billed_energy",
            "serviced_energy", "interval_footprint", "runnable",
        )
    ]


class _TaskInfo(ctypes.Structure):
    _fields_ = [
        (name, ctypes.c_uint64)
        for name in ("virtual", "resident", "user", "system", "threads_user", "threads_system")
    ] + [
        (name, ctypes.c_int32)
        for name in (
            "policy", "faults", "pageins", "cow_faults", "messages_sent", "messages_received",
            "mach_calls", "unix_calls", "switches", "threads", "running", "priority",
        )
    ]


class _ThreadInfo(ctypes.Structure):
    _fields_ = [("user", ctypes.c_uint64), ("system", ctypes.c_uint64)] + [
        (name, ctypes.c_int32)
        for name in ("cpu", "policy", "state", "flags", "sleep", "current", "priority", "highest")
    ] + [("name", ctypes.c_char * 64)]


class _Timebase(ctypes.Structure):
    _fields_ = [("numerator", ctypes.c_uint32), ("denominator", ctypes.c_uint32)]


_USAGE_V4, _TASK_INFO, _THREAD_INFO, _THREAD_LIST = 4, 4, 5, 6
_system = ctypes.CDLL(None, use_errno=True)
if MACOS:
    _system.proc_pidinfo.argtypes = [
        ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_void_p, ctypes.c_int,
    ]
    _timebase = _Timebase()
    _system.mach_timebase_info(ctypes.byref(_timebase))


def _info(pid, flavor, argument, buffer):
    size = _system.proc_pidinfo(pid, flavor, argument, ctypes.byref(buffer), ctypes.sizeof(buffer))
    if size <= 0:
        raise Unavailable(f"cannot read process {pid}")
    return size


def _macos_sample(pid):
    usage, task = _Usage(), _TaskInfo()
    if _system.proc_pid_rusage(pid, _USAGE_V4, ctypes.byref(usage)):
        raise Unavailable(f"cannot read process {pid}")
    _info(pid, _TASK_INFO, 0, task)
    ticks = (usage.user + usage.system) * _timebase.numerator / _timebase.denominator
    return {
        "resident": usage.resident,
        "private": usage.footprint,
        "reserved": task.virtual,
        "cpu_seconds": ticks / 1e9,
        "switches": task.switches,
        "threads": task.threads,
    }


def _macos_threads(pid):
    handles = (ctypes.c_uint64 * 8192)()
    count = _info(pid, _THREAD_LIST, 0, handles) // ctypes.sizeof(ctypes.c_uint64)
    names = []
    for handle in handles[:count]:
        thread = _ThreadInfo()
        try:
            _info(pid, _THREAD_INFO, handle, thread)
        except Unavailable:
            continue  # The thread ended after the list was made.
        names.append(thread.name.decode(errors="replace"))
    return names


def _fields(path):
    lines = pathlib.Path(path).read_text().splitlines()
    return {key: value.split() for key, _, value in (line.partition(":") for line in lines)}


def _linux_switches(pid):
    total = 0
    for task in pathlib.Path(f"/proc/{pid}/task").iterdir():
        try:
            status = _fields(task / "status")
        except FileNotFoundError:
            continue
        total += int(status["voluntary_ctxt_switches"][0])
        total += int(status["nonvoluntary_ctxt_switches"][0])
    return total


def _linux_sample(pid):
    status, memory = _fields(f"/proc/{pid}/status"), _fields(f"/proc/{pid}/smaps_rollup")
    after_name = pathlib.Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()
    private = int(memory["Private_Clean"][0]) + int(memory["Private_Dirty"][0])
    return {
        "resident": int(memory["Rss"][0]) * 1024,
        "private": private * 1024,
        "reserved": int(status["VmSize"][0]) * 1024,
        "cpu_seconds": (int(after_name[11]) + int(after_name[12])) / os.sysconf("SC_CLK_TCK"),
        "switches": _linux_switches(pid),
        "threads": int(status["Threads"][0]),
    }


def _linux_threads(pid):
    names = []
    for task in pathlib.Path(f"/proc/{pid}/task").iterdir():
        try:
            names.append((task / "comm").read_text().strip())
        except FileNotFoundError:
            continue
    return names


def sample(pid):
    """Return memory in bytes, CPU seconds, context switches and the thread count."""
    try:
        return _macos_sample(pid) if MACOS else _linux_sample(pid)
    except (FileNotFoundError, ProcessLookupError) as error:
        raise Unavailable(f"cannot read process {pid}") from error


def threads(pid):
    return _macos_threads(pid) if MACOS else _linux_threads(pid)


def workers(names):
    return sum(name.startswith("pear-worker") for name in names)


def settle(pid, seconds=3.0):
    """Wait until the process stops running. Return false if it does not stop."""
    deadline, still, before = time.monotonic() + seconds, 0, sample(pid)["switches"]
    while time.monotonic() < deadline:
        time.sleep(0.02)
        after = sample(pid)["switches"]
        still = still + 1 if after == before else 0
        if still == 3:
            return True
        before = after
    return False


def idle_use(pid, seconds=0.5):
    """Measure CPU use and context switches while all tasks wait."""
    before, started = sample(pid), time.monotonic()
    time.sleep(seconds)
    after = sample(pid)
    return {
        "window_seconds": time.monotonic() - started,
        "cpu_seconds": after["cpu_seconds"] - before["cpu_seconds"],
        "switches": after["switches"] - before["switches"],
    }
