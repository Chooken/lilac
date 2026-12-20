//! Readonly references (`readonly T`, `docs/errors/E082.md`): a reference
//! only read through, which a parameter takes without `ref`.
//!
//! A readonly is a `ref` (`TypeRef::is_ref` is set too), so lowering,
//! layouts and the C ABI see a pointer; only typeck keeps it read. It is
//! written where a reference is declared ([`Checker::resolve_slot_syntax`]:
//! a parameter, an out, a local, a capture, a function type's slot, a
//! scoped structure's field), and nothing is readonly that is not written
//! so: a call's `ref` out is writable whatever it was given. What is
//! reached through one is readonly ([`is_readonly_place`]), so a `ref`
//! taken of such a place, or read from a `ref` field inside one, is a
//! readonly value (`TypeRef::is_readonly`). Writing through one, or giving
//! one to anything declared `ref`, is `E082`.

use lilac_ast::Type as AstType;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{HirExpr, HirExprKind};
use lilac_span::Span;
use lilac_ty::{TypeKind, TypeRef};

use crate::body::FnCx;
use crate::lent::{is_lent_place, kept};
use crate::Checker;

/// Whether `place` is reached through a readonly reference: it is read
/// through one, or is a field of a place that is. A readonly local itself
/// is not: rebinding it to another reference changes nothing it reaches.
/// So is a place in a fixed local.
pub(crate) fn is_readonly_place(place: &HirExpr) -> bool {
    is_in_fixed(place) || is_through_readonly(place)
}

/// Whether `place` is reached through a readonly reference.
pub(crate) fn is_through_readonly(place: &HirExpr) -> bool {
    match &place.kind {
        HirExprKind::Field { base, .. }
        | HirExprKind::Assumed {
            base: Some(base), ..
        } => is_through_readonly(base),
        HirExprKind::Deref(inner) => inner.ty.is_readonly || is_through_readonly(inner),
        _ => false,
    }
}

/// Whether `place` is a fixed local or a field inside one: part of its
/// value. What a `ref` it holds points at is not.
fn is_in_fixed(place: &HirExpr) -> bool {
    match &place.kind {
        HirExprKind::Field { base, .. }
        | HirExprKind::Assumed {
            base: Some(base), ..
        } => is_in_fixed(base),
        _ => place.fixed,
    }
}

/// Whether a `ref` of `value`, a value or a place, is readonly: it is one
/// already, or is reached through one.
pub(crate) fn is_readonly_value(value: &HirExpr) -> bool {
    value.ty.is_readonly || is_readonly_place(value)
}

/// The local at the bottom of `place`'s chain of fields and dereferences.
pub(crate) fn root_local(place: &HirExpr) -> Option<lilac_hir::LocalId> {
    match &place.kind {
        HirExprKind::Local(id) => Some(*id),
        HirExprKind::Field { base, .. }
        | HirExprKind::Deref(base)
        | HirExprKind::Move(base)
        | HirExprKind::RefOf(base)
        | HirExprKind::Assumed {
            base: Some(base), ..
        } => root_local(base),
        _ => None,
    }
}

