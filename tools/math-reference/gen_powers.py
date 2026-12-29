"""Writes `lib/Standard/tables/powers_of_ten.bin`, which floats are written and read with, and proves
that it is exact enough.

    python tools/math-reference/gen_powers.py lib/Standard
    python tools/math-reference/gen_powers.py --hard tools/math-reference/hard_floats.txt

`float_decimal.lilac` multiplies a number of 64 bits with a power of ten of 128, `ceil(10^p / 2^q)`, and
wants of the result what is left of the point, half and whether anything is left. The power is a
little too large, so the question is whether any number gives a result so close to a whole one that
this changes it. For every power this looks for the number that comes closest, before it writes anything.

The table has every 27th power in 192 bits and `5^0` to `5^26`. Two of them make every other one.

`--hard` writes the inputs that come closest to being rounded wrong, for `float_format_differential.rs`:
for each power the text of 19 digits that is nearest to the middle of two `Float64`s, and for every other
exponent the `Float64` whose border with the next one is nearest to a decimal of few digits.

The method is Russ Cox's (https://research.swtch.com/fp, https://research.swtch.com/fp-proof). None of
his code is here.
"""

import sys

# 5^27 is the first that doesn't fit in 64 bits.
STEP = 27
LOWEST = -351
HIGHEST = 350


def floor_log2(p):
    """`floor(log2(10^p))`."""
    return (10**p).bit_length() - 1 if p >= 0 else -((10**-p - 1).bit_length())


def scaled(p, bits):
    """`10^p` with its highest bit at `bits - 1`, rounded down, and whether that is exact."""
    shift = bits - 1 - floor_log2(p)
    top = 10 ** max(p, 0) << max(shift, 0)
    bottom = 10 ** max(-p, 0) << max(-shift, 0)
    return top // bottom, top % bottom == 0


def power(p):
    """`10^p` in 128 bits, rounded up."""
    down, exact = scaled(p, 128)
    return down if exact else down + 1


def coarse():
    return [scaled(p, 192)[0] for p in range(LOWEST, HIGHEST + 1, STEP)]


def fine():
    return [(5**k) << (64 - (5**k).bit_length()) for k in range(STEP)]


