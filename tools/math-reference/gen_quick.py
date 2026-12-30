"""Generates the tables and short polynomials of the quick tiers of `Standard`'s
elementary functions.

    python tools/math-reference/gen_quick.py lib/Standard

It writes `float_single_tables.lilac` (`Float32`'s and `Float16`'s tier, whose
functions are in `float_single.lilac`) and `float_fast_tables.lilac` (`Float64`'s,
in `float_fast.lilac`) and `Simd/function_tables.lilac` (that of vectors, in
`Simd/functions.lilac`), with the tables in `tables/*.bin`: numbers of 64 bits, the
low byte first, which cost a compile nothing to read. Each polynomial is the
shortest `minimax.py` finds for the error asked, and its `///` says the bound
found for it.
"""
import math
import os
import struct
import sys
from decimal import Decimal, localcontext
from fractions import Fraction

import minimax
import reference as R

factorial = math.factorial
FOLDER = f'{sys.argv[1]}/tables'
lines = []
os.makedirs(FOLDER, exist_ok=True)
os.makedirs(f'{sys.argv[1]}/Simd', exist_ok=True)


def emit(text=''):
    lines.append('    ' + text if text else '')


def literal(value):
    """A `Float64` literal for a double."""
    text = repr(float(value)).replace('e+', 'e')
    return text if 'e' in text or '.' in text else text + '.0'


def constant(name, value, doc, kind='PlainFloat'):
    emit(f'/// {doc}')
    emit(f'{name}: {kind} => {literal(value)}')
    emit()


def terms(coefficients, x, kind='PlainFloat'):
    """Estrin's scheme: the statements and the value of a polynomial in `x`."""
    parts = [literal(c) for c in coefficients]
    power, statements = x, []
    while len(parts) > 1:
        if len(parts) > 2:
            statements.append(f'{x}{2 * int(power[len(x):] or 1)}: {kind} = {power} * {power}')
        parts = [f'({parts[i]} + {power} * {parts[i + 1]})' if i + 1 < len(parts) else parts[i]
                 for i in range(0, len(parts), 2)]
        power = f'{x}{2 * int(power[len(x):] or 1)}'
    return statements, parts[0][1:-1]


def polynomial(name, doc, found, kind='PlainFloat'):
    """A polynomial of a `kind`, with its error in its `///`."""
    coefficients, error = found
    emit(f'/// {doc}, within 2^{math.log2(error):.1f} of the result.')
    if len(coefficients) <= 4:
        value = literal(coefficients[-1])
        for c in reversed(coefficients[:-1]):
            value = f'{literal(c)} + x * ({value})' if value[0] != '-' or ' ' in value \
                else f'{literal(c)} + x * {value}'
        emit(f'{name}: function (x: {kind}) {kind} => {value}')
    else:
        statements, value = terms(coefficients, 'x', kind)
        emit(f'{name}: function (x: {kind}) value: {kind} {{')
        for statement in statements:
            emit(f'    {statement}')
        emit(f'    value = {value}')
        emit('}')
    emit()


def table(name, doc, values, raw=False, width=None):
    """A table of `Float64`s (`@bit64`s when `raw`) in a file of its own, and the
    function that reads one, or gives a whole row of `width`."""
    kind = '@bit64' if raw else 'PlainFloat'
    cell = '@bit64' if raw else '@fbit64'
    count = len(values)
    with open(f'{FOLDER}/{name}.bin', 'wb') as file:
        file.write(struct.pack(f'<{count}{"Q" if raw else "d"}', *values))
    start = f'ref @byte_buffer_ptr(@embed_file("tables/{name}.bin")) as ref unknown'
    emit(f'/// {doc}')
    if width:
        view = f'@array({cell}, {width})'
        emit(f'{name}_row: function (index: @bit_native) row: readonly {view} {{')
        emit(f'    start: ref unknown = {start}')
        emit(f'    offset: @bit_native = @i_mul_native(index, 0x{8 * width:X})')
        emit(f'    row = @ptr_add(start, offset) as ref {view}')
    else:
        view = f'@array({cell}, {count})'
        emit(f'{name}_at: function (index: @bit_native) value: {kind} {{')
        emit(f'    view: readonly {view} = {start} as ref {view}')
        emit(f'    value = @array_at(ref view, index)' + ('' if raw else ' as PlainFloat'))
    emit('}')
    emit()


