"""Generates the tables and short polynomials of the quick tier of `Standard`'s
elementary functions.

    python tools/math-reference/gen_quick.py lib/Standard

It writes `float_single_tables.lilac` (`Float32`'s and `Float16`'s tier, whose
functions are in `float_single.lilac`). Each polynomial is the shortest
`minimax.py` finds for the error asked, and its `///` says the bound found for it.
"""
import math
import struct
import sys
from decimal import Decimal, localcontext
from fractions import Fraction

import minimax
import reference as R

factorial = math.factorial
lines = []


def emit(text=''):
    lines.append('    ' + text if text else '')


def literal(value):
    """A `Float64` literal for a double."""
    text = repr(float(value)).replace('e+', 'e')
    return text if 'e' in text or '.' in text else text + '.0'


def constant(name, value, doc):
    emit(f'/// {doc}')
    emit(f'{name}: Float64 => {literal(value)}')
    emit()


def terms(coefficients, x):
    """Estrin's scheme: the statements and the value of a polynomial in `x`."""
    parts = [literal(c) for c in coefficients]
    power, statements = x, []
    while len(parts) > 1:
        if len(parts) > 2:
            statements.append(f'{x}{2 * int(power[len(x):] or 1)}: Float64 = {power} * {power}')
        parts = [f'({parts[i]} + {power} * {parts[i + 1]})' if i + 1 < len(parts) else parts[i]
                 for i in range(0, len(parts), 2)]
        power = f'{x}{2 * int(power[len(x):] or 1)}'
    return statements, parts[0][1:-1]


def polynomial(name, doc, found):
    """A polynomial, with its error in its `///`."""
    coefficients, error = found
    emit(f'/// {doc}, within 2^{math.log2(error):.1f} of the result.')
    if len(coefficients) <= 4:
        value = literal(coefficients[-1])
        for c in reversed(coefficients[:-1]):
            value = f'{literal(c)} + x * ({value})' if value[0] != '-' or ' ' in value \
                else f'{literal(c)} + x * {value}'
        emit(f'{name}: function (x: Float64) Float64 => {value}')
    else:
        statements, value = terms(coefficients, 'x')
        emit(f'{name}: function (x: Float64) value: Float64 {{')
        for statement in statements:
            emit(f'    {statement}')
        emit(f'    value = {value}')
        emit('}')
    emit()


def table(name, doc, values, raw=False):
    """A table of `Float64`s (`@bit64`s when `raw`), and the function that
    reads one."""
    kind = '@bit64' if raw else 'Float64'
    cell = '@bit64' if raw else '@fbit64'
    show = (lambda v: f'0x{v:016X}') if raw else literal
    title = ''.join(part.capitalize() for part in name.split('_'))
    count = len(values)
    emit(f'{title}: structure {{')
    for i in range(count):
        emit(f'    v{i}: {kind}')
    emit('}')
    emit()
    emit(f'{name}: {title} = {title} {{')
    for i in range(0, count, 4):
        row = ', '.join(f'v{k} = {show(values[k])}' for k in range(i, min(i + 4, count)))
        emit(f'    {row}' + (',' if i + 4 < count else ''))
    emit('}')
    emit()
    emit(f'/// {doc}')
    emit(f'{name}_at: function (index: @bit_native) value: {kind} {{')
    emit(f'    view: ref @array({cell}, {count}) = '
         f'(ref {name}) as ref unknown as ref @array({cell}, {count})')
    emit(f'    value = @array_at(ref view, index)' + ('' if raw else ' as Float64'))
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
    print(name, count, wanted, math.log2(worst), file=sys.stderr)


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



def write(name, about):
    """Writes the lines so far to a file of the library, and starts again."""
    text = '\n'.join(lines).rstrip()
    lines.clear()
    with open(f'{sys.argv[1]}/{name}', 'w', newline='\n', encoding='utf-8') as file:
        file.write(f'''// Generated by tools/math-reference/gen_quick.py: edit that and rerun it.
//
// {about}

private {{
{text}
}}
''')


write('float_single_tables.lilac', 'The tables and polynomials of `float_single.lilac`.')