def combined(p):
    """What `power_of_ten` in `float_decimal.lilac` makes of the two."""
    index = p - LOWEST
    product = coarse()[index // STEP] * fine()[index % STEP]
    if product >> 255 == 0:
        product <<= 1
    return (product >> 128) + 1


def check_table():
    for p in range(LOWEST, HIGHEST + 1):
        # One too large, where the power is exact, is what the proof has to bear.
        assert combined(p) - power(p) in ((0, 1) if scaled(p, 128)[1] else (0,)), p


def check_logarithms():
    """The whole numbers that `float_decimal.lilac` works logarithms out with."""
    for p in range(LOWEST, HIGHEST + 1):
        assert p * 108853 >> 15 == floor_log2(p), p
    for e in range(-1200, 1200):
        # The most digits before the point, less one, that 2^e and three quarters of it have.
        for found, top, bottom in ((e * 78913 >> 18, 1, 1), (e * 631305 - 261663 >> 21, 3, 4)):
            top, bottom = top << max(e, 0), bottom << max(-e, 0)
            assert 10 ** max(found, 0) * bottom <= top * 10 ** max(-found, 0), e
            assert 10 ** max(found + 1, 0) * bottom > top * 10 ** max(-found - 1, 0), e


def write(folder):
    with open(f'{folder}/tables/powers_of_ten.bin', 'wb') as file:
        for value in coarse():
            file.write(value.to_bytes(24, 'little'))
        for value in fine():
            file.write(value.to_bytes(8, 'little'))


def first(a, m, low, high):
    """The least `x >= 0` with `low <= a x mod m <= high`, or `None`."""
    if low == 0:
        return 0
    a %= m
    if a == 0:
        return None
    if 2 * a > m:
        return first(m - a, m, m - high, m - low)
    x = -(-low // a)
    if a * x <= high:
        return x
    y = first(m % a, a, -high % a, -low % a)
    return None if y is None else -(-(low + m * y) // a)


def close_ones(p, bits, middle):
    """The numbers of `bits` bits whose product with the power has 0, 1 or only ones in the `middle`
    bits under the ones that are kept."""
    m = 1 << (middle + bits)
    c = combined(p)
    x = 1 << (bits - 1)
    while True:
        low = (-x * c - (1 << bits)) % m
        high = low + (3 << bits) - 1
        # The span may go past `m` and on from 0.
        found = [first(c, m, low, min(high, m - 1))] + ([0] if high >= m else [])
        found = [y for y in found if y is not None]
        if not found or x + min(found) >= 1 << bits:
            return
        x += min(found)
        yield x
        x += 1


def scale(x, p, shift):
    """What `scale` in `float_decimal.lilac` gives: `x 10^p / 2^q` with `shift` bits left out, and in the
    lowest bit whether anything was."""
    c = combined(p)
    # The power is `top 2^64 - low`, so a product only gets smaller by the second part.
    top, low = (c >> 64) + 1, 2**64 - (c & (2**64 - 1))
    assert top < 1 << 64 and low < 1 << 64
    high, mid = x * top >> 64, x * top & (2**64 - 1)
    if high & ((1 << shift) - 1):
        # What is left here stops the 1 that the second part may take.
        return high >> shift | 1
    less = x * low >> 64
    return high - (mid < less) >> shift | ((mid - less) % 2**64 > 1)


def exactly(x, p, shift):
    """The same with whole numbers of any size."""
    q = 127 - floor_log2(p) - 128 - shift
    top = x * 10 ** max(p, 0) << max(q, 0)
    bottom = 10 ** max(-p, 0) << max(-q, 0)
    return top // bottom | (top % bottom != 0)


def rounded(u):
    return u + 1 + (u >> 2 & 1) >> 2


def prove():
    # Up to 5^27 a power that isn't below 1 has 65 zeros at the end, so what is left of a product is 0 or
    # at least 2^65 from it, and the 1 that is too much stays below. Under 1, it is 0 or at
    # least one part in 5^27 of 2^(middle + bits) from it.
    assert (5**STEP).bit_length() + 65 <= 128 and 5**STEP < 1 << 64

    # Writing: 53 bits, and half and a quarter of the last one. Reading: 19 digits.
    for bits, middle in ((55, 66), (64, 72)):
        for p in range(LOWEST, HIGHEST + 1):
            if abs(p) <= STEP:
                continue
            for x in close_ones(p, bits, middle):
                whole, shift = x << (64 - bits), middle - 64
                got, wanted = scale(whole, p, shift), exactly(whole, p, shift)
                print(f'close: {x} at 10^{p}: {got:#x}, exactly {wanted:#x}')
                # Writing asks for more than the nearest one.
                assert rounded(got) == rounded(wanted) and (bits == 64 or got == wanted)
        print(f'{bits} bits: proved from 10^{LOWEST} to 10^{HIGHEST}')


def nearest(a, start, count, m, target):
    """The `x` in `[start, start + count)` for which `a x mod m` is nearest to `target`, and how near."""
    best, near, none = None, m // 4, 0
    span = near
    while True:
        low = (target - span - a * start) % m
        spans = [(low, min(low + 2 * span, m - 1))] + ([(0, low + 2 * span - m)] if low + 2 * span >= m else [])
        found = [first(a, m, *span) for span in spans]
        found = [x for x in found if x is not None and x < count]
        if found:
            best = start + min(found)
            near = abs((a * best - target + m // 2) % m - m // 2)
        else:
            none = span
        # Within a hundredth of the nearest one is near enough.
        if best is None or near - none <= near // 100:
            return best, near
        span = (near + none) // 2


def hard_texts():
    for p in range(-341, 290):
        c = scaled(p, 256)[0]
        choices = []
        # A product may have one bit less, so its middles are elsewhere.
        for unit in (264, 263):
            x, near = nearest(c, 1 << 60, 1 << 60, 1 << unit, 1 << (unit - 1))
            if x is not None and (x * c).bit_length() == unit + 53:
                choices.append((near / (1 << unit), x))
        if choices:
            yield f'{min(choices)[1]}e{p}'


def hard_floats():
    for exponent in range(-1074, 972, 2):
        p = -(exponent * 78913 >> 18)
        # The small ones are exact, and there are few of those.
        if abs(p) <= STEP:
            continue
        c = scaled(p, 256)[0]
        unit = 255 - floor_log2(p) - (exponent - 1)
        # The border above `f` is `(2 f + 1) 2^(exponent - 1)`.
        f, _ = nearest(2 * c, 1 << 52, 1 << 52, 1 << unit, -c % (1 << unit))
        yield f'0x{(exponent + 1075 << 52) + f - (1 << 52):016x}'


if __name__ == '__main__':
    check_table()
    check_logarithms()
    if sys.argv[1] == '--hard':
        with open(sys.argv[2], 'w', newline='\n') as file:
            file.writelines(line + '\n' for line in (*hard_texts(), *hard_floats()))
    else:
        prove()
        write(sys.argv[1])
