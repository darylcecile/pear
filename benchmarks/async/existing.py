"""Compare programs without `async` with the original compiler."""

import dataclasses
import json
import os
import shutil
import statistics
import subprocess
import threading
import time

import bench
import host
import stats
from bench import Failed
from host import Unavailable

SIDES = ("candidate", "reference")
SYMBOL = "pear_scheduler_"
LIBRARY = "libpear_scheduler"
BATCHES = 2  # A loss must repeat in each batch.
RECORDS = 1000


@dataclasses.dataclass(frozen=True)
class Workload:
    name: str
    source: str
    output: str
    arguments: tuple = ()
    input: str = ""
    edit: tuple = ()  # The old text, the new text and the new output. Only these programs measure builds.


WORKLOADS = (
    Workload("hello", "examples/hello.pr", "Hello\n", edit=("Hello", "Hallo", "Hallo\n")),
    Workload("cli", "examples/cli.pr", "42\n", arguments=("20", "-3", "25")),
    Workload("tasks", "examples/tasks.pr", "theme=dark\nlanguage=en\nBoth files loaded\n",
             edit=("Both files", "Two files", "theme=dark\nlanguage=en\nTwo files loaded\n")),
    Workload("prices", "examples/price_pipeline.pr", "".join(f"{price}\n" for price in range(RECORDS)),
             input="".join(f'{{"price":{price}}}\n' for price in range(RECORDS))),
    Workload("workload", "benchmarks/workload.pr", "550000\n", edit=("fib(10)", "fib(11)", "890000\n")),
    Workload("json", "benchmarks/json_lookup.pr", "300000\n"),
    Workload("data", "benchmarks/data_operations.pr", "1050000\n350000\n"),
)
METRICS = {
    "native-elapsed": "ms", "native-cpu": "ms", "native-peak": "bytes", "orc-startup": "ms", "orc-first-call": "ms",
    "build-cold": "ms", "build-unchanged": "ms", "build-edit": "ms", "size": "bytes",
}


class Side:
    """One compiler with its own caches. An old compiler cannot read a new cache."""

    def __init__(self, check, name):
        self.name, self.work = name, check.work / name
        self.compiler = check.compiler(name == "reference" or check.control)
        self.environment = {**os.environ, "PEAR_CLANG": str(bench.clang())}
        self.work.mkdir()

    def call(self, *arguments, **options):
        result = bench.run([self.compiler, *arguments], env=self.environment, **options)
        if result.returncode:
            raise Failed(f"{self.name} {arguments[0]} failed: {(result.stderr or result.stdout).strip()[-300:]}")
        return result

    def compile(self, source, output, cache, level=2):
        """Return the elapsed time of one compiler process."""
        started = time.perf_counter()
        self.call("compile", source, "-O", level, "--cache-dir", cache, "-o", output)
        return (time.perf_counter() - started) * 1000

    def orc(self, workload):
        """Return the times that the compiler reports for setup and the first call."""
        result = self.call("run", workload.source, "-O", 2, "--cache-dir", self.work / "cache", "--json",
                           "--", *workload.arguments, input=workload.input)
        report = json.loads(result.stdout.splitlines()[-1])
        require_output(f"{self.name} {workload.name} with ORC", report["stdout"], workload.output)
        times = report["execution"]
        return {"orc-startup": times["startup_seconds"] * 1000, "orc-first-call": times["execution_seconds"] * 1000}


def require_output(name, actual, expected):
    if actual != expected:
        raise Failed(f"{name} printed {actual[:200]!r}")


