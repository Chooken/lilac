//! The IR operation each numeric intrinsic is.

use lilac_hir::intrinsics::NumOp;
use lilac_ir::{ArithOp, LaneOp, UnaryOp};
use lilac_span::Span;

/// The IR operation of a binary numeric intrinsic (`None` for `negate`, or an
/// unsigned operation on floats).
pub(crate) fn arith_op(op: NumOp, float: bool) -> Option<ArithOp> {
    Some(match (op, float) {
        (NumOp::Add, false) => ArithOp::IAdd,
        (NumOp::Sub, false) => ArithOp::ISub,
        (NumOp::Mul, false) => ArithOp::IMul,
        (NumOp::Div, false) => ArithOp::IDiv,
        (NumOp::DivU, false) => ArithOp::IDivU,
        (NumOp::Mod, false) => ArithOp::IMod,
        (NumOp::ModU, false) => ArithOp::IModU,
        (NumOp::Lt, false) => ArithOp::ILt,
        (NumOp::Gt, false) => ArithOp::IGt,
        (NumOp::Le, false) => ArithOp::ILe,
        (NumOp::Ge, false) => ArithOp::IGe,
        (NumOp::LtU, false) => ArithOp::ILtU,
        (NumOp::GtU, false) => ArithOp::IGtU,
        (NumOp::LeU, false) => ArithOp::ILeU,
        (NumOp::GeU, false) => ArithOp::IGeU,
        (NumOp::And, false) => ArithOp::And,
        (NumOp::Or, false) => ArithOp::Or,
        (NumOp::Xor, false) => ArithOp::Xor,
        (NumOp::Shl, false) => ArithOp::Shl,
        (NumOp::Shr, false) => ArithOp::Shr,
        (NumOp::ShrU, false) => ArithOp::ShrU,
        (NumOp::RotateLeft, false) => ArithOp::RotL,
        (NumOp::RotateRight, false) => ArithOp::RotR,
        (NumOp::AddOverflows, false) => ArithOp::IAddOverflows,
        (NumOp::AddOverflowsU, false) => ArithOp::IAddOverflowsU,
        (NumOp::SubOverflows, false) => ArithOp::ISubOverflows,
        (NumOp::SubOverflowsU, false) => ArithOp::ISubOverflowsU,
        (NumOp::MulOverflows, false) => ArithOp::IMulOverflows,
        (NumOp::MulOverflowsU, false) => ArithOp::IMulOverflowsU,
        (NumOp::AddSaturating, false) => ArithOp::IAddSat,
        (NumOp::AddSaturatingU, false) => ArithOp::IAddSatU,
        (NumOp::SubSaturating, false) => ArithOp::ISubSat,
        (NumOp::SubSaturatingU, false) => ArithOp::ISubSatU,
        (NumOp::MultiplyHigh, false) => ArithOp::IMulHigh,
        (NumOp::MultiplyHighU, false) => ArithOp::IMulHighU,
        (NumOp::Min, true) => ArithOp::FMin,
        (NumOp::Max, true) => ArithOp::FMax,
        (NumOp::CopySign, true) => ArithOp::FCopySign,
        (NumOp::Add, true) => ArithOp::FAdd,
        (NumOp::Sub, true) => ArithOp::FSub,
        (NumOp::Mul, true) => ArithOp::FMul,
        (NumOp::Div, true) => ArithOp::FDiv,
        (NumOp::Mod, true) => ArithOp::FMod,
        (NumOp::Lt, true) => ArithOp::FLt,
        (NumOp::Gt, true) => ArithOp::FGt,
        (NumOp::Le, true) => ArithOp::FLe,
        (NumOp::Ge, true) => ArithOp::FGe,
        _ => return None,
    })
}

/// The operation of a binary numeric intrinsic on two vectors.
pub(crate) fn lane_op(op: NumOp, float: bool, span: Span) -> LaneOp {
    match (op, float) {
        (NumOp::Equal, _) => LaneOp::Equal,
        (NumOp::Min, false) => LaneOp::Min,
        (NumOp::MinU, false) => LaneOp::MinU,
        (NumOp::Max, false) => LaneOp::Max,
        (NumOp::MaxU, false) => LaneOp::MaxU,
        _ => match arith_op(op, float) {
            Some(op) => LaneOp::Arith(op),
            None => lilac_error::bug!(span, "`{op:?}` is no operation of a vector"),
        },
    }
}

/// The IR operation of a one-operand numeric intrinsic other than
/// `negate` and `not` (which lower to binary operations).
pub(crate) fn unary_op(op: NumOp, float: bool) -> Option<UnaryOp> {
    Some(match (op, float) {
        (NumOp::CountOnes, false) => UnaryOp::CountOnes,
        (NumOp::LeadingZeros, false) => UnaryOp::LeadingZeros,
        (NumOp::TrailingZeros, false) => UnaryOp::TrailingZeros,
        (NumOp::SwapBytes, false) => UnaryOp::SwapBytes,
        (NumOp::Reverse, false) => UnaryOp::Reverse,
        (NumOp::Sqrt, true) => UnaryOp::FSqrt,
        (NumOp::Abs, true) => UnaryOp::FAbs,
        (NumOp::Floor, true) => UnaryOp::FFloor,
        (NumOp::Ceil, true) => UnaryOp::FCeil,
        (NumOp::Trunc, true) => UnaryOp::FTrunc,
        (NumOp::Round, true) => UnaryOp::FRound,
        (NumOp::RoundEven, true) => UnaryOp::FRoundEven,
        _ => return None,
    })
}
