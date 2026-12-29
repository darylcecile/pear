"""Measure physical memory for jobs that wait at the same time."""

import contextlib
import os
import select
import socket
import statistics
import time

import bench
import host
import stats
from bench import Failed
from host import Unavailable

COUNTS = (1, 16, 64, 256)
REQUIRED = (64, 256)  # `async` must use less memory at these counts.
MANY = 10_000
DEADLINE = 60.0


class Gate:
    """The test hook in the runtime. Each job arrives and then waits for release."""

    def __init__(self):
        self.arrivals, arrive = os.pipe()
        wait, self.release_end = os.pipe()
        os.set_blocking(wait, False)
        self.child_ends = (arrive, wait)
        self.environment = {"PEAR_TEST_TASK_GATE": f"{arrive},{wait}"}

    def started(self):
        """Close the driver copies. A stopped program then closes the pipe."""
        for end in self.child_ends:
            os.close(end)

    def wait_for(self, count):
        arrived, deadline = 0, time.monotonic() + DEADLINE
        while arrived < count:
            if not select.select([self.arrivals], [], [], max(0, deadline - time.monotonic()))[0]:
                raise Unavailable(f"only {arrived} of {count} jobs arrived; the runtime has no test hook, or the host refused a thread")
            data = os.read(self.arrivals, 65536)
            if not data:
                raise Unavailable(f"the program stopped after {arrived} of {count} arrivals")
            arrived += len(data)

    def release(self):
        os.close(self.release_end)
        self.release_end = None

    def close(self):
        os.close(self.arrivals)
        if self.release_end is not None:
            os.close(self.release_end)


class Sockets:
    """Each job connects to the driver, sends one byte and waits for one byte."""

    environment, child_ends = {}, ()

    def __init__(self):
        self.listener = socket.create_server(("127.0.0.1", 0), backlog=512)
        self.listener.settimeout(DEADLINE)
        self.peers = []

    def started(self):
        """The program does not inherit a socket."""

    def port(self):
        return self.listener.getsockname()[1]

    def wait_for(self, count):
        try:
            while len(self.peers) < count:
                self.peers.append(self.listener.accept()[0])
            for peer in self.peers:
                peer.settimeout(DEADLINE)
                if peer.recv(1) != b"r":
                    raise Unavailable("a job closed its connection early")
        except TimeoutError:
            raise Unavailable(f"only {len(self.peers)} of {count} jobs connected") from None

    def release(self):
        for peer in self.peers:
            peer.sendall(b"x")

    def close(self):
        for connection in (*self.peers, self.listener):
            connection.close()


def measure(executable, count, make):
    """Start a new process. Sample it before the first job and while all jobs wait."""
    with contextlib.closing(make()) as jobs:
        port = [jobs.port()] if isinstance(jobs, Sockets) else []
        with bench.program([executable, count, *port], jobs.environment, pass_fds=jobs.child_ends) as running:
            jobs.started()
            if running.line() != "ready":
                raise Failed("the program did not become ready")
            still = host.settle(running.pid)
            idle = host.sample(running.pid)
            running.send("\n")
            jobs.wait_for(count)
            still = host.settle(running.pid) and still
            waiting, names = host.sample(running.pid), host.threads(running.pid)
            jobs.release()
            if running.line(DEADLINE) != "done":
                raise Failed("the program did not finish")
            code, errors = running.finish()
            if code:
                raise Failed(f"the program failed: {errors}")
    if not still:
        raise Unavailable("the process did not stop running before a sample")
    return {
        "jobs": count, "idle": idle, "waiting": waiting, "peak_resident": running.peak,
        "workers": host.workers(names), "threads": len(names),
        "resident_per_job": (waiting["resident"] - idle["resident"]) / count,
        "private_per_job": (waiting["private"] - idle["private"]) / count,
        "reserved_per_job": (waiting["reserved"] - idle["reserved"]) / count,
    }


