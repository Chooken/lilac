//! `==` on a type with no `@eql` of its own: field by field when a part of
//! it has one, else by its bits (SPEC, "Equality").
//!
//! A `==` is checked here for which parts of the type have an `@eql`
//! ([`Checker::compares_parts`]); each one found is recorded in
//! `HirProgram::equality` and used, so its body is checked. Lowering writes
//! the comparison itself (`lilac-lower/src/equality.rs`), as it does a copy.

use std::collections::HashSet;

use lilac_error::{codes, Diagnostic};
use lilac_hir::{EqualityHook, HirCallee, HirExpr, HirExprKind, Layout};
use lilac_span::Span;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeKind, TypeRef};

use crate::sigs::EQL_HOOK;
use crate::Checker;

/// Whether `sig` is an `@eql` of two `ty` values.
fn compares(sig: &FuncSig, ty: TypeId) -> bool {
    sig.returns.len() == 1 && sig.params.len() == 2 && sig.params.iter().all(|param| param.id == ty)
}

impl Checker<'_> {
    /// `left == right`, two values of the type `left` has and no `@eql` of
    /// its own takes: part by part when a part has an `@eql`, else by bits.
    pub(crate) fn equality_of_parts(
        &mut self,
        left: HirExpr,
        right: HirExpr,
        span: Span,
        what: &str,
    ) -> HirExpr {
        let ty = left.ty;
        if ty.id != right.ty.id || !self.compares_parts(ty.deref(), span, &mut HashSet::new()) {
            return self.bit_equality(left, right, span, what);
        }
        HirExpr::new(
            Builtin::Bit8.value(),
            span,
            HirExprKind::PartsEq(Box::new(left), Box::new(right)),
        )
    }

    /// Whether `==` on two `ty` values compares their bits: neither it nor
    /// a part of it has an `@eql`. `None` when a type parameter decides.
    pub(crate) fn compares_bits(&self, ty: TypeRef) -> Option<bool> {
        if self.types.contains_param(ty.id) {
            return None;
        }
        Some(!self.has_eql(ty))
    }

    fn has_eql(&self, ty: TypeRef) -> bool {
        !ty.is_ref
            && (self
                .decls
                .hooks
                .get(EQL_HOOK)
                .is_some_and(|hooks| hooks.iter().any(|hook| compares(&hook.sig, ty.id)))
                || self.parts_of(ty).into_iter().any(|part| self.has_eql(part)))
    }

    /// The parts of a `ty`, which `==` compares one by one: an object's fields, an
    /// either's payloads, an array's elements. A `tagless either` does not
    /// say which payload it holds, so it has none.
    pub(crate) fn parts_of(&self, ty: TypeRef) -> Vec<TypeRef> {
        if ty.is_ref {
            return Vec::new();
        }
        if let TypeKind::Array { elem, .. } = self.types.kind(ty.id) {
            return vec![TypeRef::value(*elem)];
        }
        match self.out.layouts.get(&ty.id) {
            Some(Layout::Object { fields }) => fields.iter().map(|(_, ty)| *ty).collect(),
            Some(Layout::Enum { variants, .. }) => variants
                .iter()
                .filter_map(|(_, payload)| *payload)
                .collect(),
            Some(Layout::Union { .. }) | None => Vec::new(),
        }
    }

    /// Whether a part of `ty` has an `@eql`, directly or further in. Every
    /// one found is recorded and used at `span`.
    fn compares_parts(&mut self, ty: TypeRef, span: Span, seen: &mut HashSet<TypeId>) -> bool {
        let mut found = false;
        for part in self.parts_of(ty) {
            if part.is_ref {
                continue;
            }
            if !seen.insert(part.id) {
                // Looked at already: ask without reporting again.
                found |= self.has_eql(part);
            } else if self.use_equality(ty, part, span) {
                found = true;
            } else {
                found |= self.compares_parts(part, span, seen);
            }
        }
        found
    }

    /// Records and uses the `@eql` of `part`, a part of `whole`; false when
    /// it has none.
    fn use_equality(&mut self, whole: TypeRef, part: TypeRef, span: Span) -> bool {
        let found = self
            .decls
            .hooks
            .get(EQL_HOOK)
            .and_then(|hooks| hooks.iter().find(|hook| compares(&hook.sig, part.id)))
            .cloned();
        let Some(hook) = found else {
            return false;
        };
        self.use_hook(&hook.key, span);
        if hook.sig.params.iter().any(|param| !param.is_ref) && !self.is_copyable(part) {
            let (whole_name, name) = (self.show(whole), self.show(part));
            self.emit_involving(
                Diagnostic::error(
                    codes::E064,
                    format!("`==` on `{whole_name}` cannot compare the `{name}` in it"),
                )
                .label(span, true, "compares it part by part")
                .note(format!(
                    "the `@eql` of `{name}` takes its operands by value, which would move them out"
                ))
                .help(format!("take them as `readonly {name}` in that `@eql`")),
                &[whole.id],
            );
            return true;
        }
        let condition = self.equality_condition(hook.sig.returns[0], span);
        self.out.equality.insert(
            part.id,
            EqualityHook {
                key: hook.key,
                condition,
            },
        );
        true
    }

    /// The conversion that makes an `@eql`'s out a condition: none for a
    /// `@bit8`.
    fn equality_condition(&mut self, out: TypeRef, span: Span) -> Option<lilac_hir::FuncKey> {
        let bit8 = Builtin::Bit8.id();
        if out.id == bit8 {
            return None;
        }
        let converts = |sig: &FuncSig| {
            sig.params.len() == 1
                && sig.params[0].id == out.id
                && sig.returns.len() == 1
                && sig.returns[0] == TypeRef::value(bit8)
        };
        if let Some((HirCallee::Func(key), _)) = self.find_hook("@conversion", span, converts) {
            return Some(key);
        }
        let name = self.show(out);
        self.emit_involving(
            Diagnostic::error(
                codes::E010,
                format!("`==` condition must be `@bit8`, found {name}"),
            )
            .label(span, true, "compares a part whose `@eql` gives this")
            .help(format!(
                "define `@conversion: function (from: {name}) to: @bit8`"
            )),
            &[out.id],
        );
        None
    }
}
