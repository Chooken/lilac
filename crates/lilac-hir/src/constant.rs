//! What a checked program knows at compile time: constant values, and the
//! answers the constant walk (`lilac-const`) leaves on expressions.

use lilac_float::FloatBits;
use lilac_resolve::DefId;

use crate::FuncKey;

/// What is known about an expression before the program runs, kept on it
/// ([`crate::HirExpr::known`]) for lowering to read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known {
    /// The bits of a constant integer: an `@array_at` index, or an operand
    /// of an integer division.
    Int(u64),
    /// Which way a branch on this condition goes.
    Goes {
        /// Whether it holds.
        taken: bool,
        /// Whether part of it still runs for its effects (`x() and <a
        /// false test>`): it is not constant, only its outcome is known.
        runs: bool,
    },
    /// The arm a `match` on this scrutinee takes; `None` is the `else`.
    Arm(Option<usize>),
}

/// A constant value.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    /// Integer bits plus the width in bits.
    Int(u64, u32),
    /// A float's exact pattern. Only operations whose result the target
    /// cannot change make one: never a NaN, which hardware makes
    /// differently ([`FloatBits`]'s operations).
    Float(FloatBits),
    /// Object fields in layout order.
    Aggregate(Vec<Value>),
    /// Enum variant index and payload.
    Variant(u32, Option<Box<Value>>),
    /// A function's address (`ref f`). A global's initializer stores one;
    /// nothing computes with it.
    Func(FuncKey),
    /// A global's address (`ref G`), like [`Value::Func`].
    Global(DefId),
}

impl Value {
    /// Truthiness of a condition (non-zero, as `branch.if` tests it).
    pub fn truthy(&self) -> Option<bool> {
        match self {
            Self::Int(bits, _) => Some(*bits != 0),
            Self::Float(_)
            | Self::Aggregate(_)
            | Self::Variant(..)
            | Self::Func(_)
            | Self::Global(_) => None,
        }
    }

    /// Whether this is an address.
    pub fn is_address(&self) -> bool {
        matches!(self, Self::Func(_) | Self::Global(_))
    }

    /// Whether this is or holds the address of a global `test` picks.
    pub fn names_global(&self, test: &dyn Fn(DefId) -> bool) -> bool {
        match self {
            Self::Int(..) | Self::Float(_) | Self::Func(_) => false,
            Self::Global(def) => test(*def),
            Self::Aggregate(values) => values.iter().any(|value| value.names_global(test)),
            Self::Variant(_, payload) => payload
                .as_deref()
                .is_some_and(|value| value.names_global(test)),
        }
    }

    /// Whether this is or holds an address. Nothing compares one: an
    /// address is known only once the program is linked.
    pub fn has_address(&self) -> bool {
        match self {
            Self::Int(..) | Self::Float(_) => false,
            Self::Func(_) | Self::Global(_) => true,
            Self::Aggregate(values) => values.iter().any(Self::has_address),
            Self::Variant(_, payload) => payload.as_deref().is_some_and(Self::has_address),
        }
    }

    /// Whether this lists as many parts as `other`, a value of the same type,
    /// so that comparing the two says whether their bits are equal: an array
    /// that starts zeroed lists none of its elements.
    #[must_use]
    pub fn is_shaped_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Aggregate(left), Self::Aggregate(right)) => {
                left.len() == right.len()
                    && left.iter().zip(right).all(|(a, b)| a.is_shaped_like(b))
            }
            (Self::Variant(_, Some(left)), Self::Variant(_, Some(right))) => {
                left.is_shaped_like(right)
            }
            _ => true,
        }
    }
}