def split_bits(value, bits):
    """`value` cut to its first `bits` bits, and the rest."""
    exponent = math.floor(math.log2(value))
    scale = Fraction(2) ** (bits - 1 - exponent)
    head = Fraction(int(value * scale)) / scale
    return head, value - head


# ---- exponentials ------------------------------------------------------------

STEPS = 128
powers = []
for j in range(STEPS):
    bits = struct.unpack('<Q', struct.pack('<d', float(Fraction(R.exp2_(Fraction(j, STEPS))))))[0]
    powers.append((bits - (j << 45)) % 2 ** 64)
table('single_powers', 'The bits of `2^(j / 128)`, less `j 2^45`: adding `N 2^45` for an `N = 128 k '
      '+ j`\n    /// gives those of `2^(N / 128)`.', powers, raw=True)
polynomial('single_exp_rest', '`(e^x - 1 - x) / x^2` for `|x| <= ln 2 / 256`',
           minimax.shortest([Fraction(1, factorial(i + 2)) for i in range(20)],
                            -Fraction(271, 100000), Fraction(271, 100000), 2 ** -52, 2))
polynomial('single_exp_m1_rest', '`(e^x - 1 - x) / x^2` for `|x| <= 1 / 2`',
           minimax.shortest([Fraction(1, factorial(i + 2)) for i in range(40)],
                            -Fraction(1, 2), Fraction(1, 2), 2 ** -48, 1, Fraction(3, 4)))

# ---- logarithms ----------------------------------------------------------------

logarithm = [Fraction((-1) ** (i + 1), i + 2) for i in range(44)]
polynomial('single_ln_rest', '`(ln(1 + x) - x) / x^2` for `|x| <= 2^-7`',
           minimax.shortest(logarithm, -Fraction(1, 128), Fraction(1, 128), 2 ** -53, 1))
polynomial('single_ln_1p_rest', '`(ln(1 + x) - x) / x^2` for `|x| <= 2^-6`',
           minimax.shortest(logarithm, -Fraction(1, 64), Fraction(1, 64), 2 ** -48, 1))

# ---- trigonometry --------------------------------------------------------------

PI = Fraction(R.pi(120))
constant('SINGLE_TURN_SCALE', 32 / PI, '`32 / π`: an angle in 64ths of a turn.')
first, rest = split_bits(PI / 32, 24)
second, rest = split_bits(rest, 24)
constant('SINGLE_STEP_1', first, '`π / 32` in 24 bits, so that `n` times it is exact for `n < 2^29`, ...')
constant('SINGLE_STEP_2', second, '... the next 24 bits ...')
constant('SINGLE_STEP_3', rest, '... and the rest.')
constant('SINGLE_PI', PI, '`π`.')
constant('SINGLE_HALF_PI', PI / 2, '`π / 2`.')
sines = []
for k in range(80):
    sine = R.sinpi_(Fraction(k, 32))
    sines.append(float(Fraction(sine)))
table('single_sines', '`sin(k π / 32)`; its cosine is 16 entries on.', sines)
reach = Fraction(492, 10000) ** 2
polynomial('single_sin_rest', '`(sin t - t) / t^3` for `|t| <= π / 64`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), factorial(2 * i + 3)) for i in range(14)],
                            0, reach, 2 ** -52, 1))
polynomial('single_cos_rest', '`(cos t - 1) / t^2` for `|t| <= π / 64`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), factorial(2 * i + 2)) for i in range(14)],
                            0, reach, 2 ** -52, 1))

