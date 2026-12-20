//! The type a condition has as a value (`@condition: alias Bool`).
//!
//! `not`, `and`, `or`, `!=` and a built-in `==` make a `@bit8`. A library
//! names the type they have as values instead, a structure over one `@bit8`:
//! the result is then a literal of it ([`Checker::condition_value`]), and one
//! tested as a condition again is its `@bit8` ([`Checker::condition_bits`]),
//! so no conversion runs either way.

use lilac_error::{codes, Diagnostic};
use lilac_hir::{HirExpr, HirExprKind, Layout};
use lilac_ty::{Builtin, TypeId, TypeRef};

use crate::Checker;

impl Checker<'_> {
    /// Checks the program's `@condition`s: one (`E034`), of the right shape
    /// (`E022`).
    pub(crate) fn check_condition_type(&mut self) {
        let _ = self.condition_type();
        let [first, others @ ..] = self.res.condition_types.as_slice() else {
            return;
        };
        let first = self.res.def(*first).span;
        for other in others {
            self.diags.emit(
                Diagnostic::error(
                    codes::E034,
                    "`@condition` is defined more than once in the program",
                )
                .label(self.res.def(*other).span, true, "defined again here")
                .label(first, false, "first defined here")
                .note("a program has one type of condition; mount at most one runtime library"),
            );
        }
    }

    /// The type of a condition as a value; `None` when the program names
    /// none (a `@bit8` then), or names a wrong one (reported).
    pub(crate) fn condition_type(&mut self) -> Option<TypeId> {
        if self.decls.condition_known {
            return self.decls.condition;
        }
        // A selector is tested, never kept, and a mistake in the type is
        // reported by the whole check.
        if self.work.park_hooks && self.work.only.is_none() {
            return None;
        }
        // Whatever its own fields need finds none yet.
        self.decls.condition_known = true;
        let def = *self.res.condition_types.first()?;
        let span = self.res.def(def).span;
        let found = self.alias_type(def, span);
        if found.is_error() || self.ensure_type(found, span).is_err() {
            return None;
        }
        let bit8 = Builtin::Bit8.value();
        let over_bit8 = matches!(
            self.out.layouts.get(&found.id),
            Some(Layout::Object { fields }) if matches!(fields.as_slice(), [(_, ty)] if *ty == bit8)
        );
        let plain = self.type_parts(found.id).is_some_and(|(def, _)| {
            self.res.def(def).hooks().iter().all(|hook| {
                let name = self.res.def(*hook).name.as_str();
                !matches!(name, "@on_drop" | "@on_copy" | "@on_override")
            })
        });
        if !(over_bit8 && plain) {
            self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    "`@condition` names a structure whose one field is a `@bit8`",
                )
                .label(span, true, "not such a structure")
                .note("it has no `@on_drop`, `@on_copy` or `@on_override` either"),
            );
            return None;
        }
        self.decls.condition = Some(found.id);
        self.decls.condition
    }

    /// The condition `bits` (a `@bit8`) as a value where `expected`
    /// is wanted: of the type `@condition` names, or the `@bit8` itself
    /// where that, or a type only it may convert to, is wanted. The named
    /// type holds 0 or 1 (`raw and 0x4` is `true`, whose bits are 1).
    pub(crate) fn condition_value(&mut self, bits: HirExpr, expected: Option<TypeId>) -> HirExpr {
        if bits.ty != Builtin::Bit8.value() {
            return bits;
        }
        let Some(ty) = self.condition_type() else {
            return bits;
        };
        if expected.is_some_and(|expected| expected != ty) {
            return bits;
        }
        let span = bits.span;
        let bits = if is_truth(&bits, ty) {
            bits
        } else {
            let not = |value| {
                HirExpr::new(
                    Builtin::Bit8.value(),
                    span,
                    HirExprKind::Not(Box::new(value)),
                )
            };
            not(not(bits))
        };
        HirExpr::new(TypeRef::value(ty), span, HirExprKind::Struct(vec![bits]))
    }

    /// What [`Checker::condition_value`] wrapped, when `value` is that, else
    /// `value`.
    pub(crate) fn condition_bits(&mut self, mut value: HirExpr) -> HirExpr {
        if value.ty.is_ref || Some(value.ty.id) != self.condition_type() {
            return value;
        }
        match &mut value.kind {
            HirExprKind::Struct(fields) if fields.len() == 1 => fields.remove(0),
            _ => value,
        }
    }
}

/// Whether `bits` is certainly 0 or 1, given that the bits of a `condition`
/// are.
fn is_truth(bits: &HirExpr, condition: TypeId) -> bool {
    match &bits.kind {
        HirExprKind::Not(_) | HirExprKind::Eq(..) | HirExprKind::PartsEq(..) => true,
        HirExprKind::Int(value) => *value <= 1,
        HirExprKind::Logic { lhs, rhs, .. } => is_truth(lhs, condition) && is_truth(rhs, condition),
        // The conversion of one, as `a < b and c` tests `a < b`.
        HirExprKind::Call { args, .. } => {
            matches!(args.as_slice(), [arg] if arg.ty.id == condition)
        }
        _ => false,
    }
}