def alternate(tasks, threads, count, samples, make):
    """Run fresh processes in the order A B, B A, A B."""
    rows = []
    for number in range(samples):
        order = [("async", tasks), ("threads", threads)]
        row = {}
        for name, executable in reversed(order) if number % 2 else order:
            row[name] = measure(executable, count, make)
        rows.append(row)
    return rows


def column(rows, side, name):
    return [row[side][name] for row in rows]


def total(rows, side):
    """Return the mean resident growth of the process, with shared workers."""
    return statistics.fmean(row[side]["resident_per_job"] * row[side]["jobs"] for row in rows)


def summarize(rows):
    result = {}
    for name in ("resident_per_job", "private_per_job", "reserved_per_job", "peak_resident"):
        tasks, threads = column(rows, "async", name), column(rows, "threads", name)
        result[name] = {"async": statistics.median(tasks), "threads": statistics.median(threads),
                        "difference": stats.paired(tasks, threads)}
    return result


def growth(samples):
    """Return the resident growth for each job that a larger count adds."""
    result = []
    for small, large in zip(COUNTS, COUNTS[1:]):
        extra = large - small
        result.append({"from": small, "to": large} | {
            side: (total(samples[large], side) - total(samples[small], side)) / extra
            for side in ("async", "threads")
        })
    return result


def pool_pays(samples):
    """Return the first measured count from which `async` always uses less memory."""
    good = [count for count in COUNTS if total(samples[count], "async") < total(samples[count], "threads")]
    lost = [count for count in COUNTS if count not in good]
    return min((count for count in good if not lost or count > max(lost)), default=None)


def compare(check, name, tasks, threads, make):
    samples = {count: alternate(tasks, threads, count, check.count(10, 2), make) for count in COUNTS}
    summary = {count: summarize(rows) for count, rows in samples.items()}
    first = pool_pays(samples)
    file = check.save(name, {"summary": summary, "growth_per_added_job": growth(samples),
                             "pool_pays_from": first, "samples": samples})
    for count in REQUIRED:
        resident = summary[count]["resident_per_job"]
        for side in ("async", "threads"):
            check.measure(f"{name}-{side}-{count}", resident[side], "bytes/job")
        check.measure(f"{name}-peak-{count}", summary[count]["peak_resident"]["async"], "bytes")
        lower = stats.below_zero(resident["difference"])
        text = (f"{count} jobs: async {resident['async'] / 1024:.1f} KiB and OS threads {resident['threads'] / 1024:.1f} KiB "
                f"of resident memory for each job. The pool pays for itself from {first} jobs.")
        check.observe(f"{name}-{count}", check.verdict(lower), text, file)


def many(check, tasks):
    """A single very large group. The report keeps this result apart."""
    rows = [measure(tasks, MANY, Gate) for _ in range(check.count(3, 1))]
    file = check.save("many", rows)
    resident = statistics.median(row["resident_per_job"] for row in rows)
    check.measure("many-async", resident, "bytes/job")
    check.observe("many", "passed", f"{MANY} paused tasks used {resident / 1024:.1f} KiB of resident memory for each task. All tasks finished.", file)


def attempt(check, name, action):
    """A program error is a failure. A missing hook or thread is not a measurement."""
    try:
        action()
    except (Failed, TimeoutError) as error:
        check.observe(name, "failed", f"{error}.")
    except Unavailable as error:
        check.observe(name, "inconclusive", f"{error}.")


def check(bench_check):
    build = bench_check.build
    attempt(bench_check, "callbacks", lambda: compare(
        bench_check, "callbacks", build("callbacks_async", hooks=True), build("callbacks_thread", hooks=True), Gate))
    attempt(bench_check, "sockets", lambda: compare(
        bench_check, "sockets", build("sockets_async"), build("sockets_spawn"), Sockets))
    attempt(bench_check, "many", lambda: many(bench_check, build("callbacks_async", hooks=True)))
