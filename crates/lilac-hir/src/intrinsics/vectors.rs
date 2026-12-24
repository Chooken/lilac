//! The intrinsics of vectors: the operations of numbers done to every lane at
//! once (`@f_add_32x4`), and those only a vector has (`@vector_shuffle`).

use lilac_ty::{is_vector_length, Builtin as Ty};

use super::{NumOp, Slot};

/// A vector type a name ends with: `32x4` after `@f_` is four `@fbit32`s.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Lanes {
    /// The type of a lane.
    pub lane: Ty,
    /// How many there are.
    pub count: u8,
}

impl Lanes {
    /// Whether the lanes are floats.
    #[must_use]
    pub fn is_float(self) -> bool {
        matches!(self.lane, Ty::FBit32 | Ty::FBit64)
    }

    /// What a comparison gives: integers as wide as the lanes.
    #[must_use]
    pub fn mask(self) -> Self {
        let lane = match self.lane {
            Ty::FBit32 => Ty::Bit32,
            Ty::FBit64 => Ty::Bit64,
            lane => lane,
        };
        Self { lane, ..self }
    }

    /// The type a call's operand or result has.
    #[must_use]
    pub fn slot(self) -> Slot {
        Slot::Vector(self.lane, self.count)
    }

    /// Reads `32x4`, after `@f_` when `float`.
    fn parse(suffix: &str, float: bool) -> Option<Self> {
        let (width, count) = suffix.split_once('x')?;
        let (lane, bytes) = match (width, float) {
            ("8", false) => (Ty::Bit8, 1),
            ("16", false) => (Ty::Bit16, 2),
            ("32", false) => (Ty::Bit32, 4),
            ("64", false) => (Ty::Bit64, 8),
            ("32", true) => (Ty::FBit32, 4),
            ("64", true) => (Ty::FBit64, 8),
            _ => return None,
        };
        let number: u8 = count.parse().ok()?;
        let is_plain = number.to_string() == count;
        (is_plain && is_vector_length(bytes, number.into())).then_some(Self {
            lane,
            count: number,
        })
    }
}

/// The operations every lane has beside the scalars' own.
const LANE_ONLY: [(&str, NumOp); 5] = [
    ("equal", NumOp::Equal),
    ("min", NumOp::Min),
    ("min_u", NumOp::MinU),
    ("max", NumOp::Max),
    ("max_u", NumOp::MaxU),
];

/// The operation and vector of a name's rest after `prefix`, one of `@i_`,
/// `@f_` and `@bit_`: `add_32x4`.
pub(super) fn parse(prefix: &str, rest: &str) -> Option<(NumOp, Lanes)> {
    let (name, suffix) = rest.rsplit_once('_')?;
    let float = prefix == "@f_";
    let lanes = Lanes::parse(suffix, float)?;
    let only = LANE_ONLY.iter().find(|(only, _)| *only == name);
    let op = match only {
        Some((_, op)) if prefix == "@i_" => *op,
        Some((_, NumOp::Equal)) if float => NumOp::Equal,
        _ if prefix == "@bit_" => NumOp::parse_bitwise(name)?,
        _ => NumOp::parse(name, float)?,
    };
    // A byte has no bytes to swap.
    let is_missing = op == NumOp::SwapBytes && lanes.lane == Ty::Bit8;
    (has_lanes(op, float) && !is_missing).then_some((op, lanes))
}

/// Whether vectors have `op`. No processor divides vectors of integers, says
/// whether each lane overflowed or takes a float remainder.
fn has_lanes(op: NumOp, float: bool) -> bool {
    match op {
        NumOp::Div => float,
        NumOp::DivU
        | NumOp::Mod
        | NumOp::ModU
        | NumOp::AddOverflows
        | NumOp::AddOverflowsU
        | NumOp::SubOverflows
        | NumOp::SubOverflowsU
        | NumOp::MulOverflows
        | NumOp::MulOverflowsU => false,
        _ => true,
    }
}

/// The vectors a completion list names: one register of any processor.
pub(super) const LISTED: [&str; 4] = ["8x16", "16x8", "32x4", "64x2"];

/// What each operation of a vector's lanes does.
pub(super) fn doc(op: NumOp) -> String {
    let each = match op {
        NumOp::Equal => {
            "Whether the lanes are the same number (for floats, a NaN equals nothing and `-0` is `0`)."
        }
        NumOp::MinU => "The lesser of `left` and `right` (unsigned).",
        NumOp::MaxU => "The greater of `left` and `right` (unsigned).",
        _ => "",
    };
    let what = if op.is_comparison() {
        "In each lane, every bit set for yes and none for no."
    } else {
        "In each lane at once."
    };
    if each.is_empty() {
        what.to_owned()
    } else {
        format!("{each} {what}")
    }
}
