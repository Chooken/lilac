"""Fits the shortest polynomial that meets an error, for the quick tiers of
`Standard`'s elementary functions (`gen_quick.py`).

`fit` runs a Remez exchange in decimal arithmetic, rounds the coefficients to
doubles, and only then bounds the error, so the bound holds for the doubles the
library uses.

The function to fit is a polynomial too, long enough to stand for it: its
Taylor series (`series`), or the one through many samples (`sampled`).
"""
import math
from decimal import Decimal, localcontext
from fractions import Fraction

DIGITS = 60


def sampled(function, reach, count=44):
    """The polynomial in `t` through `count` samples of `function(t)` for
    `|t| <= reach`. `function` takes a Fraction."""
    with localcontext() as context:
        context.prec = 140
        nodes = [Fraction(round(math.cos(math.pi * (2 * i + 1) / (2 * count)) * 2 ** 40), 2 ** 40)
                 * Fraction(reach) for i in range(count)]
        xs = [to_decimal(node) for node in nodes]
        table = [to_decimal(function(node)) for node in nodes]

        # Newton's divided differences, then the powers of `t`.
        for order in range(1, count):
            for i in range(count - 1, order - 1, -1):
                table[i] = (table[i] - table[i - 1]) / (xs[i] - xs[i - order])
        powers = [Decimal(0)] * count
        for i in range(count - 1, -1, -1):
            shifted = [Decimal(0)] + powers[:-1]
            powers = [up - xs[i] * same for up, same in zip(shifted, powers)]
            powers[0] += table[i]
        return [Fraction(power) for power in powers]


def to_decimal(value):
    """A Fraction, int or Decimal as a Decimal."""
    if isinstance(value, Decimal):
        return value
    value = Fraction(value)
    return Decimal(value.numerator) / Decimal(value.denominator)


def raised(x, power):
    """`x^power`, with `0^0` as 1."""
    return x ** power if power else Decimal(1)


def evaluate(coefficients, x):
    """The polynomial with these coefficients, lowest first, at `x`."""
    total = coefficients[-1]
    for coefficient in reversed(coefficients[:-1]):
        total = total * x + coefficient
    return total


def solve(rows):
    """Solves a linear system given as rows of `[a, b, ..., right side]`."""
    count = len(rows)
    for column in range(count):
        pivot = max(range(column, count), key=lambda row: abs(rows[row][column]))
        rows[column], rows[pivot] = rows[pivot], rows[column]
        for row in range(count):
            if row != column and rows[row][column] != 0:
                factor = rows[row][column] / rows[column][column]
                rows[row] = [a - factor * b for a, b in zip(rows[row], rows[column])]
    return [rows[i][count] / rows[i][i] for i in range(count)]


def alternating(errors, wanted):
    """The indices of `wanted` extremes of alternating sign, or `None`."""
    peaks = []
    for i, error in enumerate(errors):
        if error == 0:
            continue
        if peaks and (error >= 0) == (errors[peaks[-1]] >= 0):
            if abs(error) > abs(errors[peaks[-1]]):
                peaks[-1] = i
        else:
            peaks.append(i)
    while len(peaks) > wanted:
        if len(peaks) == wanted + 1:
            peaks.pop(0 if abs(errors[peaks[0]]) < abs(errors[peaks[-1]]) else -1)
        else:
            # Two neighbours go together, so the signs still alternate.
            at = min(range(len(peaks) - 1),
                     key=lambda i: max(abs(errors[peaks[i]]), abs(errors[peaks[i + 1]])))
            del peaks[at:at + 2]
    return peaks if len(peaks) == wanted else None


def remez(target, weights, grid, degree):
    """The coefficients of the polynomial nearest `target` on `grid`."""
    unknown = degree + 1
    count = len(grid)
    # Where the weight is nothing, any value will do.
    usable = [i for i in range(count) if weights[i] != 0]
    picked = [usable[round((len(usable) - 1) * (1 - math.cos(math.pi * i / unknown)) / 2)]
              for i in range(unknown + 1)]
    best = None
    for _ in range(30):
        rows = []
        for sign, i in enumerate(picked):
            powers = [raised(grid[i], power) for power in range(degree + 1)]
            rows.append(powers + [(-1) ** sign / weights[i], target[i]])
        found = solve(rows)[:-1]
        errors = [weights[i] * (evaluate(found, grid[i]) - target[i])
                  for i in range(count)]
        worst = max(abs(error) for error in errors)
        if best is None or worst < best[0]:
            best = (worst, found)
        again = alternating(errors, unknown + 1)
        if again is None or again == picked:
            break
        picked = again
    return best[1]


def fit(series, low, high, degree, power=0, floor=1):
    """Fits `series` (its coefficients, lowest first) on `[low, high]` by a
    polynomial of `degree`.

    The polynomial is used as `t^power P(t)` in a result of at least `floor`
    times what that is added to: the error returned is that of the result,
    relative. Returns the coefficients, as floats, and a bound on the error.
    """
    with localcontext() as context:
        context.prec = DIGITS
        low, high = Fraction(low), Fraction(high)
        count = 24 * (degree + 2) + 1
        grid = [to_decimal((low + high) / 2 + (high - low) / 2
                           * Fraction(round(-math.cos(math.pi * i / (count - 1)) * 2 ** 50), 2 ** 50))
                for i in range(count)]
        decimals = [to_decimal(coefficient) for coefficient in series]
        target = [evaluate(decimals, point) for point in grid]
        weights = [raised(abs(point), power) for point in grid]
        doubles = [float(value) for value in remez(target, weights, grid, degree)]
    return doubles, bound(doubles, series, low, high, power) / float(floor)


def bound(doubles, series, low, high, power):
    """A bound on `|t^power (P(t) - S(t))|` for `t` in `[low, high]`.

    The difference is a polynomial of some degree `n`. At `4 n` Chebyshev
    points it comes within `1 / cos(pi / 8)` of its largest value (Ehlich and
    Zeller), so looking there is enough.
    """
    length = max(len(doubles), len(series))
    difference = [Fraction(0)] * power + [
        (Fraction(doubles[i]) if i < len(doubles) else 0)
        - (Fraction(series[i]) if i < len(series) else 0) for i in range(length)]
    count = 4 * len(difference)
    with localcontext() as context:
        context.prec = DIGITS
        decimals = [to_decimal(coefficient) for coefficient in difference]
        largest = Decimal(0)
        for i in range(count):
            node = Fraction(round(math.cos(math.pi * (2 * i + 1) / (2 * count)) * 2 ** 50), 2 ** 50)
            point = to_decimal((low + high) / 2 + (high - low) / 2 * node)
            largest = max(largest, abs(evaluate(decimals, point)))
        return float(largest) / math.cos(math.pi / 8) * 1.0001


def shortest(series, low, high, error, power=0, floor=1):
    """The fit of the lowest degree whose error is below `error`."""
    for degree in range(40):
        doubles, worst = fit(series, low, high, degree, power, floor)
        if worst < error:
            return doubles, worst
    raise ValueError('no polynomial is that close')
