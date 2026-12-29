"""Confidence intervals for paired samples."""

import math
import statistics

# Two-sided 95% Student t values. Use the nearest smaller number of samples.
_CRITICAL = {
    1: 12.706, 2: 4.303, 3: 3.182, 4: 2.776, 5: 2.571, 6: 2.447, 7: 2.365, 8: 2.306, 9: 2.262,
    10: 2.228, 12: 2.179, 14: 2.145, 16: 2.120, 19: 2.093, 24: 2.064, 29: 2.045, 39: 2.023,
    59: 2.001, 119: 1.980,
}


def interval(values):
    """Return the mean and its 95% confidence interval, or no interval for one sample."""
    mean, count = statistics.fmean(values), len(values)
    if count < 2:
        return {"mean": mean, "low": None, "high": None, "samples": count}
    degrees = max(degree for degree in _CRITICAL if degree < count)
    margin = _CRITICAL[degrees] * statistics.stdev(values) / math.sqrt(count)
    return {"mean": mean, "low": mean - margin, "high": mean + margin, "samples": count}


def paired(candidate, baseline):
    return interval([a - b for a, b in zip(candidate, baseline, strict=True)])


def above_zero(result):
    return result["low"] is not None and result["low"] > 0


def below_zero(result):
    return result["high"] is not None and result["high"] < 0
