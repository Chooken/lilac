//! What each operation on numbers gives, as `IR_SPEC.md` says and the LLVM
//! backend does. A value is its bits, in the low end of a `u64`, and zero above.

use lilac_float::{FloatBits, FloatWidth};
use lilac_ir::{ArithOp, ConvertOp, UnaryOp};

/// The lowest `bits` bits.
pub fn mask(bits: u8) -> u64 {
    u64::MAX >> (64 - u32::from(bits))
}

/// `value`, of `bits` bits, as a number with a sign.
#[allow(clippy::cast_possible_wrap)]
pub fn signed(value: u64, bits: u8) -> i64 {
    let shift = 64 - u32::from(bits);
    (value << shift) as i64 >> shift
}

#[allow(clippy::cast_sign_loss)]
fn unsigned(value: i64) -> u64 {
    value as u64
}

/// `op` on two values of `bits` bits. `None` for a division that has no
/// answer, which lowering's own test comes before.
pub fn pair(op: &ArithOp, bits: u8, left: u64, right: u64) -> Option<u64> {
    if op.is_float() {
        return Some(float_pair(op, bits, left, right));
    }
    let ones = mask(bits);
    let (a, b) = (signed(left, bits), signed(right, bits));
    let amount = right % u64::from(bits);
    let highest = signed(ones >> 1, bits);
    let clamp = |value: i128| {
        let value = value.clamp(-i128::from(highest) - 1, i128::from(highest));
        unsigned(i64::try_from(value).unwrap_or(0))
    };
    let (wide_a, wide_b) = (i128::from(a), i128::from(b));
    let (large_a, large_b) = (u128::from(left), u128::from(right));
    let fits = |value: i128| i128::from(highest) >= value && value > -i128::from(highest) - 2;
    let value = match op {
        ArithOp::IAdd => left.wrapping_add(right),
        ArithOp::ISub => left.wrapping_sub(right),
        ArithOp::IMul => left.wrapping_mul(right),
        ArithOp::IDiv => unsigned(a.checked_div(b)?),
        ArithOp::IDivU => left.checked_div(right)?,
        ArithOp::IMod => unsigned(a.checked_rem(b)?),
        ArithOp::IModU => left.checked_rem(right)?,
        ArithOp::And => left & right,
        ArithOp::Or => left | right,
        ArithOp::Xor => left ^ right,
        ArithOp::Shl => left << amount,
        ArithOp::Shr => unsigned(a >> amount),
        ArithOp::ShrU => left >> amount,
        ArithOp::Eq => u64::from(left == right),
        ArithOp::ILt => u64::from(a < b),
        ArithOp::ILtU | ArithOp::ISubOverflowsU => u64::from(left < right),
        ArithOp::IGt => u64::from(a > b),
        ArithOp::IGtU => u64::from(left > right),
        ArithOp::ILe => u64::from(a <= b),
        ArithOp::ILeU => u64::from(left <= right),
        ArithOp::IGe => u64::from(a >= b),
        ArithOp::IGeU => u64::from(left >= right),
        ArithOp::RotL => turned(left, amount, bits),
        ArithOp::RotR => turned(left, u64::from(bits) - amount, bits),
        ArithOp::IAddSat => clamp(wide_a + wide_b),
        ArithOp::ISubSat => clamp(wide_a - wide_b),
        ArithOp::IAddSatU => left.checked_add(right).map_or(ones, |sum| sum.min(ones)),
        ArithOp::ISubSatU => left.saturating_sub(right),
        ArithOp::IMulHigh => low_half((wide_a * wide_b) >> bits),
        ArithOp::IMulHighU => low_word((large_a * large_b) >> bits),
        ArithOp::IAddOverflows => u64::from(!fits(wide_a + wide_b)),
        ArithOp::ISubOverflows => u64::from(!fits(wide_a - wide_b)),
        ArithOp::IMulOverflows => u64::from(!fits(wide_a * wide_b)),
        ArithOp::IAddOverflowsU => u64::from(large_a + large_b > u128::from(ones)),
        ArithOp::IMulOverflowsU => u64::from(large_a * large_b > u128::from(ones)),
        _ => return None,
    };
    Some(value & ones)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn low_half(value: i128) -> u64 {
    value as u64
}

#[allow(clippy::cast_possible_truncation)]
fn low_word(value: u128) -> u64 {
    value as u64
}

/// `value` rotated left by `amount`, at most its width.
fn turned(value: u64, amount: u64, bits: u8) -> u64 {
    let amount = amount % u64::from(bits);
    if amount == 0 {
        value
    } else {
        value << amount | value >> (u64::from(bits) - amount)
    }
}

#[allow(clippy::cast_possible_truncation)]
fn single(bits: u64) -> f32 {
    f32::from_bits(bits as u32)
}

/// A half as a `Float32`, which has every one of them.
#[allow(clippy::cast_possible_truncation)]
fn half(bits: u64) -> f32 {
    let sign = (bits as u32 & 0x8000) << 16;
    let exponent = bits as u32 >> 10 & 0x1F;
    let fraction = bits as u32 & 0x3FF;
    let magnitude = match exponent {
        0 => {
            return f32::from_bits(sign) + single_of(fraction) * if sign == 0 { 1.0 } else { -1.0 }
        }
        0x1F => 0x7F80_0000 | fraction << 13,
        _ => (exponent + 112) << 23 | fraction << 13,
    };
    f32::from_bits(sign | magnitude)
}

/// A half's fraction when its exponent is the lowest: so many times 2^-24.
#[allow(clippy::cast_precision_loss)]
fn single_of(fraction: u32) -> f32 {
    fraction as f32 * f32::from_bits(0x3380_0000)
}

/// A `Float64` as the nearest half.
fn to_half(value: f64) -> u64 {
    let sign = value.to_bits() >> 48 & 0x8000;
    if value.is_nan() {
        return sign | 0x7E00 | value.to_bits() >> 42 & 0x1FF;
    }
    let near = FloatBits::F64(value.to_bits()).convert(FloatWidth::W16);
    match near {
        Some(near) => low_word(near.to_bits()),
        None => sign | 0x7C00,
    }
}

#[allow(clippy::cast_possible_truncation)]
fn float_pair(op: &ArithOp, bits: u8, left: u64, right: u64) -> u64 {
    if *op == ArithOp::FCopySign {
        let sign = 1 << (bits - 1);
        return left & (sign - 1) | right & sign;
    }
    if op.is_comparison() {
        // Every width has each of its values as a `Float64`.
        let (left, right) = (wide(left, bits), wide(right, bits));
        return u64::from(match op {
            ArithOp::FLt => left < right,
            ArithOp::FGt => left > right,
            ArithOp::FLe => left <= right,
            _ => left >= right,
        });
    }
    match bits {
        64 => double_pair(op, f64::from_bits(left), f64::from_bits(right)).to_bits(),
        32 => u64::from(single_pair(op, single(left), single(right)).to_bits()),
        // Rounding to 24 bits first changes nothing for one operation on halves.
        _ => to_half(f64::from(single_pair(op, half(left), half(right)))),
    }
}

macro_rules! pair_of {
    ($name:ident, $float:ty) => {
        #[allow(clippy::float_cmp)]
        fn $name(op: &ArithOp, left: $float, right: $float) -> $float {
            match op {
                ArithOp::FAdd => left + right,
                ArithOp::FSub => left - right,
                ArithOp::FMul => left * right,
                ArithOp::FDiv => left / right,
                ArithOp::FMod => left % right,
                _ if left.is_nan() || right.is_nan() => left + right,
                ArithOp::FMin if left == right && left.is_sign_negative() => left,
                ArithOp::FMax if left == right && left.is_sign_positive() => left,
                ArithOp::FMin if left < right => left,
                ArithOp::FMax if left > right => left,
                _ => right,
            }
        }
    };
}

pair_of!(single_pair, f32);
pair_of!(double_pair, f64);

/// A float of `bits` bits as a `Float64`, exactly.
fn wide(value: u64, bits: u8) -> f64 {
    match bits {
        64 => f64::from_bits(value),
        32 => f64::from(single(value)),
        _ => f64::from(half(value)),
    }
}

/// A `Float64` as the nearest float of `bits` bits.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64, bits: u8) -> u64 {
    match bits {
        64 => value.to_bits(),
        32 => u64::from((value as f32).to_bits()),
        _ => to_half(value),
    }
}

