//! Integer operations on constant bits, with the results and the panics
//! the lowered instructions have.

use lilac_hir::intrinsics::NumOp;

use crate::{ConstantPanic, Value};

/// All-ones mask of `width` bits.
pub fn mask_of(width: u32) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1 << width) - 1
    }
}

/// Two's-complement value of the low `width` bits.
pub fn sign_extend(value: u64, width: u32) -> i64 {
    if width >= 64 {
        return value.cast_signed();
    }
    let shift = 64 - width;
    (value << shift).cast_signed() >> shift
}

/// Why integer operation `op` on `left` (when known) and `right` at
/// `width` bits panics at run time: a zero divisor, or a signed `MIN`
/// divided by `-1`. The divisor alone decides a division by zero.
pub fn division_panic(
    op: NumOp,
    left: Option<u64>,
    right: u64,
    width: u32,
) -> Option<ConstantPanic> {
    if !op.is_division() {
        return None;
    }
    let mask = mask_of(width);
    if right & mask == 0 {
        return Some(ConstantPanic::ByZero);
    }
    let signed = matches!(op, NumOp::Div | NumOp::Mod);
    let min = 1u64 << (width - 1);
    let overflows = signed && right & mask == mask && left.is_some_and(|left| left & mask == min);
    overflows.then_some(ConstantPanic::Overflow)
}

/// Integer arithmetic as lowered (wrapping, signed and unsigned
/// variants) at operand width `width`; comparisons give `Int(0|1, 8)`.
/// `Ok(None)` is not constant (floats); a division or remainder that
/// panics at run time is `Err` with the reason.
pub fn eval_arith(
    op: NumOp,
    left: u64,
    right: u64,
    width: u32,
) -> Result<Option<Value>, ConstantPanic> {
    match division_panic(op, Some(left), right, width) {
        Some(panic) => Err(panic),
        None => Ok(fold_arith(op, left, right, width)),
    }
}

/// [`eval_arith`] once the operation is known not to panic.
pub fn fold_arith(op: NumOp, left: u64, right: u64, width: u32) -> Option<Value> {
    let mask = mask_of(width);
    let (left, right) = (left & mask, right & mask);
    let signed = |value: u64| sign_extend(value, width);
    let int = |value: u64| Some(Value::Int(value & mask, width));
    let flag = |value: bool| Some(Value::Int(u64::from(value), 8));
    match op {
        NumOp::Add => int(left.wrapping_add(right)),
        NumOp::Sub => int(left.wrapping_sub(right)),
        NumOp::Mul => int(left.wrapping_mul(right)),
        // `division_panic` ruled out a zero divisor and `MIN / -1` (at 64
        // bits the only quotient `i64` cannot hold).
        NumOp::Div => int(signed(left).checked_div(signed(right))?.cast_unsigned()),
        NumOp::Mod => int(signed(left).checked_rem(signed(right))?.cast_unsigned()),
        NumOp::DivU => int(left.checked_div(right)?),
        NumOp::ModU => int(left.checked_rem(right)?),
        NumOp::Lt => flag(signed(left) < signed(right)),
        NumOp::Gt => flag(signed(left) > signed(right)),
        NumOp::Le => flag(signed(left) <= signed(right)),
        NumOp::Ge => flag(signed(left) >= signed(right)),
        NumOp::LtU => flag(left < right),
        NumOp::GtU => flag(left > right),
        NumOp::LeU => flag(left <= right),
        NumOp::GeU => flag(left >= right),
        NumOp::And => int(left & right),
        NumOp::Or => int(left | right),
        NumOp::Xor => int(left ^ right),
        NumOp::Shl => int(left << (right % u64::from(width))),
        NumOp::Shr => int((signed(left) >> (right % u64::from(width))).cast_unsigned()),
        NumOp::ShrU => int(left >> (right % u64::from(width))),
        NumOp::RotateLeft | NumOp::RotateRight => {
            let amount = right % u64::from(width);
            let amount = if matches!(op, NumOp::RotateRight) {
                (u64::from(width) - amount) % u64::from(width)
            } else {
                amount
            };
            if amount == 0 {
                int(left)
            } else {
                int(left << amount | left >> (u64::from(width) - amount))
            }
        }
        // Signed values sign-extended into `i128` and unsigned ones as
        // they are: the exact result, then whether it fits the width.
        NumOp::AddOverflows
        | NumOp::SubOverflows
        | NumOp::MulOverflows
        | NumOp::AddSaturating
        | NumOp::SubSaturating
        | NumOp::MultiplyHigh => {
            let (a, b) = (i128::from(signed(left)), i128::from(signed(right)));
            let exact = match op {
                NumOp::AddOverflows | NumOp::AddSaturating => a + b,
                NumOp::SubOverflows | NumOp::SubSaturating => a - b,
                _ => a * b,
            };
            let max = (1i128 << (width - 1)) - 1;
            let min = -(1i128 << (width - 1));
            match op {
                NumOp::AddSaturating | NumOp::SubSaturating => {
                    int(low_bits(exact.clamp(min, max).cast_unsigned()))
                }
                NumOp::MultiplyHigh => int(low_bits((exact >> width).cast_unsigned())),
                _ => flag(exact < min || exact > max),
            }
        }
        NumOp::AddOverflowsU
        | NumOp::SubOverflowsU
        | NumOp::MulOverflowsU
        | NumOp::AddSaturatingU
        | NumOp::SubSaturatingU
        | NumOp::MultiplyHighU => {
            // In `u128` a sum or product of two 64-bit values is exact.
            let (a, b) = (u128::from(left), u128::from(right));
            let max = u128::from(mask);
            match op {
                NumOp::AddOverflowsU => flag(a + b > max),
                NumOp::AddSaturatingU => int(low_bits((a + b).min(max))),
                NumOp::SubOverflowsU => flag(a < b),
                NumOp::SubSaturatingU => int(low_bits(a.saturating_sub(b))),
                NumOp::MulOverflowsU => flag(a * b > max),
                _ => int(low_bits((a * b) >> width)),
            }
        }
        _ => None,
    }
}

