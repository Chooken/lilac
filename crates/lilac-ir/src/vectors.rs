//! Operations on vectors: what each is, how it prints, and the types it
//! takes, which the verifier checks.

use crate::print::print_op;
use crate::{ArithOp, ConvertOp, LirTy, Reg, UnaryOp};

/// An operation on two vectors, lane by lane.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum LaneOp {
    /// An operation of [`LirInst::Arith`]. A comparison gives a mask
    /// ([`LirTy::mask`]).
    Arith(ArithOp),
    /// `equal`: whether the lanes are the same number (as a float's `==` is:
    /// a NaN equals nothing, and `-0` is `0`). It gives a mask.
    Equal,
    /// `i.min` (signed).
    Min,
    /// `i.min.u`.
    MinU,
    /// `i.max` (signed).
    Max,
    /// `i.max.u`.
    MaxU,
}

impl LaneOp {
    /// Whether the result is a mask.
    #[must_use]
    pub fn is_comparison(&self) -> bool {
        match self {
            Self::Arith(op) => op.is_comparison(),
            other => *other == Self::Equal,
        }
    }

    /// Whether it takes lanes of type `lane`. No processor divides vectors of
    /// integers or says whether each lane overflowed.
    fn takes(&self, lane: &LirTy) -> bool {
        match self {
            Self::Equal => true,
            Self::Arith(op) => op.is_float() == lane.is_float() && has_lanes(op),
            Self::Min | Self::MinU | Self::Max | Self::MaxU => lane.is_int(),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Arith(op) => print_op(op),
            Self::Equal => "equal",
            Self::Min => "i.min",
            Self::MinU => "i.min.u",
            Self::Max => "i.max",
            Self::MaxU => "i.max.u",
        }
    }
}

/// Whether `op` is one of a vector's operations.
fn has_lanes(op: &ArithOp) -> bool {
    !matches!(
        op,
        ArithOp::Eq
            | ArithOp::IDiv
            | ArithOp::IDivU
            | ArithOp::IMod
            | ArithOp::IModU
            | ArithOp::FMod
            | ArithOp::IAddOverflows
            | ArithOp::IAddOverflowsU
            | ArithOp::ISubOverflows
            | ArithOp::ISubOverflowsU
            | ArithOp::IMulOverflows
            | ArithOp::IMulOverflowsU
    )
}

/// An operation on vectors ([`LirInst::Vector`]). `#t` is the result's type.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum VectorOp {
    /// Two vectors of one type, lane by lane.
    Pair(LaneOp),
    /// One vector, lane by lane.
    Unary(UnaryOp),
    /// `a * b + c`, lane by lane, each rounded once.
    MulAdd,
    /// Each lane converted, to a vector of as many.
    Convert(ConvertOp),
    /// `reinterpret`: the same bytes as a vector of the same size.
    Reinterpret,
    /// `splat`: a scalar in every lane.
    Splat,
    /// `extract`: the lane an index (`#bit_native`, modulo the count) names.
    Extract,
    /// `insert`: the vector with that lane replaced by a scalar.
    Insert,
    /// `shuffle`: for each number, that lane of the first vector, or past its
    /// end, of the second.
    Shuffle(Vec<u8>),
    /// `select`: each lane of the first vector where the mask's is not zero,
    /// else of the second.
    Select,
    /// `reduce`: the first half of the lanes combined with the second, until
    /// one is left.
    Reduce(LaneOp),
    /// `load`: reads a vector at any address (`ref #unknown`).
    Load,
    /// `store`: writes one to any address. It has no result; `#t` is what it
    /// writes.
    Store,
}