/// `op` on one value of `bits` bits.
pub fn unary(op: UnaryOp, bits: u8, value: u64) -> u64 {
    if op == UnaryOp::FAbs {
        return value & mask(bits) >> 1;
    }
    if op.is_float() {
        let number = wide(value, bits);
        // A root of 24 bits is right when it is rounded from one of 53, and what is
        // a whole number is one at every width.
        let made = match op {
            UnaryOp::FSqrt => number.sqrt(),
            UnaryOp::FFloor => number.floor(),
            UnaryOp::FCeil => number.ceil(),
            UnaryOp::FTrunc => number.trunc(),
            UnaryOp::FRound => number.round(),
            _ => number.round_ties_even(),
        };
        return narrow(made, bits);
    }
    let shift = 64 - u32::from(bits);
    match op {
        UnaryOp::CountOnes => u64::from(value.count_ones()),
        UnaryOp::LeadingZeros => u64::from(value.leading_zeros() - shift),
        UnaryOp::TrailingZeros => u64::from(value.trailing_zeros().min(u32::from(bits))),
        UnaryOp::SwapBytes => value.swap_bytes() >> shift,
        _ => value.reverse_bits() >> shift,
    }
}

/// `a * b + c`, rounded once.
pub fn multiply_add(bits: u8, a: u64, b: u64, c: u64) -> u64 {
    match bits {
        64 => f64::from_bits(a)
            .mul_add(f64::from_bits(b), f64::from_bits(c))
            .to_bits(),
        32 => u64::from(single(a).mul_add(single(b), single(c)).to_bits()),
        _ => {
            let whole = |value| FloatBits::from_bits(FloatWidth::W16, u128::from(value));
            let exact = whole(a)
                .zip(whole(b))
                .zip(whole(c))
                .and_then(|((a, b), c)| a.multiply_add(b, c));
            match exact {
                Some(value) => low_word(value.to_bits()),
                // Something in it isn't finite, so nothing is rounded.
                None => to_half(wide(a, 16) * wide(b, 16) + wide(c, 16)),
            }
        }
    }
}

