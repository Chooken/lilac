//! Float operations on constant bits ([`FloatBits`]'s exact ones).

use std::cmp::Ordering;

use lilac_float::{FloatBits, FloatOp, Rounding};
use lilac_hir::intrinsics::{Intrinsic, NumOp};

use crate::Value;

/// Whether `intrinsic` takes or makes a float.
pub fn is_float_intrinsic(intrinsic: Intrinsic) -> bool {
    matches!(
        intrinsic,
        Intrinsic::Float(..)
            | Intrinsic::FbitToBits(_)
            | Intrinsic::BitsToFbit(_)
            | Intrinsic::IntToFloat
            | Intrinsic::UintToFloat
            | Intrinsic::FloatToInt
            | Intrinsic::FloatToUint
            | Intrinsic::FloatConvert
    )
}

/// One-operand float intrinsic `op` on `value`.
pub fn fold_float_unary(op: NumOp, value: FloatBits) -> Option<FloatBits> {
    match op {
        NumOp::Negate => Some(value.negate()),
        NumOp::Abs => Some(value.abs()),
        NumOp::Sqrt => value.sqrt(),
        NumOp::Floor => value.round_to_integral(Rounding::Floor),
        NumOp::Ceil => value.round_to_integral(Rounding::Ceil),
        NumOp::Trunc => value.round_to_integral(Rounding::Trunc),
        NumOp::Round => value.round_to_integral(Rounding::NearestAway),
        NumOp::RoundEven => value.round_to_integral(Rounding::NearestEven),
        _ => None,
    }
}

/// Two-operand float intrinsic `op`: arithmetic on finite operands with a
/// finite result ([`FloatBits::apply`]), `minimum`/`maximum`, the sign
/// copy, and the comparisons (false with a NaN).
pub fn fold_float_binary(op: NumOp, left: FloatBits, right: FloatBits) -> Option<Value> {
    let arith = |op: FloatOp| left.apply(op, right).ok().map(Value::Float);
    let order = |test: fn(Ordering) -> bool| {
        let holds = left.compare(right).is_some_and(test);
        Some(Value::Int(u64::from(holds), 8))
    };
    match op {
        NumOp::Add => arith(FloatOp::Add),
        NumOp::Sub => arith(FloatOp::Sub),
        NumOp::Mul => arith(FloatOp::Mul),
        NumOp::Div => arith(FloatOp::Div),
        NumOp::Mod => arith(FloatOp::Rem),
        NumOp::Min => left.minimum(right).map(Value::Float),
        NumOp::Max => left.maximum(right).map(Value::Float),
        NumOp::CopySign => Some(Value::Float(left.copy_sign(right))),
        NumOp::Lt => order(Ordering::is_lt),
        NumOp::Gt => order(Ordering::is_gt),
        NumOp::Le => order(Ordering::is_le),
        NumOp::Ge => order(Ordering::is_ge),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_operations_fold_unless_the_result_is_a_nan() {
        let float = |bits: u64| FloatBits::F64(bits);
        let (one, two) = (float(0x3FF0_0000_0000_0000), float(0x4000_0000_0000_0000));
        let nan = float(0x7FF8_0000_0000_0000);
        assert_eq!(
            fold_float_unary(NumOp::Sqrt, two),
            Some(float(0x3FF6_A09E_667F_3BCD))
        );
        assert_eq!(fold_float_unary(NumOp::Sqrt, one.negate()), None);
        assert_eq!(
            fold_float_unary(NumOp::Negate, nan),
            Some(float(0xFFF8_0000_0000_0000))
        );
        assert_eq!(fold_float_binary(NumOp::Min, one, nan), None);
        // A comparison with a NaN is false, which every target agrees on.
        assert_eq!(
            fold_float_binary(NumOp::Lt, nan, one),
            Some(Value::Int(0, 8))
        );
        assert_eq!(
            fold_float_binary(NumOp::Ge, two, one),
            Some(Value::Int(1, 8))
        );
        assert_eq!(
            fold_float_binary(NumOp::Add, one, two),
            Some(Value::Float(float(0x4008_0000_0000_0000)))
        );
        // A division by zero is not folded.
        assert_eq!(fold_float_binary(NumOp::Div, one, float(0)), None);
    }
}
