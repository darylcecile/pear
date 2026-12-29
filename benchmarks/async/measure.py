#!/usr/bin/env python3
"""Measure `async` calls. See benchmarks/README.md."""

import argparse
import importlib
import json
import os
import resource
import sys
import traceback

import bench
from host import Unavailable

CHECKS = ("progress", "memory", "server", "existing")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("check", choices=CHECKS)
    parser.add_argument("--smoke", action="store_true", help="use few samples; the result cannot pass")
    parser.add_argument("--control", action="store_true",
                        help="use OS threads on both sides; the result cannot pass")
    return parser.parse_args()


def raise_file_limit():
    """Use the same limit for each compared program."""
    _, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    limit = bench.OPEN_FILES if hard == resource.RLIM_INFINITY else min(bench.OPEN_FILES, hard)
    resource.setrlimit(resource.RLIMIT_NOFILE, (limit, hard))


def main():
    options = arguments()
    raise_file_limit()
    evidence = os.environ.get("GROUNDWORK_EVIDENCE_DIR", f".groundwork/tmp/async-evidence/{options.check}")
    check = bench.Bench(options.check, bench.ROOT / evidence, options.smoke, options.control)
    try:
        importlib.import_module(options.check).check(check)
    except Unavailable as error:
        check.observe("available", "inconclusive", f"{error}.")
    except Exception:
        path = check.evidence / "driver-error.log"
        path.write_text(traceback.format_exc())
        check.observe("driver", "inconclusive", "The driver stopped. See driver-error.log.", path.name)
        traceback.print_exc()
    code = check.finish()
    print(json.dumps({"evidence": str(check.evidence), "result": ["passed", "failed", "inconclusive"][code]}))
    return code


if __name__ == "__main__":
    sys.exit(main())
