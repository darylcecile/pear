"""Build the Pear programs, run them and save the evidence."""

import contextlib
import hashlib
import json
import os
import pathlib
import platform
import selectors
import shutil
import signal
import subprocess
import time

import host
from host import Unavailable

ROOT = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).resolve().parent
REFERENCE = ".groundwork/tmp/llvm-reference/src/target/release/pear"
OPEN_FILES = 12000
QUIET_WAIT_SECONDS = 300


def clang():
    if chosen := os.environ.get("PEAR_CLANG"):
        return shutil.which(chosen) or chosen
    homebrew = "/opt/homebrew" if platform.machine() == "arm64" else "/usr/local"
    for name in (f"{homebrew}/opt/llvm@20/bin/clang", "clang-20"):
        if found := shutil.which(name):
            return found
    raise Unavailable("Clang 20 is not installed")


def run(command, **options):
    return subprocess.run(
        [str(part) for part in command], cwd=ROOT, text=True, capture_output=True, **options
    )


class Failed(Exception):
    """The program under test did not do what the check requires."""


class Program:
    """A child process with line output, a deadline for each read and its peak memory."""

    def __init__(self, command, environment=None, **options):
        self.process = subprocess.Popen(
            [str(part) for part in command], cwd=ROOT, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env={**os.environ, **(environment or {})}, **options,
        )
        self.pid, self.peak = self.process.pid, None
        self._pending, self._ended = b"", False
        self._selector = selectors.DefaultSelector()
        self._selector.register(self.process.stdout, selectors.EVENT_READ)

    def line(self, seconds=10):
        """Return the next line. Fail if the program closed its output."""
        deadline = time.monotonic() + seconds
        while b"\n" not in self._pending and not self._ended:
            if not self._selector.select(max(0, deadline - time.monotonic())):
                raise TimeoutError(f"no output in {seconds} seconds")
            data = os.read(self.process.stdout.fileno(), 65536)
            self._pending += data
            self._ended = not data
        if b"\n" not in self._pending:
            raise Failed(f"the program stopped early: {self.process.stderr.read().decode(errors='replace').strip()}")
        line, _, self._pending = self._pending.partition(b"\n")
        return line.decode()

    def send(self, text):
        self.process.stdin.write(text.encode())
        self.process.stdin.flush()

    def finish(self, seconds=30):
        """Wait for a normal exit. Return the exit code and error output."""
        deadline = time.monotonic() + seconds
        while self.process.returncode is None:
            pid, status, usage = os.wait4(self.pid, os.WNOHANG)
            if pid:
                self.process.returncode = os.waitstatus_to_exitcode(status)
                self.peak = usage.ru_maxrss * (1 if host.MACOS else 1024)
            elif time.monotonic() > deadline:
                raise TimeoutError(f"the program did not exit in {seconds} seconds")
            else:
                time.sleep(0.002)
        return self.process.returncode, self.process.stderr.read().decode(errors="replace")

    def close(self):
        if self.process.returncode is None:
            self.process.send_signal(signal.SIGKILL)
            self.process.wait()
        self._selector.close()
        for stream in (self.process.stdin, self.process.stdout, self.process.stderr):
            with contextlib.suppress(BrokenPipeError):
                stream.close()


@contextlib.contextmanager
def program(command, environment=None, **options):
    running = Program(command, environment, **options)
    try:
        yield running
    finally:
        running.close()


