"""Check that one worker can serve task B while task A waits."""

import contextlib
import os
import socket
import statistics
import time

import bench
import host
from bench import Failed
from host import Unavailable

TASK_TIMEOUT = 5.0
B_DEADLINE = 4.0  # Task B must finish well before the socket timeout of task A.
ROUNDS = 50
IDLE_CPU_SECONDS = 0.005
IDLE_SWITCHES = 20  # A 10 ms poll needs 40 or more. libcurl slowly polls its own resolver thread.
COMPUTE_DEADLINE = 60.0
ONE_WORKER = {"PEAR_WORKERS": "1"}
RUNNING = ("thread", "compute")


def require(condition, message):
    if not condition:
        raise Failed(message)


class Peer:
    """A driver socket with line input and a deadline for each operation."""

    def __init__(self, connection, seconds=B_DEADLINE):
        self.connection, self._pending = connection, b""
        connection.settimeout(seconds)

    def line(self):
        while b"\n" not in self._pending:
            data = self.connection.recv(65536)
            if not data:
                raise Failed("the program closed the connection early")
            self._pending += data
        line, _, self._pending = self._pending.partition(b"\n")
        return line.decode()

    def send(self, text):
        self.connection.sendall(text.encode())

    def silent(self):
        """Return true if the program sent nothing."""
        self.connection.setblocking(False)
        try:
            self._pending += self.connection.recv(65536)
        except BlockingIOError:
            pass
        finally:
            self.connection.settimeout(B_DEADLINE)
        return not self._pending


def connect(port):
    return Peer(socket.create_connection(("127.0.0.1", port), timeout=B_DEADLINE))


# ---- Example 3: two clients, one worker ----

def take_turns(command, environment):
    """Run Example 3 once. Socket data controls each step."""
    with bench.program(command, environment) as server:
        port = int(server.line(60))
        a = connect(port)
        with contextlib.closing(a.connection):
            require(a.line() == "started", "task A did not start")
            started = time.monotonic()
            b = connect(port)
            with contextlib.closing(b.connection):
                require(b.line() == "started", "task B did not start")
                b.send("question from B\n")
                require(b.line() == "question from B", "client B got a wrong reply")
            seconds = time.monotonic() - started
            require(seconds < B_DEADLINE, "client B got its reply too late")
            require(a.silent(), "task A did not wait for its client")
            names = host.threads(server.pid)
            a.send("question from A\n")
            require(a.line() == "question from A", "client A got a wrong reply")
        require(server.line() == "done", "the server did not finish")
        code, errors = server.finish()
        require(code == 0, f"the server failed: {errors}")
    return {"b_seconds": seconds, "threads": names, "workers": host.workers(names)}


def attempt(action, *arguments):
    try:
        return {"result": "completed", **action(*arguments)}
    except (Failed, OSError) as error:
        return {"result": "failed", "reason": str(error) or type(error).__name__}


def commands(check, name, arguments=()):
    """Return the native and ORC commands for one program."""
    source = bench.HERE / f"{check.variant(name)}.pr"
    return {
        "native": [check.build(name), *arguments],
        "orc": [check.compiler(), "run", source, "-I", "examples/web", "-O", 2,
                "--cache-dir", check.work / "orc", "--", *arguments],
    }


def turns(check):
    for backend, command in commands(check, "turns_async", [2]).items():
        runs = [attempt(take_turns, command, ONE_WORKER) for _ in range(check.count(20, 2))]
        file = check.save(f"turns-{backend}", runs)
        lost = [item["reason"] for item in runs if item["result"] == "failed"]
        extra = [item["workers"] for item in runs if item.get("workers", 1) != 1]
        good = not lost and not extra
        text = (f"Client B got its own reply before client A sent data in {len(runs) - len(lost)} of "
                f"{len(runs)} runs. {len(runs) - len(lost) - len(extra)} of these runs had one worker.")
        check.observe(f"turns-{backend}", "passed" if good else "failed", " ".join([text, *lost[:1]]), file)
    controls(check)


def controls(check):
    """Prove that the check rejects programs without the necessary behavior."""
    one_by_one = attempt(take_turns, [check.build("turns_sequential"), 2], ONE_WORKER)
    threads = attempt(take_turns, [check.build("turns_spawn"), 2], ONE_WORKER)
    file = check.save("turns-controls", {"sequential": one_by_one, "spawn": threads})
    rejected = one_by_one["result"] == "failed" and threads.get("workers") != 1
    text = f"Without tasks: {one_by_one.get('reason', 'accepted')}. With spawn: {threads.get('workers', threads.get('reason'))} scheduler workers."
    check.observe("turns-controls", "passed" if rejected else "inconclusive", text, file)


# ---- Each supported wait ----