# ---- inverse trigonometry ------------------------------------------------------

angles = [float(Fraction(R.atan_(Fraction(j, 64)))) if j else 0.0 for j in range(65)]
table('single_angles', '`atan(j / 64)`.', angles)
polynomial('single_atan_rest', '`(atan t - t) / t^3` for `|t| <= 1 / 120`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), 2 * i + 3) for i in range(14)],
                            0, Fraction(1, 120) ** 2, 2 ** -52, 1))
arcsine, share = [], Fraction(1)
for i in range(80):
    share *= Fraction(2 * i + 1, 2 * i + 2)
    arcsine.append(share / (2 * i + 3))
polynomial('single_asin_rest', '`(asin t - t) / t^3` for `|t| <= 1 / 2`, where `x = t^2`',
           minimax.shortest(arcsine, 0, Fraction(1, 4), 2 ** -47, 1))

# ---- roots ---------------------------------------------------------------------

CUBE_ROOT_BITS = 0x2A9F7893782DA1CE


def first_guess(a):
    """What the bits of `a`, divided by three, give as its cube root."""
    bits = struct.unpack('<Q', struct.pack('<d', a))[0]
    return struct.unpack('<d', struct.pack('<Q', bits // 3 + CUBE_ROOT_BITS))[0]


ratios = [first_guess(a) ** 3 / a for a in (1 + i / 4096 * 7 for i in range(4097))]
low, high = Fraction(min(ratios)) - 1 - Fraction(1, 1000), Fraction(max(ratios)) - 1 + Fraction(1, 1000)
inverse_root, share = [], Fraction(1)
for i in range(60):
    inverse_root.append(share)
    share = share * (Fraction(-1, 3) - i) / (i + 1)
emit('/// Added to a third of a number\'s bits, this gives nearly its cube root\'s.')
emit(f'SINGLE_CUBE_ROOT_BITS: @bit64 => 0x{CUBE_ROOT_BITS:X}')
emit()
polynomial('single_cube_root_fix', f'`(1 + x)^(-1/3)` for `{float(low):.3f} <= x <= {float(high):.3f}`',
           minimax.shortest(inverse_root, low, high, 2 ** -25))

# ---- erf and gamma ----------------------------------------------------------------


def pieces(name, doc, function, start, width, count, wanted):
    """A row of coefficients for each of `count` stretches `width` wide."""
    worst, values = 0.0, []
    for i in range(count):
        center = start + width * (i + Fraction(1, 2))
        series = minimax.sampled(lambda t: function(center + t), width / 2, 26)
        value = abs(float(series[0])) * 0.9
        found, error = minimax.fit(series, -width / 2, width / 2, wanted - 1, 0, Fraction(value))
        worst = max(worst, error)
        values += found
    table(name, f'{doc}, within 2^{math.log2(worst):.1f}: {wanted} coefficients to a row.', values)


def erf_slope(x):
    return Fraction(R.erf_(x)) / x if x else 2 / Fraction(R.pi(120).sqrt())


def erfc_scaled(x):
    with localcontext() as context:
        context.prec = 90
        return Fraction(R.dec(Fraction(R.erfc_(x))) * R.dec(x * x).exp())


pieces('single_erf_rows', '`erf(x) / x` around the middle of each sixteenth of `[0, 4]`',
       erf_slope, Fraction(0), Fraction(1, 16), 64, 7)
pieces('single_erfc_rows', '`erfc(x) e^(x^2)` around the middle of each eighth of `[0.5, 10.5]`',
       erfc_scaled, Fraction(1, 2), Fraction(1, 8), 80, 8)

polynomial('single_gamma_unit', '`gamma(2.5 + x)` for `|x| <= 1 / 2`',
           minimax.shortest(minimax.sampled(lambda t: Fraction(R.gamma_(Fraction(5, 2) + t)), Fraction(1, 2), 40),
                            -Fraction(1, 2), Fraction(1, 2), 2 ** -48, 0, 1))


def ln_gamma_slope(at):
    """`ln gamma(at + t) / t`, for `at` 1 or 2."""
    def slope(t):
        with localcontext() as context:
            context.prec = 90
            return Fraction(R.dec(Fraction(R.gamma_(at + t))).ln()) / t
    return slope


for at, name in [(1, 'one'), (2, 'two')]:
    reach = Fraction(1, 4)
    polynomial(f'single_ln_gamma_{name}', f'`ln gamma({at} + x) / x` for `|x| <= 1 / 4`',
               minimax.shortest(minimax.sampled(ln_gamma_slope(at), reach, 40), -reach, reach,
                                2 ** -47, 0, Fraction(3, 10)))
stirling = [Fraction(R.bernoulli(2 * k)) / (2 * k * (2 * k - 1)) for k in range(1, 18)]
polynomial('single_stirling', '`(ln gamma(z) - (z - 1/2) ln z + z - ln(2 π) / 2) z` for `z >= 8`, where '
           '`x = 1 / z^2`', minimax.shortest(stirling, 0, Fraction(1, 64), 2 ** -47))
with localcontext() as context:
    context.prec = 60
    constant('SINGLE_HALF_LN_2PI', Fraction((2 * R.pi(60)).ln() / 2), '`ln(2 π) / 2`.')



def write(name, about, using=''):
    """Writes the lines so far to a file of the library, and starts again."""
    text = '\n'.join(lines).rstrip()
    lines.clear()
    with open(f'{sys.argv[1]}/{name}', 'w', newline='\n', encoding='utf-8') as file:
        file.write(f'''// Generated by tools/math-reference/gen_quick.py: edit that and rerun it.
//
// {about}
{using}
private {{
{text}
}}
''')


write('float_single_tables.lilac', 'The tables and polynomials of `float_single.lilac`.')

# ---- the tier of `Float64`: pairs within 2^-64 or so --------------------------------


def odd(name, function, series, reach, error=2 ** -66):
    """The rest of an odd function, `(f(t) - t) / t^3`, near 0."""
    polynomial(name, f'`({function} t - t) / t^3` for `|t| <= {reach}`, where `x = t^2`',
               minimax.shortest(series, 0, reach ** 2, error, 1))


NEAR = Fraction(1, 64)
polynomial('fast_exp_m1_rest', '`(e^x - 1 - x - x^2 / 2) / x^3` for `|x| <= 1 / 32`',
           minimax.shortest([Fraction(1, factorial(i + 3)) for i in range(24)],
                            -2 * NEAR, 2 * NEAR, 2 ** -66, 2, Fraction(98, 100)))
odd('fast_sinh_rest', 'sinh', [Fraction(1, factorial(2 * i + 3)) for i in range(14)], 2 * NEAR)
odd('fast_asin_rest', 'asin', arcsine[:24], NEAR)
odd('fast_asinh_rest', 'asinh', [(-1) ** (i + 1) * c for i, c in enumerate(arcsine[:24])], NEAR)
polynomial('fast_ln_rest', '`(ln(1 + x) - x + x^2 / 2 - x^3 / 3) / x^4` for `|x| <= 2^-7`',
           minimax.shortest([Fraction((-1) ** (i + 1), i + 4) for i in range(24)],
                            -Fraction(1, 128), Fraction(1, 128), 2 ** -75, 3))
odd('fast_atanh_rest', 'atanh', [Fraction(1, 2 * i + 3) for i in range(24)], NEAR)
tangent = []
for i in range(1, 26):
    n = 2 * i + 2
    tangent.append(Fraction(R.bernoulli(n)) * 2 ** n * (2 ** n - 1) / factorial(n))
odd('fast_tanh_rest', 'tanh', tangent, NEAR)
odd('fast_atan_rest', 'atan', [Fraction((-1) ** (i + 1), 2 * i + 3) for i in range(20)],
    Fraction(1, 120))



def pair(name, value, doc):
    high = float(value)
    emit(f'/// {doc}')
    emit(f'{name}: Dd => Dd.new({literal(high)}, {literal(float(value - Fraction(high)))})')
    emit()


pair('FAST_THIRD', Fraction(1, 3), '`1 / 3`.')
pair('FAST_TWELFTH', Fraction(1, 12), '`1 / 12`, the first term of Stirling\'s series.')
TURN = 256
constant('FAST_TURN_SCALE', TURN / 2 / PI, '`128 / π`: an angle in 256ths of a turn.')
rest = PI / 128
for part, says in [(1, '`π / 128` in 33 bits, so that `n` times it is exact for `n < 2^20`, ...'),
                   (2, '... the next 33 bits ...')]:
    head, rest = split_bits(rest, 33)
    constant(f'FAST_STEP_{part}', head, says)
constant('FAST_STEP_3', rest, '... and the rest.')
sines = []
for k in range(TURN + TURN // 4):
    sine = Fraction(R.sinpi_(Fraction(k, TURN // 2)))
    if sine == 0:
        sines += [0.0, 0.0]
        continue
    head = split_bits(abs(sine), 26)[0] * (1 if sine > 0 else -1)
    sines += [float(head), float(sine - head)]
table('fast_sines', '`sin(k π / 128)` as 26 bits and a double; its cosine is 64 rows on.',
      sines)
reach = Fraction(1228, 100000)
odd('fast_sin_rest', 'sin', [Fraction((-1) ** (i + 1), factorial(2 * i + 3)) for i in range(12)], reach)
polynomial('fast_cos_rest', '`(cos t - 1 + t^2 / 2) / t^4` for `|t| <= π / 256`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** i, factorial(2 * i + 4)) for i in range(12)],
                            0, reach ** 2, 2 ** -70, 2))


ROW = 13


def fast_rows(name, doc, function, centers):
    """A row for each `(center, reach)`: the first coefficient as a pair, the
    second as 26 bits and a double, and the others."""
    wanted = ROW - 4
    worst, values = 0.0, []
    for center, reach in centers:
        series = minimax.sampled(lambda t: function(center + t), reach, 34)
        value = abs(series[0]) * Fraction(9, 10)
        found, error = minimax.fit(series[2:], -reach, reach, wanted - 1, 2, value)
        worst = max(worst, error)
        first = float(series[0])
        head = float(split_bits(abs(series[1]), 26)[0] * (1 if series[1] > 0 else -1))
        values += [first, float(series[0] - Fraction(first)), head,
                   float(series[1] - Fraction(head))] + found
    table(name, f'{doc}, within 2^{math.log2(worst):.1f}: {ROW} numbers to a row.', values,
          width=ROW)


def by_size(first, last):
    """The middles of the 32nds of each power of two from `2^first` to `last`."""
    centers, power = [], Fraction(2) ** first
    while power < last:
        for k in range(32):
            if power * (1 + Fraction(k, 32)) < last:
                centers.append((power * (1 + Fraction(2 * k + 1, 64)), power / 64))
        power *= 2
    return centers


def ln_gamma_quotient(x):
    with localcontext() as context:
        context.prec = 90
        return Fraction(R.dec(Fraction(R.gamma_(x))).ln()) / ((x - 1) * (x - 2))


polynomial('fast_erf_rest', '`(erf(t) √π / (2 t) - 1) / t^2` for `|t| <= 1 / 64`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), factorial(i + 1) * (2 * i + 3)) for i in range(14)],
                            0, NEAR ** 2, 2 ** -66, 1))
fast_rows('fast_erf', '`erf` around the middle of each 32nd of a power of two from 1/64 to 6',
          lambda x: Fraction(R.erf_(x)), by_size(-6, 6))
fast_rows('fast_erfc', '`erfc(x) e^(x^2)` around the middle of each 32nd of a power of two from '
          '1/2 to 27', erfc_scaled, by_size(-1, 27))
fast_rows('fast_gamma', '`gamma` around the middle of each 32nd of `[2, 3]`',
          lambda x: Fraction(R.gamma_(x)),
          [(2 + Fraction(2 * k + 1, 64), Fraction(1, 64)) for k in range(32)])
fast_rows('fast_ln_gamma', '`ln gamma(x) / ((x - 1) (x - 2))` around the middle of each 32nd of a '
          'power of two from 1/2 to 8', ln_gamma_quotient, by_size(-1, 8))
polynomial('fast_stirling_rest', '`((ln gamma(z) - (z - 1/2) ln z + z - ln(2 π) / 2) z - 1 / 12) / x` for '
           '`z >= 8`, where `x = 1 / z^2`',
           minimax.shortest(stirling[1:], 0, Fraction(1, 64), 2 ** -66, 1))

write('float_fast_tables.lilac', 'The tables and polynomials of `float_fast.lilac`.')

# ---- the tier of `Float32x4`: polynomials alone, for every lane at once ----------------

QUAD = 'Float64x4'
with localcontext() as context:
    context.prec = 80
    ln_2, quarter = Fraction(Decimal(2).ln()), Fraction(R.pi(70)) / 2
high, low = split_bits(ln_2, 40)
constant('LANES_LN_2_HIGH', high, 'The first 40 bits of `ln 2`.', 'Float64')
constant('LANES_LN_2_LOW', low, 'The rest of `ln 2`.', 'Float64')
first, low = split_bits(quarter, 28)
second, low = split_bits(low, 28)
constant('LANES_QUARTER_1', first, 'The first 28 bits of `π / 2`.', 'Float64')
constant('LANES_QUARTER_2', second, 'The next 28 bits of `π / 2`.', 'Float64')
constant('LANES_QUARTER_3', low, 'The rest of `π / 2`.', 'Float64')
half = Fraction(34658, 100000)
polynomial('lanes_exp_rest', '`(e^x - 1 - x) / x^2` for `|x| <= ln 2 / 2`',
           minimax.shortest([Fraction(1, factorial(i + 2)) for i in range(34)],
                            -half, half, 2 ** -48, 2, Fraction(7, 10)), QUAD)
polynomial('lanes_ln_rest', '`(2 atanh z - 2 z) / z^3` for `|z| <= 0.1716`, where `x = z^2`',
           minimax.shortest([Fraction(2, 2 * i + 3) for i in range(24)],
                            0, Fraction(1716, 10000) ** 2, 2 ** -52, 1, 2), QUAD)
eighth = Fraction(7855, 10000) ** 2
polynomial('lanes_sin_rest', '`(sin t - t) / t^3` for `|t| <= π / 4`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), factorial(2 * i + 3)) for i in range(20)],
                            0, eighth, 2 ** -48, 1, Fraction(9, 10)), QUAD)
polynomial('lanes_cos_rest', '`(cos t - 1) / t^2` for `|t| <= π / 4`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), factorial(2 * i + 2)) for i in range(20)],
                            0, eighth, 2 ** -48, 1, Fraction(7, 10)), QUAD)
polynomial('lanes_atan_rest', '`(atan t - t) / t^3` for `|t| <= tan(π / 8)`, where `x = t^2`',
           minimax.shortest([Fraction((-1) ** (i + 1), 2 * i + 3) for i in range(60)],
                            0, Fraction(41422, 100000) ** 2, 2 ** -48, 1, Fraction(9, 10)), QUAD)
polynomial('lanes_asin_rest', '`(asin t - t) / t^3` for `|t| <= 1 / 2`, where `x = t^2`',
           minimax.shortest(arcsine, 0, Fraction(1, 4), 2 ** -47, 1), QUAD)

write('Simd/function_tables.lilac', 'The polynomials of `functions.lilac`.', '\nusing Standard\n')