impl Checker<'_> {
    /// The type syntax of a slot that declares a reference (a parameter,
    /// an out, a local, a capture, a function type's slot, a scoped
    /// structure's field): `readonly T` is allowed here.
    pub(crate) fn resolve_slot_syntax(&mut self, ty: &AstType) -> TypeRef {
        if !ty.is_readonly {
            return self.resolve_syntax(ty);
        }
        let resolved = self.resolve_shape(ty);
        if resolved.is_error() {
            return resolved;
        }
        if self.types.is_opaque_ref(resolved) {
            let shown = self.show(resolved.plain());
            self.diags.emit(
                Diagnostic::error(codes::E082, format!("`{shown}` cannot be readonly"))
                    .label(ty.span, true, "`readonly` takes a value type")
                    .help(format!(
                        "`{shown}` has nothing to read through it: write `{shown}`"
                    )),
            );
            return resolved.plain();
        }
        resolved.with_readonly(true)
    }

    /// `E082` for `readonly` written where no reference is declared, at
    /// `ty`: the type recovers as the `ref` it also is.
    pub(crate) fn readonly_misplaced(&mut self, ty: &AstType) {
        let keyword = Span::new(ty.span.lo.0, ty.span.lo.0 + 8, ty.span.file);
        self.diags.emit(
            Diagnostic::error(codes::E082, "`readonly` cannot be written here")
                .label(keyword, true, "this holds a plain `ref`")
                .help(
                    "a readonly reference is declared by a parameter, an out, a local, a \
                     capture or a scoped structure's field: write `ref` here",
                ),
        );
    }

    /// Fits `value` into a declared slot that keeps it past the statement
    /// (a local, an out, a capture, a field): [`Checker::coerce`], but a
    /// `readonly` slot is bound as a `ref` one is, to a reference of its
    /// type (`ref x`, or one a call hands back), writable or not. Only a
    /// parameter borrows what it is given unasked
    /// ([`Checker::readonly_arg`]).
    pub(crate) fn hold(
        &mut self,
        value: HirExpr,
        want: TypeRef,
        want_span: Span,
        slot: Slot,
    ) -> HirExpr {
        if value.ty.is_error() || want.is_error() {
            return self.coerce(value, want, want_span);
        }
        // An out hands a lent reference back to the caller, which keeps
        // what it gave borrowed (`places.rs`); anything else would keep it.
        let want = if kept(&value, want) && !self.types.is_opaque_ref(want) {
            if !matches!(slot, Slot::Out) {
                self.lent_kept(None, &value, want_span, slot.kept_in());
                return HirExpr::poison(value.span);
            }
            want.with_lent(true)
        } else {
            want
        };
        if !want.is_ref || self.types.is_opaque_ref(want) || value.ty.is_ref {
            return self.coerce(value, want, want_span);
        }
        let span = value.span;
        if value.ty.id != want.id {
            self.mismatch(want, value.ty, want_span, span);
            return HirExpr::poison(span);
        }
        // A `ref` slot holds a reference, so there is nowhere yet to
        // write a value: it is set with `ref` of a place.
        let shown = self.show(want);
        let found = self.show(value.ty);
        let kind = if want.is_readonly { "readonly" } else { "ref" };
        let mut diagnostic = Diagnostic::error(
            codes::E010,
            format!("a `{kind}` {} is set with `ref`", slot.noun()),
        )
        .label(want_span, false, format!("this holds a `{shown}`"))
        .label(
            span,
            true,
            format!("this is a `{found}`, not a reference to one"),
        );
        diagnostic = if value.is_place() {
            diagnostic.fix(
                Span::new(span.lo.0, span.lo.0, span.file),
                "ref ",
                "write `ref` to point it here",
            )
        } else {
            diagnostic.help("only a place has an address: put the value in a variable first")
        };
        self.emit_mismatch(diagnostic, want, value.ty);
        HirExpr::poison(span)
    }

    /// `value` passed to the readonly slot `want`: a reference of its type
    /// passes as it is (keeping whether it is readonly, and lent); anything
    /// else is converted to the value type and borrowed: a place where it
    /// is, any other value as a statement temporary.
    pub(crate) fn readonly_arg(
        &mut self,
        value: HirExpr,
        want: TypeRef,
        want_span: Span,
    ) -> HirExpr {
        if value.ty.is_error() {
            return value;
        }
        if value.ty.is_ref && value.ty.id == want.id {
            return value;
        }
        let value = self.coerce(value, TypeRef::value(want.id), want_span);
        if value.ty.is_error() {
            return value;
        }
        borrow(value)
    }

    /// Whether the function type `found` is the `stated` one but for
    /// parameters it reads (`readonly T` where `ref T` is stated), which
    /// take whatever the stated ones take, and writable outs where
    /// readonly ones are stated (`ref T` for `readonly T`).
    pub(crate) fn function_fits(&self, found: TypeRef, stated: TypeRef) -> bool {
        if found.is_ref != stated.is_ref {
            return false;
        }
        match (self.types.kind(found.id), self.types.kind(stated.id)) {
            (
                TypeKind::Func {
                    params,
                    returns,
                    failures,
                    c_abi,
                },
                TypeKind::Func {
                    params: stated_params,
                    returns: stated_returns,
                    failures: stated_failures,
                    c_abi: stated_c_abi,
                },
            ) => {
                slots_fit(params, stated_params)
                    && outs_fit(returns, stated_returns)
                    && match (failures, stated_failures) {
                        (Some(found), Some(stated)) => outs_fit(found, stated),
                        (None, None) => true,
                        _ => false,
                    }
                    && c_abi == stated_c_abi
            }
            _ => false,
        }
    }

    /// `E082` for the readonly `value` passed to the `ref` or `lent`
    /// parameter `param` (`want_span`), which may change it.
    pub(crate) fn readonly_as_ref(
        &mut self,
        fcx: &FnCx,
        value: &HirExpr,
        param: TypeRef,
        want_span: Span,
    ) -> ErrorGuaranteed {
        let kind = if param.is_lent { "lent" } else { "ref" };
        let diagnostic = Diagnostic::error(
            codes::E082,
            format!("a readonly value cannot be passed as `{kind}`"),
        )
        .label(value.span, true, "this is readonly")
        .label(
            want_span,
            false,
            format!("a `{kind}` may change what it is given"),
        );
        let diagnostic = self
            .readonly_origin(Some(fcx), value, diagnostic)
            .help("if the function called only reads it, declare its parameter `readonly`");
        self.diags.emit(diagnostic)
    }

    /// `E082` for the readonly `value` given to a slot declared `ref` at
    /// `want_span` (a local, an out, a field, a capture, a cast): only a
    /// `readonly` one holds it.
    pub(crate) fn readonly_into_ref(
        &mut self,
        value: &HirExpr,
        want_span: Span,
    ) -> ErrorGuaranteed {
        let shown = self.show(TypeRef::readonly(value.ty.id));
        self.diags.emit(
            Diagnostic::error(codes::E082, "a readonly reference cannot become a `ref`")
                .label(value.span, true, "this is readonly")
                .label(
                    want_span,
                    false,
                    "a `ref`, which may change what it points to",
                )
                .help(format!("to hold it, declare `{shown}`")),
        )
    }

    /// `E082` for the capture `capture`, declared `declared` (a `ref`),
    /// of what the readonly `scrutinee` holds.
    pub(crate) fn readonly_capture(
        &mut self,
        fcx: &FnCx,
        capture: &lilac_ast::Param,
        scrutinee: &HirExpr,
        declared: TypeRef,
    ) -> ErrorGuaranteed {
        let shown = self.show(TypeRef::readonly(declared.id));
        let diagnostic = Diagnostic::error(
            codes::E082,
            "a `ref` capture cannot point into a readonly value",
        )
        .label(
            capture.ty.span,
            true,
            "a `ref`, which may change what it points to",
        )
        .label(scrutinee.span, false, "readonly");
        let diagnostic = self
            .readonly_origin(Some(fcx), scrutinee, diagnostic)
            .help(format!("to read it, write `-> {}: {shown}`", capture.name));
        self.diags.emit(diagnostic)
    }

    /// `E082` for the bare-`self` method `method` of `owner` called on the
    /// readonly `receiver`.
    pub(crate) fn readonly_receiver(
        &mut self,
        fcx: &FnCx,
        receiver: &HirExpr,
        method: &str,
        owner: &str,
        member_span: Span,
    ) -> ErrorGuaranteed {
        let diagnostic = Diagnostic::error(
            codes::E082,
            format!("`{method}` may change its receiver, which is readonly here"),
        )
        .label(member_span, true, "takes `self`, a `ref`")
        .label(receiver.span, false, "readonly");
        let diagnostic = self
            .readonly_origin(Some(fcx), receiver, diagnostic)
            .help(format!(
                "if `{method}` only reads it, declare `self: readonly {owner}`"
            ));
        self.diags.emit(diagnostic)
    }

    /// `E082` for the readonly `operand` given to `hook` at `span`, which
    /// takes it as `ref`; `noun` names what the operand is to the hook
    /// (an operator's "operand", a format hole's "value").
    pub(crate) fn readonly_operand(
        &mut self,
        operand: &HirExpr,
        hook: &str,
        noun: &str,
        span: Span,
    ) -> ErrorGuaranteed {
        let diagnostic = Diagnostic::error(
            codes::E082,
            format!("`{hook}` takes this {noun} as `ref`, which may change it"),
        )
        .label(operand.span, true, "this is readonly");
        let diagnostic = if span == operand.span {
            diagnostic
        } else {
            diagnostic.label(span, false, format!("calls `{hook}`"))
        };
        self.diags.emit(diagnostic.help(format!(
            "if `{hook}` only reads it, declare its {noun} `readonly`"
        )))
    }

    /// `E082` for an assignment to `place`, reached through a readonly
    /// reference.
    pub(crate) fn readonly_assign(&mut self, fcx: &FnCx, place: &HirExpr) -> ErrorGuaranteed {
        let (message, label) = if is_through_readonly(place) {
            (
                "cannot change a readonly value",
                "reached through a readonly reference",
            )
        } else {
            (
                "cannot change a fixed value",
                "set once, by its declaration",
            )
        };
        let diagnostic = Diagnostic::error(codes::E082, message).label(place.span, true, label);
        let diagnostic = self.readonly_origin(Some(fcx), place, diagnostic);
        self.diags.emit(diagnostic)
    }

    /// `E082` for the intrinsic `name`, which writes through its readonly
    /// `pointer`.
    pub(crate) fn readonly_write(
        &mut self,
        fcx: &FnCx,
        pointer: &HirExpr,
        name: &str,
    ) -> ErrorGuaranteed {
        let diagnostic = Diagnostic::error(
            codes::E082,
            format!("`{name}` changes what its `ref` points to, which is readonly here"),
        )
        .label(pointer.span, true, "this is readonly");
        let diagnostic = self.readonly_origin(Some(fcx), pointer, diagnostic);
        self.diags.emit(diagnostic)
    }

    /// Names the readonly parameter or local `value` is reached through,
    /// when one is.
    fn readonly_origin(
        &self,
        fcx: Option<&FnCx>,
        value: &HirExpr,
        diagnostic: Diagnostic,
    ) -> Diagnostic {
        let Some((fcx, local)) = fcx.zip(root_local(value)) else {
            return diagnostic;
        };
        let local_info = &fcx.locals[local.0 as usize];
        if fcx.fixed.contains(&local) {
            let name = &local_info.name;
            return diagnostic
                .label(
                    fcx.decl_span(local),
                    false,
                    format!("`{name}` is fixed: `=>` sets it once"),
                )
                .help(format!("to change it, declare `{name}` with `=`"));
        }
        if !local_info.ty.is_readonly || local_info.name.is_empty() {
            return diagnostic;
        }
        let name = &local_info.name;
        if !fcx.params.contains(&local) {
            let text = format!("`{name}` holds a readonly reference");
            return diagnostic.label(fcx.decl_span(local), false, text);
        }
        let change = if name == "self" {
            "to change it, take a bare `self`".to_string()
        } else {
            let ty = self.show(local_info.ty.plain());
            format!("to change it, declare `{name}: {ty}`")
        };
        diagnostic
            .label(
                fcx.decl_span(local),
                false,
                format!("`{name}` is declared `readonly` here"),
            )
            .help(change)
    }
}

