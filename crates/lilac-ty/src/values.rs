//! Values as generic arguments: the `5` of `Array[Int, 5]`, and the length of
//! an array, which may be one.

use crate::{TypeId, TypeKind, TypeRef, Types};

/// A constant value that is part of a type. Two are equal when their bits are.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum ConstValue {
    /// An integer's bits.
    Int(u64),
    /// A float's exact pattern, of the width of its type.
    Float(u128),
    /// A text literal's bytes. Its type is `@byte_buffer`, or one made from
    /// that.
    Text(Vec<u8>),
    /// A structure's fields, in order.
    Aggregate(Vec<ConstValue>),
    /// An either's variant, by its index, and its payload.
    Variant(u32, Option<Box<ConstValue>>),
}

impl ConstValue {
    /// The bits of an integer: a bit type's, or a structure's holding exactly
    /// one (`Int`).
    #[must_use]
    pub fn integer(&self) -> Option<u64> {
        match self {
            Self::Int(bits) => Some(*bits),
            Self::Aggregate(fields) => match fields.as_slice() {
                [field] => field.integer(),
                _ => None,
            },
            Self::Float(_) | Self::Text(_) | Self::Variant(..) => None,
        }
    }
}

/// How many elements an array has.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Length {
    /// So many.
    Known(u64),
    /// What this generic parameter says. Only a template has such an array.
    Param(TypeId),
}

impl Length {
    /// The number, where no template gets to: once the program is checked.
    ///
    /// # Panics
    ///
    /// For the length of a template.
    #[must_use]
    pub fn settled(self) -> u64 {
        match self {
            Self::Known(len) => len,
            Self::Param(_) => panic!("the length of an array in a template"),
        }
    }

    /// The number, except in a template that cannot know it.
    #[must_use]
    pub fn known(self) -> Option<u64> {
        match self {
            Self::Known(len) => Some(len),
            Self::Param(_) => None,
        }
    }
}

impl Types {
    /// `len` with its generic parameter replaced by the one of `args`. A value
    /// that is no integer, which was reported where it is written, is 0.
    pub(crate) fn substitute_length(&mut self, len: Length, args: &[TypeRef]) -> Length {
        let Length::Param(param) = len else {
            return len;
        };
        let arg = self.substitute(TypeRef::value(param), args);
        match self.kind(arg.id) {
            TypeKind::Param { .. } => Length::Param(arg.id),
            TypeKind::Value { value, .. } => Length::Known(value.integer().unwrap_or(0)),
            _ => Length::Known(0),
        }
    }
}