class Fixture:
    """Keep one operation waiting until `release`."""

    program_kind = None
    environment = {}

    def __init__(self, target="0"):
        self.target = target

    def entered(self, start):
        """Return when the other side can see the operation."""

    def release(self, a, c):
        """Let the operation finish. Return the lines that task A must then send."""
        return []

    def close(self):
        """Close the driver side."""


class Accept(Fixture):
    def entered(self, start):
        self.port = int(start.split()[1])

    def release(self, a, c):
        connect(self.port).connection.close()
        return []


class Receive(Fixture):
    def release(self, a, c):
        a.send("x")
        return []


class Lock(Fixture):
    def release(self, a, c):
        c.send("x")
        return []


class Listener(Fixture):
    """The driver listens. The program connects."""

    def __init__(self, backlog=8):
        self.listener = socket.create_server(("127.0.0.1", 0), backlog=backlog)
        self.listener.settimeout(B_DEADLINE)
        self.peer = None
        super().__init__(str(self.listener.getsockname()[1]))

    def entered(self, start):
        self.peer = Peer(self.listener.accept()[0])

    def close(self):
        if self.peer:
            self.peer.connection.close()
        self.listener.close()


class Send(Listener):
    def release(self, a, c):
        received = 0
        while data := self.peer.connection.recv(1 << 20):
            received += len(data)
        require(received == 1 << 23, f"the driver received {received} bytes")
        return [f"sent {1 << 23}"]


class JoinTask(Listener):
    def release(self, a, c):
        self.peer.send("x")
        return []


class Http(Listener):
    def __init__(self):
        super().__init__()
        self.target = f"127.0.0.1:{self.target}"

    def entered(self, start):
        super().entered(start)
        while self.peer.line().strip():
            pass

    def release(self, a, c):
        self.peer.send("HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\npear")
        return ["page pear"]


class Connect(Listener):
    """Fill the accept queue so that the host cannot complete another connection."""

    def __init__(self):
        super().__init__(backlog=1)
        self.fillers = []
        while len(self.fillers) < 64:
            filler = socket.socket()
            filler.settimeout(0.3)
            self.fillers.append(filler)
            try:
                filler.connect(self.listener.getsockname())
            except TimeoutError:
                return
        raise Unavailable("the host did not fill the accept queue")

    def entered(self, start):
        """The host does not report a connection that it cannot complete."""

    def release(self, a, c):
        for filler in self.fillers:
            filler.close()
        self.listener.setblocking(False)
        deadline = time.monotonic() + B_DEADLINE
        while a.silent() and time.monotonic() < deadline:
            with contextlib.suppress(BlockingIOError):
                self.listener.accept()[0].close()
            time.sleep(0.005)
        return []


class Pipe(Fixture):
    """A named pipe holds the file operation or the child process."""

    def __init__(self, directory, answer):
        self.path, self.answer, self.end = directory / f"pipe-{time.monotonic_ns()}", answer, None
        os.mkfifo(self.path)
        super().__init__(str(self.path))

    def entered(self, start):
        deadline = time.monotonic() + B_DEADLINE
        while self.end is None:
            try:
                self.end = os.open(self.path, os.O_WRONLY | os.O_NONBLOCK)
            except OSError:
                if time.monotonic() > deadline:
                    raise Unavailable("the program did not open the pipe") from None
                time.sleep(0.005)

    def release(self, a, c):
        os.write(self.end, b"pear")
        self.close()
        return [self.answer]

    def close(self):
        if self.end is not None:
            os.close(self.end)
            self.end = None


class WriteFile(Pipe):
    def __init__(self, directory):
        super().__init__(directory, "")

    def entered(self, start):
        """The program cannot open the pipe before the driver reads it."""

    def release(self, a, c):
        with open(self.path, "rb") as reader:
            require(reader.read() == b"written", "the program wrote wrong data")
        return []


class Name(Pipe):
    """The interposed resolver waits on the pipe."""

    def __init__(self, check, http=False):
        super().__init__(check.work, "")
        self.server = Http() if http else Listener()
        self.http, self.program_kind = http, "http" if http else "name"
        self.target = self.server.target.replace("127.0.0.1", "held.invalid")
        loader = "DYLD_INSERT_LIBRARIES" if host.MACOS else "LD_PRELOAD"
        library = check.native("resolver.c", "-shared", "-fPIC")
        self.environment = {loader: str(library), "PEAR_TEST_NAME_GATE": str(self.path)}

    def release(self, a, c):
        Pipe.close(self)
        if not self.http:
            return []
        self.server.entered("")
        return self.server.release(a, c)

    def close(self):
        super().close()
        self.server.close()