/// What [`Checker::hold`] sets, for its message.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    /// A local, a capture or a rebound variable.
    Variable,
    /// A structure literal's field.
    Field,
    /// A function's out (a `=>` body).
    Out,
}

impl Slot {
    /// What [`Checker::lent_kept`] says a lent reference is kept in.
    fn kept_in(self) -> &'static str {
        match self {
            Self::Variable | Self::Out => "this variable",
            Self::Field => "a field",
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Variable => "variable",
            Self::Field => "field",
            Self::Out => "out",
        }
    }
}

/// A `ref` of `value` for a readonly slot: the place itself, or a
/// statement temporary of any other value. A place read through a
/// reference (a `ref` variable named, `*r`) is the reference it holds.
/// It is readonly when the place is reached through a readonly reference,
/// and lent when through a lent one.
pub(crate) fn borrow(value: HirExpr) -> HirExpr {
    let readonly = is_readonly_place(&value);
    let lent = is_lent_place(&value);
    if let HirExprKind::Deref(inner) = value.kind {
        return HirExpr::new(
            inner.ty.with_readonly(readonly).with_lent(lent),
            value.span,
            inner.kind,
        );
    }
    HirExpr::new(
        TypeRef::reference_of(value.ty.id, readonly).with_lent(lent),
        value.span,
        HirExprKind::RefOf(Box::new(value)),
    )
}

/// Whether a function's outs `found` are the `stated` ones, a `ref T`
/// standing for a stated `readonly T`: what it hands back may also be
/// only read.
pub(crate) fn outs_fit(found: &[TypeRef], stated: &[TypeRef]) -> bool {
    found.len() == stated.len()
        && found.iter().zip(stated).all(|(found, stated)| {
            found == stated
                || (stated.is_readonly
                    && found.is_ref
                    && !found.is_readonly
                    && found.id == stated.id)
        })
}

/// Whether a function's parameters `found` are the `stated` ones, a
/// `readonly T` or `lent T` standing for a stated `ref T`, or a
/// `readonly T` for a stated `lent T`: it takes whatever the stated one
/// does and keeps no more, so a use checked against the stated slot is a
/// valid call.
pub(crate) fn slots_fit(found: &[TypeRef], stated: &[TypeRef]) -> bool {
    found.len() == stated.len()
        && found.iter().zip(stated).all(|(found, stated)| {
            found == stated
                || (found.id == stated.id
                    && stated.is_ref
                    && !stated.is_readonly
                    && (found.is_readonly || (found.is_lent && !stated.is_lent)))
        })
}