class Bench:
    """One check: its compilers, scratch files, observations and saved samples."""

    def __init__(self, name, evidence, smoke, control):
        self.name, self.smoke, self.control = name, smoke, control
        self.evidence = pathlib.Path(evidence).resolve()
        self.work = ROOT / ".groundwork/tmp/async-bench" / f"{name}-{os.getpid()}"
        self.evidence.mkdir(parents=True, exist_ok=True)
        self.work.mkdir(parents=True)
        self.candidate = self._compiler("PEAR_BIN", "target/release/pear")
        self.reference = self._compiler("PEAR_REFERENCE_BIN", REFERENCE)
        self.observations, self.measurements, self.data = [], [], {}
        self._built = {}

    @staticmethod
    def _scheduler(compiler):
        """Return the native scheduler of a source build or an installed kit."""
        if not compiler:
            return None
        name = "libpear_scheduler.a"
        places = (compiler.parent / name, compiler.parent.parent / "share/pear/runtime/scheduler" / name)
        return next((path for path in places if path.is_file()), None)

    @staticmethod
    def _compiler(variable, default):
        path = pathlib.Path(os.environ.get(variable, default))
        path = path if path.is_absolute() else ROOT / path
        return path if path.is_file() else None

    def count(self, full, smoke):
        return smoke if self.smoke else full

    def compiler(self, reference=False):
        path = self.reference if reference else self.candidate
        if not path:
            variable = "PEAR_REFERENCE_BIN" if reference else "PEAR_BIN"
            raise Unavailable(f"no compiler for {variable}")
        return path

    def variant(self, name):
        """In control mode, use the OS-thread program on both sides."""
        threads = {"callbacks_async": "callbacks_thread", "sockets_async": "sockets_spawn",
                   "server_async": "server_spawn", "turns_async": "turns_spawn"}
        return threads.get(name, name) if self.control else name

    def build(self, name, reference=False, hooks=False):
        """Compile one program from this directory. Keep the compiler output."""
        name = self.variant(name)
        key = f"{name}-{'reference' if reference else 'candidate'}{'-hooks' if hooks else ''}"
        if key not in self._built:
            self._built[key] = self._compile(name, key, self.compiler(reference), hooks)
        return self._built[key]

    def _compile(self, name, key, compiler, hooks):
        output = self.work / key
        environment = {**os.environ, "PEAR_CLANG": str(self._hook_clang() if hooks else clang())}
        result = run(
            [compiler, "compile", HERE / f"{name}.pr", "-I", "examples/web", "-O", 2,
             "--cache-dir", self.work / f"cache-{key}", "-o", output],
            env=environment,
        )
        (self.evidence / f"build-{key}.log").write_text(result.stdout + result.stderr + f"exit {result.returncode}\n")
        if result.returncode:
            raise Unavailable(f"{compiler.name} cannot build {name}: see build-{key}.log")
        with program([output]) as first:  # macOS inspects a new executable on its first start.
            with contextlib.suppress(Failed):
                first.line(60)
        return output

    def _hook_clang(self):
        """Compile the runtime with its test hooks. Normal builds do not contain them."""
        wrapper = self.work / "clang"
        if not wrapper.exists():
            wrapper.write_text(f'#!/bin/sh\nexec "{clang()}" "$@" -DPEAR_TEST_HOOKS -Wno-unused-command-line-argument\n')
            wrapper.chmod(0o755)
        return wrapper

    def native(self, source, *flags):
        """Compile one of the C helpers in this directory."""
        output = self.work / pathlib.Path(source).stem
        result = run([clang(), "-std=c11", "-O2", "-Wall", "-Wextra", *flags, HERE / source, "-o", output, "-pthread", "-lm"])
        if result.returncode:
            raise Unavailable(f"cannot build {source}: {result.stderr}")
        return output

    def save(self, name, data):
        self.data[name] = data
        path = self.evidence / f"{self.name}-{name}.json"
        path.write_text(json.dumps(data, indent=1) + "\n")
        return path.name

    def observe(self, name, status, text, *evidence):
        self.observations.append({"id": f"{self.name}-{name}", "status": status, "observed": text, "evidence": list(evidence)})
        print(f"{status:12} {name}: {text}", flush=True)

    def verdict(self, proven):
        """A full run must prove the requirement. A few samples cannot disprove it."""
        return "passed" if proven else "inconclusive" if self.smoke else "failed"

    def measure(self, name, value, unit):
        self.measurements.append({"name": f"{self.name}-{name}", "value": value, "unit": unit})

    def context(self):
        def digest(path):
            return hashlib.sha256(path.read_bytes()).hexdigest() if path else None

        return {
            "smoke": self.smoke,
            "control": self.control,
            "host": f"{platform.system()} {platform.release()} {platform.machine()}",
            "processors": os.cpu_count(),
            "load_initial": self.initial_load,
            "load_before": self.load,
            "load_after": os.getloadavg()[0],
            "candidate_sha256": digest(self.candidate),
            "scheduler_sha256": digest(self._scheduler(self.candidate)),
            "reference_sha256": digest(self.reference),
        }

    initial_load = load = os.getloadavg()[0]

    def require_quiet_host(self):
        """Let the load of an earlier check drain. Other work can change a timing comparison."""
        limit = os.cpu_count() / 2
        deadline = time.monotonic() + self.count(QUIET_WAIT_SECONDS, 0)
        while self.load > limit and (left := deadline - time.monotonic()) > 0:
            time.sleep(min(5, left))
            self.load = os.getloadavg()[0]
        if self.load > limit:
            self.observe("host", "inconclusive", f"The host load was {self.load:.1f} before the first run. Repeat on a quiet host.")

    def finish(self):
        """Write the result. A smoke or control run can never pass."""
        if self.smoke or self.control:
            for item in self.observations:
                if item["status"] == "passed":
                    item.update(status="inconclusive", observed=f"{'Smoke' if self.smoke else 'Control'} run only. {item['observed']}")
        states = {item["status"] for item in self.observations}
        result = {"observations": self.observations, "context": self.context()}
        if self.measurements:
            result["measurements"] = self.measurements
        (self.evidence / "result.json").write_text(json.dumps(result, indent=1) + "\n")
        shutil.rmtree(self.work)
        return 1 if "failed" in states else 2 if states != {"passed"} else 0
