"""Compare the request rate of the same handler with `async` and `spawn`."""

import json
import statistics
import time

import bench
import host
import stats
from bench import Failed
from host import Unavailable

STEPS = (16, 32, 64, 128, 256, 512, 1024)
LIMIT_CLIENTS = 64
DELAY_MS = 20
CLIENT_THREADS = 2
CLIENT_CPU_LIMIT = 0.9
ENDLESS = 1_000_000_000
MEMORY_SAMPLES = 12
LEAK_BYTES = 64  # A finished request must not keep a task record.


class Load:
    """Warm and measured time for each step."""

    def __init__(self, check):
        self.executable = check.native("load.c")
        self.warm_ms, self.measure_ms = check.count((500, 2000), (200, 500))

    def command(self, port, clients, requests=0):
        timed = [0, 0, requests] if requests else [self.warm_ms, self.measure_ms, 0]
        return [self.executable, port, clients, clients // 4, DELAY_MS, CLIENT_THREADS, *timed]


def one_step(load, server, port, clients):
    """Run one load step. Sample the server in the middle of the measured time."""
    host.settle(server.pid)
    before = host.sample(server.pid)
    with bench.program(load.command(port, clients)) as client:
        time.sleep((load.warm_ms + load.measure_ms / 2) / 1000)
        during, names = host.sample(server.pid), host.threads(server.pid)
        result = json.loads(client.line(60))
    after = host.sample(server.pid)
    return {
        "clients": clients, **result,
        "server_cpu_seconds": after["cpu_seconds"] - before["cpu_seconds"],
        "resident": during["resident"], "threads": len(names), "workers": host.workers(names),
    }


def one_run(load, executable, steps):
    """Start a new server and apply each load step."""
    with bench.program([executable, ENDLESS]) as server:
        port = int(server.line())
        rows = [one_step(load, server, port, clients) for clients in steps]
        server.process.terminate()
        server.finish()
    return {"steps": rows, "peak_resident": server.peak}


def errors(step):
    return sum(step["errors"].values())


def best(run, limit_ms):
    """Return the step with the highest rate that has no errors and is fast enough."""
    good = [step for step in run["steps"] if not errors(step) and step["all"]["count"] and step["all"]["p99_ms"] <= limit_ms]
    return max(good, key=lambda step: step["requests_per_second"], default=None)


def rate(step):
    return step["requests_per_second"] if step else 0.0


def response_limit(check, load, threads):
    """Use a separate OS-thread run. The comparison does not change this limit."""
    runs = [one_run(load, threads, [LIMIT_CLIENTS]) for _ in range(check.count(5, 1))]
    values = [run["steps"][0]["all"]["p99_ms"] for run in runs]
    limit = statistics.median(values)
    check.save("limit", {"clients": LIMIT_CLIENTS, "p99_ms": values, "limit_ms": limit, "runs": runs})
    check.measure("limit", limit, "ms")
    return limit


def alternate(check, load, arms, steps):
    """Change the order of the arms in each round."""
    names, rounds = list(arms), []
    for number in range(check.count(30, 2)):
        shift = number % len(names)
        order = names[shift:] + names[:shift]
        rounds.append({"order": order} | {name: one_run(load, arms[name], steps) for name in order})
        check.save("samples", rounds)
        print(f"round {number + 1} is complete", flush=True)
    return rounds


def limits(rounds, chosen):
    """Return the reasons that the client or the load steps limit the result."""
    reasons = []
    for name in ("async", "spawn"):
        steps = [step for step in chosen[name] if step]
        if any(step["busiest_client_cpu"] >= CLIENT_CPU_LIMIT for step in steps):
            reasons.append(f"The client used all its CPU time in a best {name} step.")
        if any(step["errors"]["client_limit"] for run in rounds for step in run[name]["steps"]):
            reasons.append(f"The client reached a host limit in an {name} run.")
    spawn = chosen["spawn"]
    if not all(spawn):
        reasons.append("A spawn run had no step within the limits.")
    elif statistics.median(step["clients"] for step in spawn) == STEPS[-1]:
        reasons.append("Most spawn runs were best at the last step.")
    return reasons


def wrong_replies(rounds):
    return sum(step["errors"]["wrong_reply"] for run in rounds for step in run["async"]["steps"])


def compare(check, load, arms):
    limit = response_limit(check, load, arms["spawn"])
    rounds = alternate(check, load, arms, check.count(STEPS, (16, 64)))
    chosen = {name: [best(run[name], limit) for run in rounds] for name in arms}
    rates = {name: [rate(step) for step in steps] for name, steps in chosen.items()}
    difference = stats.paired(rates["async"], rates["spawn"])
    reasons, wrong = limits(rounds, chosen), wrong_replies(rounds)
    file = check.save("rates", {
        "limit_ms": limit, "rates": rates, "difference": difference,
        "difference_from_original": stats.paired(rates["async"], rates["original"]), "limited_by": reasons,
        "best_clients": {name: [step and step["clients"] for step in steps] for name, steps in chosen.items()},
    })
    for name, values in rates.items():
        check.measure(name, statistics.median(values), "requests/s")
    check.measure("difference", difference["mean"], "requests/s")
    status = "failed" if wrong else "inconclusive" if reasons else check.verdict(stats.above_zero(difference))
    text = (f"Median sustained rates with p99 at most {limit:.1f} ms: async {statistics.median(rates['async']):.0f}, "
            f"spawn {statistics.median(rates['spawn']):.0f}, original {statistics.median(rates['original']):.0f} requests/s. "
            f"Paired async minus spawn: {interval_text(difference)}. Wrong async replies: {wrong}.")
    check.observe("rate", status, " ".join([text, *reasons]), file, "server-samples.json", "server-limit.json")


def interval_text(value):
    if value["low"] is None:
        return f"{value['mean']:.0f} requests/s from one sample"
    return f"{value['mean']:.0f} requests/s, 95% interval {value['low']:.0f} to {value['high']:.0f}"


def sample_running(server):
    """The server can exit as soon as the last request ends. Then there is no sample."""
    try:
        return host.sample(server.pid)
    except Unavailable:
        server.finish(5)
        return None


def stable(check, load, executable):
    """Sample memory while requests start and finish in one group."""
    requests, rows = check.count(200_000, 10_000), []
    with bench.program([executable, requests]) as server:
        port = int(server.line())
        with bench.program(load.command(port, LIMIT_CLIENTS, requests)) as client:
            while (line := client.line(120)).startswith("finished"):
                if usage := sample_running(server):
                    rows.append({"finished": int(line.split()[1]), **usage})
            result = json.loads(line)
        if errors(result):
            raise Failed(f"the client found errors {result['errors']}")
        if (last := server.line(60)) != f"served {requests}":
            raise Failed(f"the server printed {last!r}")
        code, output = server.finish()
        if code:
            raise Failed(f"exit code {code}: {output}")
    if len(rows) < MEMORY_SAMPLES:
        raise Unavailable(f"the host gave only {len(rows)} memory samples")
    return rows


def leak(rows):
    """Compare the second and last quarters. Ignore growth during the start."""
    quarter = len(rows) // 4
    early, late = rows[quarter:2 * quarter], rows[-quarter:]
    middle = [statistics.median(row[name] for row in part) for name in ("resident", "finished") for part in (early, late)]
    return (middle[1] - middle[0]) / (middle[3] - middle[2])


def memory(check, load, executable):
    try:
        rows = stable(check, load, executable)
    except (Failed, TimeoutError) as error:
        check.observe("memory", "failed", f"The long-running group did not finish correctly: {error}.")
        return
    grown = leak(rows)
    file = check.save("memory", {"growth_bytes_per_request": grown, "samples": rows})
    check.measure("growth", grown, "bytes/request")
    check.observe("memory", "passed" if grown < LEAK_BYTES else "failed",
                  f"One group finished {rows[-1]['finished']} requests. Resident memory changed by {grown:.1f} bytes for each finished request.", file)


def check(bench_check):
    bench_check.require_quiet_host()
    load = Load(bench_check)
    arms = {
        "async": bench_check.build("server_async"),
        "spawn": bench_check.build("server_spawn"),
        "original": bench_check.build("server_spawn", reference=True),
    }
    compare(bench_check, load, arms)
    memory(bench_check, load, arms["async"])