/// The value of integer operation `op` on `value` at `width` bits.
pub fn fold_unary(op: NumOp, value: u64, width: u32) -> Option<Value> {
    let mask = mask_of(width);
    let value = value & mask;
    let unused = 64 - width;
    let result = match op {
        NumOp::CountOnes => u64::from(value.count_ones()),
        NumOp::LeadingZeros => u64::from(value.leading_zeros() - unused),
        NumOp::TrailingZeros => u64::from(value.trailing_zeros().min(width)),
        NumOp::SwapBytes => value.swap_bytes() >> unused,
        NumOp::Reverse => value.reverse_bits() >> unused,
        _ => return None,
    };
    Some(Value::Int(result & mask, width))
}

/// The low 64 bits of `value`.
#[allow(
    clippy::cast_possible_truncation,
    reason = "the low bits are the result"
)]
fn low_bits(value: u128) -> u64 {
    value as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_arith_unsigned_semantics() {
        assert_eq!(
            eval_arith(NumOp::GtU, u64::MAX, 1, 64),
            Ok(Some(Value::Int(1, 8)))
        );
        assert_eq!(
            eval_arith(NumOp::DivU, u64::MAX, 2, 64),
            Ok(Some(Value::Int(0x7fff_ffff_ffff_ffff, 64)))
        );
        assert_eq!(
            eval_arith(NumOp::ModU, 7, 3, 64),
            Ok(Some(Value::Int(1, 64)))
        );
        // `MIN` and `-1` bit patterns are ordinary unsigned operands.
        assert_eq!(
            eval_arith(NumOp::DivU, 0x80, 0xff, 8),
            Ok(Some(Value::Int(0, 8)))
        );
    }

    #[test]
    fn eval_arith_signed_and_wrapping() {
        // 0xff is -1 at 8 bits.
        assert_eq!(
            eval_arith(NumOp::Lt, 0xff, 0, 8),
            Ok(Some(Value::Int(1, 8)))
        );
        assert_eq!(
            eval_arith(NumOp::LtU, 0xff, 0, 8),
            Ok(Some(Value::Int(0, 8)))
        );
        assert_eq!(
            eval_arith(NumOp::Add, 0xff, 2, 8),
            Ok(Some(Value::Int(1, 8)))
        );
        assert_eq!(
            eval_arith(NumOp::Div, 0xfe, 0xff, 8),
            Ok(Some(Value::Int(2, 8)))
        );
        // -7 % 2 is -1: the remainder takes the dividend's sign.
        assert_eq!(
            eval_arith(NumOp::Mod, 0xf9, 2, 8),
            Ok(Some(Value::Int(0xff, 8)))
        );
        // A float's operation is no integer one.
        assert_eq!(eval_arith(NumOp::Sqrt, 1, 2, 32), Ok(None));
    }

    #[test]
    fn eval_arith_says_why_a_division_panics() {
        for op in [NumOp::Div, NumOp::DivU, NumOp::Mod, NumOp::ModU] {
            assert_eq!(eval_arith(op, 5, 0, 8), Err(ConstantPanic::ByZero));
            // Only the operand width's bits count.
            assert_eq!(eval_arith(op, 5, 0x100, 8), Err(ConstantPanic::ByZero));
        }
        for (min, width) in [(0x80, 8), (0x8000, 16), (0x8000_0000, 32), (1 << 63, 64)] {
            let minus_one = mask_of(width);
            for op in [NumOp::Div, NumOp::Mod] {
                assert_eq!(
                    eval_arith(op, min, minus_one, width),
                    Err(ConstantPanic::Overflow),
                    "{op:?} at {width} bits"
                );
            }
            // One more than `MIN`, or `MIN` by -2, is fine.
            assert_eq!(
                eval_arith(NumOp::Div, min + 1, minus_one, width),
                Ok(Some(Value::Int(min - 1, width)))
            );
            assert_eq!(
                eval_arith(NumOp::Div, min, minus_one - 1, width),
                Ok(Some(Value::Int(min >> 1, width)))
            );
        }
        // A zero divisor is known without the dividend; the overflow is not.
        assert_eq!(
            division_panic(NumOp::DivU, None, 0, 32),
            Some(ConstantPanic::ByZero)
        );
        assert_eq!(division_panic(NumOp::Div, None, 0xffff_ffff, 32), None);
        assert_eq!(division_panic(NumOp::Add, Some(1), 0, 32), None);
    }

    #[test]
    fn bit_operations_fold() {
        let fold = |op, left, right, width| eval_arith(op, left, right, width);
        // The amount is taken modulo the width.
        assert_eq!(
            fold(NumOp::RotateLeft, 0x81, 9, 8),
            Ok(Some(Value::Int(0x03, 8)))
        );
        assert_eq!(
            fold(NumOp::RotateRight, 0x81, 0, 8),
            Ok(Some(Value::Int(0x81, 8)))
        );
        assert_eq!(
            fold(NumOp::RotateRight, 1, 1, 64),
            Ok(Some(Value::Int(1 << 63, 64)))
        );
        let unary = |op, value, width| fold_unary(op, value, width);
        // Zero counts the width, never poison.
        assert_eq!(unary(NumOp::LeadingZeros, 0, 32), Some(Value::Int(32, 32)));
        assert_eq!(unary(NumOp::TrailingZeros, 0, 8), Some(Value::Int(8, 8)));
        assert_eq!(unary(NumOp::LeadingZeros, 1, 16), Some(Value::Int(15, 16)));
        assert_eq!(unary(NumOp::CountOnes, 0xF0F0, 16), Some(Value::Int(8, 16)));
        assert_eq!(
            unary(NumOp::SwapBytes, 0x1234, 16),
            Some(Value::Int(0x3412, 16))
        );
        assert_eq!(unary(NumOp::Reverse, 1, 8), Some(Value::Int(0x80, 8)));
        assert_eq!(unary(NumOp::Sqrt, 4, 32), None);
    }

    #[test]
    fn overflow_saturation_and_high_products_fold() {
        let fold = |op, left, right, width| eval_arith(op, left, right, width);
        let flag = |value: u64| Ok(Some(Value::Int(value, 8)));
        assert_eq!(fold(NumOp::AddOverflows, 0x7F, 1, 8), flag(1));
        assert_eq!(fold(NumOp::AddOverflows, 0x80, 0xFF, 8), flag(1));
        assert_eq!(fold(NumOp::AddOverflows, 0xFF, 1, 8), flag(0));
        assert_eq!(fold(NumOp::AddOverflowsU, 0xFF, 1, 8), flag(1));
        assert_eq!(fold(NumOp::SubOverflowsU, 0, 1, 32), flag(1));
        assert_eq!(fold(NumOp::SubOverflows, 1 << 63, 1, 64), flag(1));
        assert_eq!(fold(NumOp::MulOverflows, 1 << 32, 1 << 32, 64), flag(1));
        assert_eq!(fold(NumOp::MulOverflows, u64::MAX, u64::MAX, 64), flag(0));
        assert_eq!(fold(NumOp::MulOverflowsU, 0xFF, 0x101, 16), flag(0));
        assert_eq!(fold(NumOp::MulOverflowsU, 0x100, 0x100, 16), flag(1));
        let int = |value: u64, width| Ok(Some(Value::Int(value, width)));
        assert_eq!(fold(NumOp::AddSaturating, 100, 100, 8), int(0x7F, 8));
        assert_eq!(fold(NumOp::SubSaturating, 0x9C, 100, 8), int(0x80, 8));
        assert_eq!(fold(NumOp::AddSaturatingU, 200, 100, 8), int(0xFF, 8));
        assert_eq!(fold(NumOp::SubSaturatingU, 1, 2, 32), int(0, 32));
        assert_eq!(fold(NumOp::MultiplyHighU, 1 << 63, 4, 64), int(2, 64));
        assert_eq!(
            fold(NumOp::MultiplyHigh, u64::MAX, 1, 64),
            int(u64::MAX, 64)
        );
        assert_eq!(
            fold(NumOp::MultiplyHighU, u64::MAX, u64::MAX, 64),
            int(u64::MAX - 1, 64)
        );
        assert_eq!(fold(NumOp::MultiplyHigh, 0x80, 0x80, 8), int(0x40, 8));
    }

    /// The phase 1 integer operations against Rust's at one width.
    macro_rules! check_width {
        ($u:ty, $i:ty, $wide:ty, $uwide:ty, $a:expr, $b:expr) => {{
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_possible_wrap,
                clippy::cast_lossless,
                reason = "the operands are bits of the width"
            )]
            {
                let (a, b) = ($a as $u, $b as $u);
                let (sa, sb) = (a as $i, b as $i);
                let bits = <$u>::BITS;
                let cases: [(NumOp, u64); 14] = [
                    (
                        NumOp::RotateLeft,
                        a.rotate_left(u32::from(b as u8) % bits) as u64,
                    ),
                    (
                        NumOp::RotateRight,
                        a.rotate_right(u32::from(b as u8) % bits) as u64,
                    ),
                    (NumOp::AddSaturating, sa.saturating_add(sb) as $u as u64),
                    (NumOp::AddSaturatingU, a.saturating_add(b) as u64),
                    (NumOp::SubSaturating, sa.saturating_sub(sb) as $u as u64),
                    (NumOp::SubSaturatingU, a.saturating_sub(b) as u64),
                    (
                        NumOp::MultiplyHigh,
                        ((sa as $wide * sb as $wide) >> bits) as $u as u64,
                    ),
                    (
                        NumOp::MultiplyHighU,
                        ((a as $uwide * b as $uwide) >> bits) as $u as u64,
                    ),
                    (NumOp::AddOverflows, u64::from(sa.overflowing_add(sb).1)),
                    (NumOp::AddOverflowsU, u64::from(a.overflowing_add(b).1)),
                    (NumOp::SubOverflows, u64::from(sa.overflowing_sub(sb).1)),
                    (NumOp::SubOverflowsU, u64::from(a.overflowing_sub(b).1)),
                    (NumOp::MulOverflows, u64::from(sa.overflowing_mul(sb).1)),
                    (NumOp::MulOverflowsU, u64::from(a.overflowing_mul(b).1)),
                ];
                // A rotate's amount is the operand modulo the width; Rust's
                // takes a `u32`, so the amount here is the low byte.
                let amount = u64::from(b as u8);
                for (op, want) in cases {
                    let right = if matches!(op, NumOp::RotateLeft | NumOp::RotateRight) {
                        amount
                    } else {
                        b as u64
                    };
                    let Ok(Some(Value::Int(got, _))) = eval_arith(op, a as u64, right, bits) else {
                        panic!("{op:?} does not fold");
                    };
                    assert_eq!(got, want, "{op:?} {a:#x} {b:#x} at {bits}");
                }
                let unary: [(NumOp, u64); 4] = [
                    (NumOp::CountOnes, u64::from(a.count_ones())),
                    (NumOp::LeadingZeros, u64::from(a.leading_zeros())),
                    (NumOp::TrailingZeros, u64::from(a.trailing_zeros())),
                    (NumOp::Reverse, a.reverse_bits() as u64),
                ];
                for (op, want) in unary {
                    assert_eq!(
                        fold_unary(op, a as u64, bits),
                        Some(Value::Int(want, bits)),
                        "{op:?} {a:#x} at {bits}"
                    );
                }
            }
        }};
    }

    #[test]
    fn integer_folds_agree_with_rust() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let specials = [0, 1, u64::MAX, 1 << 63, (1 << 63) - 1, 0x80, 0x7F, 0xFF];
        let mut values: Vec<u64> = specials.to_vec();
        while values.len() < 300 {
            let value = next();
            values.push(value >> (value & 0x3F));
        }
        for &a in &values {
            for &b in values.iter().step_by(7) {
                check_width!(u8, i8, i16, u16, a, b);
                check_width!(u16, i16, i32, u32, a, b);
                check_width!(u32, i32, i64, u64, a, b);
                check_width!(u64, i64, i128, u128, a, b);
            }
        }
    }
}