/// `value` of `from` bits as one of `to` bits.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn convert(op: &ConvertOp, from: u8, to: u8, value: u64) -> u64 {
    match op {
        ConvertOp::Trunc | ConvertOp::ExtendZero | ConvertOp::Bitcast => value & mask(to),
        ConvertOp::ExtendSign => signed(value, from) as u64 & mask(to),
        ConvertOp::IntToFloat => match to {
            64 => (signed(value, from) as f64).to_bits(),
            32 => u64::from((signed(value, from) as f32).to_bits()),
            _ => whole_to_half(signed(value, from) < 0, signed(value, from).unsigned_abs()),
        },
        ConvertOp::UintToFloat => match to {
            64 => (value as f64).to_bits(),
            32 => u64::from((value as f32).to_bits()),
            _ => whole_to_half(false, value),
        },
        ConvertOp::FloatToInt => {
            let number = wide(value, from);
            let made = match to {
                64 => number as i64,
                32 => i64::from(number as i32),
                16 => i64::from(number as i16),
                _ => i64::from(number as i8),
            };
            made as u64 & mask(to)
        }
        ConvertOp::FloatToUint => {
            let number = wide(value, from);
            match to {
                64 => number as u64,
                32 => u64::from(number as u32),
                16 => u64::from(number as u16),
                _ => u64::from(number as u8),
            }
        }
        ConvertOp::FloatConvert => narrow(wide(value, from), to),
    }
}

fn whole_to_half(is_negative: bool, magnitude: u64) -> u64 {
    let near = FloatBits::from_int(is_negative, u128::from(magnitude), FloatWidth::W16);
    low_word(near.to_bits())
}