def fixtures(check):
    return {
        "accept": Accept,
        "receive": Receive,
        "send": Send,
        "connect": Connect,
        "name": lambda: Name(check),
        "http": Http,
        "http-name": lambda: Name(check, http=True),
        "read": lambda: Pipe(check.work, "text pear"),
        "write": lambda: WriteFile(check.work),
        "process": lambda: Pipe(check.work, "output pear"),
        "sleep": Fixture,
        "lock": Lock,
        "task": JoinTask,
        "thread": Fixture,
        "compute": Fixture,
    }


def accept_one(control, waits, seconds=60):
    """Wait for one task to connect. Report the error of a program that stopped."""
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        with contextlib.suppress(TimeoutError):
            return Peer(control.accept()[0])
        with contextlib.suppress(TimeoutError):
            code, errors = waits.finish(0)
            raise Failed(f"the program stopped with exit code {code}: {errors.strip()[:300]}")
    raise Failed(f"a task did not connect in {seconds} seconds")


def accept_tasks(control, waits):
    """Tasks A, B and C can connect in any order."""
    peers = {}
    while len(peers) < 3:
        peer = accept_one(control, waits)
        peers[peer.line()] = peer
    return peers["A"], peers["B"], peers["C"]


def answer_rounds(b, count):
    """Client B sends one byte and waits for the same byte."""
    seconds = []
    for number in range(count):
        byte, started = bytes([number % 256]), time.monotonic()
        b.connection.sendall(byte)
        require(b.connection.recv(1) == byte, "client B got a wrong reply")
        seconds.append(time.monotonic() - started)
    return seconds


def observe_wait(kind, waits, a, b):
    """Task A waits now. Measure task B and the idle process."""
    seconds, idle = answer_rounds(b, ROUNDS), None
    if kind not in RUNNING:
        require(host.settle(waits.pid, 0.8), "the waiting process did not stop running")
        idle = host.idle_use(waits.pid, 0.4)
        seconds += answer_rounds(b, ROUNDS)
    names = host.threads(waits.pid)
    require(a.silent(), "task A did not wait during the observation")
    return {"b_median_seconds": statistics.median(seconds), "b_maximum_seconds": max(seconds),
            "idle": idle, "threads": names, "workers": host.workers(names)}


def hold(kind, fixture, command):
    with socket.create_server(("127.0.0.1", 0)) as control, contextlib.closing(fixture):
        control.settimeout(0.2)
        arguments = [fixture.program_kind or kind, control.getsockname()[1], fixture.target]
        with bench.program([*command, *arguments], {**ONE_WORKER, **fixture.environment}) as waits:
            a, b, c = accept_tasks(control, waits)
            if kind != "lock":
                c.send("x")
            a.send("x")
            started = time.monotonic()
            fixture.entered(a.line())
            result = observe_wait(kind, waits, a, b)
            require(time.monotonic() - started < B_DEADLINE, "the observation was too slow")
            expected = fixture.release(a, c)
            if kind == "compute":
                expected = ["total 0"]
            if kind in RUNNING:
                b.connection.close()  # An idle client B would reach its own socket timeout.
                a.connection.settimeout(COMPUTE_DEADLINE)
            for line in [*expected, "end"]:
                require((actual := a.line()) == line, f"task A sent {actual!r}")
            result["a_seconds"] = time.monotonic() - started
            b.connection.close()
            require(waits.line() == "done", "the program did not finish")
            code, errors = waits.finish()
            require(code == 0, f"the program failed: {errors}")
    return result


def judge(result):
    """Return the reasons that this wait does not meet the criteria."""
    if result["result"] == "failed":
        return [result["reason"]]
    reasons, idle = [], result["idle"]
    if result["workers"] != 1:
        reasons.append(f"The process had {result['workers']} scheduler workers.")
    if idle and (idle["cpu_seconds"] > IDLE_CPU_SECONDS or idle["switches"] > IDLE_SWITCHES):
        reasons.append(f"The idle process used {idle['cpu_seconds'] * 1000:.1f} ms of CPU and switched {idle['switches']} times.")
    return reasons


def one_wait(check, backend, kind, make, command):
    try:
        runs = [attempt(hold, kind, make(), command) for _ in range(check.count(3, 1))]
    except Unavailable as error:
        check.observe(f"{kind}-{backend}", "inconclusive", f"{error}.")
        return
    file = check.save(f"{kind}-{backend}", runs)
    reasons = [reason for run in runs for reason in judge(run)]
    text = f"Task B answered {ROUNDS} or more times while task A waited, with one worker."
    check.observe(f"{kind}-{backend}", "failed" if reasons else "passed", reasons[0] if reasons else text, file)


def waits(check, only=()):
    for backend, command in commands(check, "waits").items():
        for kind, make in fixtures(check).items():
            if not only or kind in only:
                one_wait(check, backend, kind, make, command)


def check(bench_check):
    turns(bench_check)
    if bench_check.control:
        bench_check.observe("waits", "inconclusive", "Control mode does not check each wait.")
        return
    waits(bench_check)