def execute(executable, workload, expected=None):
    """Run one new process. The kernel reports its CPU time and peak memory."""
    started = time.perf_counter()
    process = subprocess.Popen([str(executable), *workload.arguments], cwd=bench.ROOT, text=True,
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    limit = threading.Timer(60, process.kill)
    limit.start()
    process.stdin.write(workload.input)  # The input is smaller than the pipe.
    process.stdin.close()
    output = process.stdout.read()
    _, status, usage = os.wait4(process.pid, 0)
    elapsed = (time.perf_counter() - started) * 1000
    limit.cancel()
    process.stdout.close()
    process.returncode = os.waitstatus_to_exitcode(status)
    require_output(f"{executable.name}, exit code {process.returncode},", output, expected or workload.output)
    return {"native-elapsed": elapsed, "native-cpu": (usage.ru_utime + usage.ru_stime) * 1000,
            "native-peak": usage.ru_maxrss * (1 if host.MACOS else 1024)}


def outputs(check, sides):
    """Compare each optimization level before the measurement. This also warms each program."""
    levels = check.count((0, 1, 3, 2), (2,))
    for workload in WORKLOADS:
        for side in sides.values():
            for level in levels:
                executable = side.work / f"{workload.name}-{level}"
                side.compile(workload.source, executable, side.work / "cache", level)
                execute(executable, workload)
            side.orc(workload)
    check.observe("output", "passed", f"{len(WORKLOADS)} programs gave the exact expected output with both compilers, "
                  f"native at levels {sorted(levels)} and ORC at level 2.", check.save("outputs", [w.name for w in WORKLOADS]))


def builds(side, workload, verify):
    """Measure a cold build, the same build again and a build after one edit."""
    old, new, output = workload.edit
    directory = side.work / "build"
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir()
    source, executable, cache = directory / "program.pr", directory / "program", directory / "cache"
    text = (bench.ROOT / workload.source).read_text()
    source.write_text(text)
    row = {"build-cold": side.compile(source, executable, cache), "build-unchanged": side.compile(source, executable, cache)}
    source.write_text(text.replace(old, new, 1))
    row["build-edit"] = side.compile(source, executable, cache)
    if verify:
        execute(executable, workload, output)
    return row


def alternate(sides, count, action):
    """Change the first side in each pair."""
    rows = []
    for number in range(count):
        order = SIDES if number % 2 else SIDES[::-1]
        measured = {name: action(sides[name], number) for name in order}
        rows.append(measured)
    return rows


def batch(check, sides, workload):
    def run_once(side, _):
        return execute(side.work / f"{workload.name}-2", workload) | side.orc(workload)

    result = [alternate(sides, check.count(30, 2), run_once)]
    if workload.edit:
        result.append(alternate(sides, check.count(10, 2), lambda side, number: builds(side, workload, number == 0)))
    return result


def compare(rows, metric):
    values = {name: [row[name][metric] for row in rows] for name in SIDES}
    difference = stats.paired(values["candidate"], values["reference"])
    medians = {name: statistics.median(items) for name, items in values.items()}
    return {**medians, "difference": difference, "change_percent": 100 * difference["mean"] / statistics.fmean(values["reference"])}


def size(sides, workload):
    sizes = {name: (side.work / f"{workload.name}-2").stat().st_size for name, side in sides.items()}
    change = sizes["candidate"] - sizes["reference"]
    return {**sizes, "change_percent": 100 * change / sizes["reference"], "loss": change > 0}


def summarize(batches):
    """Join the batches of one workload. A loss must be clear in each batch."""
    summary = {}
    for groups in zip(*batches):
        for metric in groups[0][0]["candidate"]:
            parts = [compare(rows, metric) for rows in groups]
            summary[metric] = {
                "batches": parts, "loss": all(stats.above_zero(part["difference"]) for part in parts),
                "change_percent": statistics.fmean(part["change_percent"] for part in parts),
            }
    return summary


def report(check, summaries, file):
    for metric in METRICS:
        found = {name: values[metric] for name, values in summaries.items() if metric in values}
        losses = [f"{name} {value['change_percent']:+.1f}%" for name, value in found.items() if value["loss"]]
        worst = max(found, key=lambda name: found[name]["change_percent"])
        check.measure(metric, found[worst]["change_percent"], "percent")
        text = f"Repeatable losses: {', '.join(losses)}." if losses else "No repeatable loss."
        check.observe(metric, check.verdict(not losses),
                      f"{text} The largest mean change was {worst} {found[worst]['change_percent']:+.1f}%.", file)


# ---- Scheduler use ----

def symbols(executable):
    result = bench.run(["nm", executable])
    if result.returncode or not result.stdout:
        raise Unavailable(f"nm cannot read {executable.name}")
    return result.stdout.count(SYMBOL)


def loads_scheduler(side, source, *arguments):
    """Ask the system loader if an ORC run loads the native scheduler."""
    trace = {"DYLD_PRINT_LIBRARIES": "1"} if host.MACOS else {"LD_DEBUG": "files"}
    result = bench.run([side.compiler, "run", source, "-I", "examples/web", "-O", 2, "--cache-dir", side.work / "cache",
                        "--", *arguments], env=side.environment | trace, input="")
    return LIBRARY in result.stderr


def scheduler(check, side):
    """Only a program with `async` can link or load the scheduler."""
    linked = {w.name: symbols(side.work / f"{w.name}-2") for w in WORKLOADS}
    loaded = {w.name: loads_scheduler(side, w.source, *w.arguments) for w in WORKLOADS}
    source = bench.HERE / "server_async.pr"
    control = {"linked": symbols(check.build("server_async")), "loaded": loads_scheduler(side, source, "0")}
    file = check.save("scheduler", {"linked": linked, "loaded": loaded, "async_program": control})
    users = [name for name in linked if linked[name] or loaded[name]]
    status = "failed" if users else "passed" if all(control.values()) else "inconclusive"
    check.observe("scheduler", status, f"Programs without `async` that link or load the scheduler: {', '.join(users) or 'none'}. "
                  f"The program with `async` has {control['linked']} scheduler symbols and {'loads' if control['loaded'] else 'does not load'} the library.", file)


def check(bench_check):
    bench_check.require_quiet_host()
    sides = {name: Side(bench_check, name) for name in SIDES}
    try:
        outputs(bench_check, sides)
        samples = {w.name: [batch(bench_check, sides, w) for _ in range(BATCHES)] for w in WORKLOADS}
    except Failed as error:
        bench_check.observe("output", "failed", f"{error}.")
        return
    bench_check.save("samples", samples)
    summaries = {w.name: summarize(samples[w.name]) | {"size": size(sides, w)} for w in WORKLOADS}
    report(bench_check, summaries, bench_check.save("summary", summaries))
    scheduler(bench_check, sides["candidate"])