impl VectorOp {
    /// Why it cannot take operands of the types `args` and give a `ty`, or
    /// `None` when it can.
    pub(crate) fn problem(&self, args: &[&LirTy], ty: &LirTy) -> Option<String> {
        let fits = match (self, args) {
            (Self::Pair(op), [left, right]) => {
                let gives = if op.is_comparison() {
                    left.mask()
                } else {
                    Some((*left).clone())
                };
                left == right
                    && lane_of(left).is_some_and(|lane| op.takes(lane))
                    && gives.as_ref() == Some(ty)
            }
            (Self::Unary(op), [value]) => {
                let takes = |lane: &LirTy| {
                    let is_byte = *lane == LirTy::Bit(8);
                    op.is_float() == lane.is_float() && !(*op == UnaryOp::SwapBytes && is_byte)
                };
                *value == ty && lane_of(ty).is_some_and(takes)
            }
            (Self::MulAdd, [a, b, c]) => {
                let same = [a, b, c].iter().all(|operand| **operand == ty);
                same && lane_of(ty).is_some_and(LirTy::is_float)
            }
            (Self::Convert(op), [value]) => converts(op, value, ty),
            (Self::Reinterpret, [value]) => bytes(value).is_some() && bytes(value) == bytes(ty),
            (Self::Splat, [value]) => lane_of(ty) == Some(*value),
            (Self::Extract, [vector, index]) => {
                lane_of(vector) == Some(ty) && **index == LirTy::BitNative
            }
            (Self::Insert, [vector, index, value]) => {
                *vector == ty && **index == LirTy::BitNative && lane_of(ty) == Some(*value)
            }
            (Self::Shuffle(picks), [left, right]) => {
                let lanes = left.lanes().map_or(0, |(_, count)| count);
                let gives = ty.lanes().map_or(0, |(_, count)| count);
                left == right
                    && lane_of(left).is_some()
                    && lane_of(left) == lane_of(ty)
                    && gives == picks.len() as u64
                    && picks.iter().all(|pick| u64::from(*pick) < 2 * lanes)
            }
            (Self::Select, [mask, left, right]) => {
                left == right && *left == ty && ty.mask().as_ref() == Some(*mask)
            }
            (Self::Reduce(op), [vector]) => {
                let lane = lane_of(vector);
                lane == Some(ty) && op.takes(ty) && !op.is_comparison()
            }
            (Self::Load, [address]) => address.is_ref() && lane_of(ty).is_some(),
            (Self::Store, [address, value]) => {
                address.is_ref() && *value == ty && lane_of(ty).is_some()
            }
            _ => false,
        };
        if fits {
            return None;
        }
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let name = self.name();
        Some(format!(
            "`{name}` cannot take `{}` and give a `{ty}`",
            args.join("`, `")
        ))
    }

    fn name(&self) -> String {
        let name = match self {
            Self::Pair(op) => op.name(),
            Self::Unary(op) => op.name(),
            Self::MulAdd => "f.mul.add",
            Self::Convert(op) => op.name(),
            Self::Reinterpret => "reinterpret",
            Self::Splat => "splat",
            Self::Extract => "extract",
            Self::Insert => "insert",
            Self::Shuffle(_) => "shuffle",
            Self::Select => "select",
            Self::Reduce(op) => return format!("vector.reduce.{}", op.name()),
            Self::Load => "load",
            Self::Store => "store",
        };
        format!("vector.{name}")
    }

    /// The instruction's text.
    pub(crate) fn print(&self, args: &[Reg], dst: Option<&Reg>, ty: &LirTy) -> String {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let args = args.join(", ");
        let name = self.name();
        let picks = match self {
            Self::Shuffle(picks) => {
                let picks: Vec<String> = picks.iter().map(ToString::to_string).collect();
                format!(" [{}]", picks.join(", "))
            }
            _ => String::new(),
        };
        match dst {
            Some(dst) => format!("{dst}: {ty} = {name} {args}{picks}"),
            None => format!("{name} {args}"),
        }
    }
}

/// The lane type of a vector `ty`.
fn lane_of(ty: &LirTy) -> Option<&LirTy> {
    ty.lanes().map(|(lane, _)| lane)
}

/// How many bits a lane holds, or `None` for a type that is no lane.
fn lane_bits(lane: &LirTy) -> Option<u16> {
    match lane {
        LirTy::Bit(bits) | LirTy::FBit(bits @ (32 | 64)) => Some(*bits),
        _ => None,
    }
}

/// The bytes of a vector `ty`.
fn bytes(ty: &LirTy) -> Option<u64> {
    let (lane, count) = ty.lanes()?;
    Some(u64::from(lane_bits(lane)? / 8) * count)
}

/// Whether `op` converts the lanes of a `from` to those of a `to`.
fn converts(op: &ConvertOp, from: &LirTy, to: &LirTy) -> bool {
    let (Some((from, count)), Some((to, to_count))) = (from.lanes(), to.lanes()) else {
        return false;
    };
    let (Some(from_bits), Some(to_bits)) = (lane_bits(from), lane_bits(to)) else {
        return false;
    };
    count == to_count
        && match op {
            ConvertOp::Trunc => from.is_int() && to.is_int() && to_bits < from_bits,
            ConvertOp::ExtendZero | ConvertOp::ExtendSign => {
                from.is_int() && to.is_int() && to_bits > from_bits
            }
            ConvertOp::IntToFloat | ConvertOp::UintToFloat => from.is_int() && to.is_float(),
            ConvertOp::FloatToInt | ConvertOp::FloatToUint => from.is_float() && to.is_int(),
            ConvertOp::FloatConvert => from.is_float() && to.is_float() && from != to,
            ConvertOp::Bitcast => false,
        }
}

impl LirTy {
    /// Whether this is a vector whose lanes a processor has: `#bitN`,
    /// `#fbit32` or `#fbit64`, a power of two of them in at most 64 bytes.
    pub(crate) fn is_valid_vector(&self) -> bool {
        let count = self.lanes().map_or(0, |(_, count)| count);
        count >= 2 && count.is_power_of_two() && bytes(self).is_some_and(|bytes| bytes <= 64)
    }
}
