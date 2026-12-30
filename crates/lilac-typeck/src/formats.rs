//! F-strings: the type `@format_args(W)`, the `@format` hook each hole is
//! formatted through, the slot rules that make a string literal or one
//! value a format, the three consumer intrinsics, and where a format may
//! live (`E072`).
//!
//! An f-string is data: static pieces, and one borrowed `ref T` per hole
//! with the `@format(ref T, ref W)` hook that formats it. Its `W` comes from
//! where it goes (`fstring_writer`), as a number literal's width does.

use lilac_ast::{Expr, FStrPart, Type as AstType};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{Intrinsic, Slot};
use lilac_hir::{
    HirArm, HirBlock, HirCallee, HirExpr, HirExprKind, HirFormat, HirHole, HirOld, HirStmt, Layout,
    LocalId, SemanticKind,
};
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::{local_expr, FnCx};
use crate::calls::Called;
use crate::copying::CopyRules;
use crate::readonly::{self, borrow};
use crate::{Checker, Requirement};

/// Why a format may not be somewhere (`E072`).
const LIVES_IN_LOCALS: &str =
    "a format borrows its holes, so only locals, parameters and scoped structures hold one";

/// Why a scoped structure may not be somewhere (`E072`).
const SCOPED_LIVES_IN_LOCALS: &str =
    "a scoped structure borrows what it views, so only locals and parameters hold one";

/// What to do about a scoped value where a generic would keep it.
pub(crate) const SCOPED_HELP: &str =
    "store what it borrows instead, and make the value where it is used";

/// Why a generic cannot keep a scoped value of type `shown`, at the use
/// that asks it to.
pub(crate) fn scoped_label(shown: &str) -> String {
    format!("`{shown}` borrows, so only locals and parameters hold one")
}

impl Checker<'_> {
    /// Resolves `@format_args(W)` syntax: `W` by value.
    pub(crate) fn resolve_format_args(&mut self, ty: &AstType, writer: &AstType) -> TypeRef {
        if !ty.name_span.is_dummy() {
            self.record_semantic(ty.name_span, SemanticKind::BuiltinType);
        }
        let resolved = self.resolve_syntax(writer);
        if resolved.is_error() {
            return TypeRef::ERROR;
        }
        if resolved.is_ref {
            self.diags.emit(
                Diagnostic::error(
                    codes::E087,
                    "the writer of `@format_args` cannot be a `ref`",
                )
                .label(writer.span, true, "a reference type")
                .help("name the type itself: every formatter takes a `ref` to it"),
            );
            return TypeRef::ERROR;
        }
        TypeRef {
            id: self.types.intern_format_args(resolved.id),
            is_ref: ty.is_ref,
            is_readonly: false,
        }
    }

    /// `W` when `id` is `@format_args(W)`.
    pub(crate) fn format_writer(&self, id: TypeId) -> Option<TypeId> {
        match self.types.kind(id) {
            TypeKind::FormatArgs { writer } => Some(*writer),
            _ => None,
        }
    }

    /// `$"..."`: the pieces, and each hole checked, borrowed, and paired
    /// with its `@format` for the `W` the destination gives.
    pub(crate) fn check_fstring(
        &mut self,
        fcx: &mut FnCx,
        parts: &[FStrPart],
        span: Span,
        expected: Option<TypeId>,
    ) -> HirExpr {
        let (pieces, hole_exprs) = split_parts(parts);
        let writer = self.fstring_writer(expected, span);
        let mut holes = Vec::with_capacity(hole_exprs.len());
        let mut failed = writer.is_err();
        for (expr, hole_span) in hole_exprs {
            // A nested f-string formats into the same `W`; with no `W`, it
            // is checked against the error type, which reports nothing.
            let nested = matches!(expr, Expr::FString { .. }).then(|| match writer {
                Ok(writer) => self.types.intern_format_args(writer),
                Err(_) => TypeId::ERROR,
            });
            let value = self.check_expr(fcx, expr, nested);
            let Ok(writer) = writer else {
                continue;
            };
            match self.hole(value, writer, expr.span()) {
                Some(hole) => {
                    self.record_hole(hole_span, &hole);
                    holes.push(hole);
                }
                None => failed = true,
            }
        }
        match writer {
            Ok(writer) if !failed => self.format_value(writer, pieces, holes, span),
            _ => HirExpr::poison(span),
        }
    }

    /// The `@format_args(writer)` value of `pieces` and `holes`.
    fn format_value(
        &mut self,
        writer: TypeId,
        pieces: Vec<Vec<u8>>,
        holes: Vec<HirHole>,
        span: Span,
    ) -> HirExpr {
        HirExpr::new(
            TypeRef::value(self.types.intern_format_args(writer)),
            span,
            HirExprKind::Format(HirFormat {
                writer,
                pieces,
                holes,
            }),
        )
    }

    /// The `W` an f-string takes from its destination: an expected
    /// `@format_args(W)`, else the one `@format_args(W)` with a
    /// `@conversion` to the expected type. Nothing expected, or two
    /// candidates, is `E073`; none is `E043`.
    fn fstring_writer(
        &mut self,
        expected: Option<TypeId>,
        span: Span,
    ) -> Result<TypeId, ErrorGuaranteed> {
        let Some(expected) = expected else {
            return Err(self.diags.emit(
                Diagnostic::error(codes::E073, "an f-string needs a type here")
                    .label(span, true, "nothing says what this formats into")
                    .help(
                        "use it where an `@format_args(W)` (or a type that converts from \
                         one) is expected, or give it one with `as`",
                    ),
            ));
        };
        if expected == TypeId::ERROR {
            // The expected type's own error covers it.
            return Err(self.diags.already_reported());
        }
        if let Some(writer) = self.format_writer(expected) {
            return Ok(writer);
        }
        let shown = self.show_id(expected);
        let writers: Vec<TypeId> = self
            .conversion_pairs()
            .into_iter()
            .filter(|(_, to)| *to == expected)
            .filter_map(|(from, _)| self.format_writer(from))
            .collect();
        match writers.as_slice() {
            [writer] => Ok(*writer),
            [] => {
                let diagnostic = Diagnostic::error(
                    codes::E043,
                    format!("no conversion from an f-string to {shown}"),
                )
                .label(span, true, format!("expected `{shown}` here"))
                .help(format!(
                    "an f-string is an `@format_args(W)`; `{shown}` needs a `@conversion` from one"
                ));
                Err(self.emit_involving(diagnostic, &[expected]))
            }
            _ => {
                let names: Vec<String> = writers
                    .iter()
                    .map(|writer| {
                        let format = self.types.intern_format_args(*writer);
                        format!("`{}`", self.show_id(format))
                    })
                    .collect();
                let diagnostic = Diagnostic::error(
                    codes::E073,
                    format!("this f-string could convert to `{shown}` from more than one format"),
                )
                .label(span, true, "which formatter type is meant is not known")
                .note(format!("`{shown}` converts from {}", names.join(" and ")))
                .help("pick one with `as`");
                Err(self.emit_involving(diagnostic, &[expected]))
            }
        }
    }

    /// One hole of a format into `writer`: `value` borrowed (a `ref T` hole
    /// is formatted as `T`) with its `@format(readonly T, ref W)` (or
    /// `ref T`), else `E071`. A readonly value needs the readonly one
    /// (`E082`).
    pub(crate) fn hole(&mut self, value: HirExpr, writer: TypeId, span: Span) -> Option<HirHole> {
        if value.ty.is_error() {
            return None;
        }
        let target = value.ty.id;
        let out = TypeRef::reference(writer);
        let hook = self.find_hook("@format", target, span, |sig| {
            sig.returns.is_empty()
                && sig.params.len() == 2
                && sig.params[0].is_ref
                && sig.params[0].id == target
                && sig.params[1] == out
        });
        let Some((format, sig)) = hook else {
            let (shown, into) = (self.show_id(target), self.show_id(writer));
            let diagnostic = Diagnostic::error(
                codes::E071,
                format!("`{shown}` cannot be formatted into `{into}`"),
            )
            .label(span, true, format!("no `@format` for `{shown}`"));
            let conditional = self.type_parts(target).and_then(|(def, _)| {
                let hooks = self.res.def(def).hooks().iter();
                let mut hooks = hooks.map(|hook| self.res.def(*hook));
                hooks.find(|hook| hook.name == "@format" && hook.condition.is_some())
            });
            let diagnostic = if let Some(hook) = conditional {
                diagnostic
                    .label(hook.span, false, "it has this one only for some types")
                    .help("give the type it holds a `@format`")
            } else if self.is_declared_type(target) {
                diagnostic.help(format!(
                    "add `@format: function (self: readonly {shown}, out: ref {into}) nothing` \
                     to `{shown}`"
                ))
            } else {
                diagnostic.help(format!(
                    "define one: `@format: function (value: readonly {shown}, out: ref {into}) \
                     nothing`"
                ))
            };
            self.emit_requirement(diagnostic, Requirement::Format, &[target, writer]);
            return None;
        };
        let value = if value.ty.is_ref {
            value
        } else {
            borrow(value)
        };
        if value.ty.is_readonly && !sig.params[0].is_readonly {
            self.readonly_operand(&value, "@format", "value", span);
            return None;
        }
        Some(HirHole { value, format })
    }

    /// Whether `ty` is an object or enum declared in source, which can take
    /// a member `@format`.
    fn is_declared_type(&self, ty: TypeId) -> bool {
        let def = match self.types.kind(ty) {
            TypeKind::Object(def) => *def,
            TypeKind::Instance { base, .. } => *base,
            _ => return false,
        };
        !self.res.def(def).span.is_dummy()
    }

    /// A value in an `@format_args(writer)` slot that is not one already:
    /// a string literal is a format with no holes, and any other value the
    /// one-hole format `$"{value}"`.
    pub(crate) fn format_slot(&mut self, expr: HirExpr, writer: TypeId) -> HirExpr {
        let span = expr.span;
        if let (HirExprKind::Str(bytes), false) = (&expr.kind, expr.ty.is_ref) {
            return self.format_value(writer, vec![bytes.clone()], Vec::new(), span);
        }
        match self.hole(expr, writer, span) {
            Some(hole) => self.format_value(writer, vec![Vec::new(), Vec::new()], vec![hole], span),
            None => HirExpr::poison(span),
        }
    }

    /// `@format_args_holes(args)`, `@format_args_piece(args, index)` and
    /// `@format_args_hole(args, index, out)`: `args` any format (or a `ref`
    /// to one), `out` a `ref W` for its own `W`.
    pub(crate) fn check_format_consumer(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let (want, outs) = match intrinsic {
            Intrinsic::FormatArgsHoles => (1, vec![Builtin::BitNative.value()]),
            Intrinsic::FormatArgsPiece => (2, vec![Builtin::ByteBuffer.value()]),
            _ => (3, Vec::new()),
        };
        let arity = self.intrinsic_arity(name, want, args.len(), span);
        self.callee(fcx, args, arity)?;
        let format = self.check_expr(fcx, &args[0], None);
        if format.ty.is_error() {
            // The format reported it.
            return Err(self.callee_failed(fcx, &args[1..], self.diags.already_reported()));
        }
        let format = self.auto_deref(format);
        let Some(writer) = self.format_writer(format.ty.id) else {
            let found = self.show(format.ty);
            let diagnostic = Diagnostic::error(
                codes::E010,
                format!("mismatched types: expected an `@format_args(W)`, found `{found}`"),
            )
            .label(args[0].span(), true, "not a format");
            let error = self.emit_requirement(
                diagnostic,
                Requirement::Mismatch {
                    expected_ref: false,
                },
                &[format.ty.id],
            );
            return Err(self.callee_failed(fcx, &args[1..], error));
        };
        let mut checked = vec![format];
        if want >= 2 {
            let index = self.intrinsic_arg(
                fcx,
                &args[1],
                Slot::Builtin(Builtin::BitNative),
                false,
                span,
            );
            let Some(index) = index else {
                // `intrinsic_arg` reported it.
                return Err(self.callee_failed(fcx, &args[2..], self.diags.already_reported()));
            };
            checked.push(index);
        }
        if want == 3 {
            let out = self.check_expr(fcx, &args[2], Some(writer));
            if out.ty.is_error() {
                // The writer reported it.
                return Err(self.diags.already_reported());
            }
            if !(out.ty.is_ref && out.ty.id == writer) {
                let (into, found) = (self.show_id(writer), self.show(out.ty));
                let mut diagnostic = Diagnostic::error(
                    codes::E010,
                    format!("mismatched types: expected `ref {into}`, found `{found}`"),
                )
                .label(
                    args[2].span(),
                    true,
                    format!("the format writes into `{into}`"),
                );
                if !out.ty.is_ref && out.ty.id == writer && out.is_place() {
                    let help = "write `ref` to pass a reference to it";
                    diagnostic = readonly::write_ref(diagnostic, &out, false, help);
                }
                return Err(self.emit_requirement(
                    diagnostic,
                    Requirement::Mismatch { expected_ref: true },
                    &[out.ty.id, writer],
                ));
            }
            checked.push(out);
        }
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(intrinsic),
            args: checked,
            outs,
        })
    }

    /// The definition of the scoped structure `id` is (plain or an
    /// instance), if it is one.
    pub(crate) fn scoped_structure(&self, id: TypeId) -> Option<DefId> {
        let def = match self.types.kind(id) {
            TypeKind::Object(def) => *def,
            TypeKind::Instance { base, .. } => *base,
            _ => return None,
        };
        self.res.def(def).is_scoped().then_some(def)
    }

    /// Whether a by-value `id` borrows, so only locals and parameters may
    /// hold it: a format, or a scoped structure.
    pub(crate) fn is_scoped(&self, id: TypeId) -> bool {
        self.format_writer(id).is_some() || self.scoped_structure(id).is_some()
    }

    /// `E072` when a by-value `ty` is a format: `what` names where it would
    /// be ("an out"). Through the requirement path, so a generic instance
    /// that puts a format there fails as `E042`.
    pub(crate) fn format_place(
        &mut self,
        ty: TypeRef,
        span: Span,
        what: &str,
    ) -> Result<(), ErrorGuaranteed> {
        if ty.is_ref || self.format_writer(ty.id).is_none() {
            return Ok(());
        }
        let shown = self.show_id(ty.id);
        let diagnostic = Diagnostic::error(codes::E072, format!("a format cannot be {what}"))
            .label(span, true, format!("`{shown}` here"))
            .note(LIVES_IN_LOCALS)
            .help("to keep the text, format it into a value that owns it, such as a `String`, or hold it in a `scoped structure`");
        Err(self.emit_requirement(diagnostic, Requirement::ScopedPlace { ty: ty.id }, &[ty.id]))
    }

    /// `E072` when a by-value `ty` is a format or a scoped structure:
    /// `what` names where it would be ("a field").
    pub(crate) fn scoped_place(
        &mut self,
        ty: TypeRef,
        span: Span,
        what: &str,
    ) -> Result<(), ErrorGuaranteed> {
        self.format_place(ty, span, what)?;
        if ty.is_ref || self.scoped_structure(ty.id).is_none() {
            return Ok(());
        }
        let shown = self.show_id(ty.id);
        let diagnostic = Diagnostic::error(codes::E072, format!("a scoped value cannot be {what}"))
            .label(span, true, format!("`{shown}` here"))
            .note(SCOPED_LIVES_IN_LOCALS)
            .help("keep what it views instead, or make the holder a `scoped structure`");
        Err(self.emit_requirement(diagnostic, Requirement::ScopedPlace { ty: ty.id }, &[ty.id]))
    }

    /// `E072` for each field or enum payload of `layout` (the layout of
    /// `def`) that is a format or a scoped structure, in anything but a
    /// scoped structure's field; `spans[i]` is where slot `i` is declared.
    /// One that `args`, the type's generic arguments, put there is reported
    /// at `used`, which names the type with them.
    pub(crate) fn no_scoped_slots(
        &mut self,
        def: DefId,
        args: &[TypeRef],
        layout: &Layout,
        spans: &[Span],
        used: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let (what, holder_scoped) = match layout {
            Layout::Object { .. } => ("a field", self.res.def(def).is_scoped()),
            Layout::Enum { .. } | Layout::Union { .. } => ("an either payload", false),
        };
        if holder_scoped {
            return Ok(());
        }
        let mut result = Ok(());
        for (index, (_, ty)) in layout.slots().into_iter().enumerate() {
            let span = spans.get(index).copied().unwrap_or_else(Span::dummy);
            if !ty.is_ref && self.is_scoped(ty.id) && args.contains(&ty) {
                let shown = self.show_id(ty.id);
                let holder = &self.res.def(def).name;
                let diagnostic = Diagnostic::error(
                    codes::E072,
                    format!("`{holder}` cannot hold `{shown}`, a scoped value"),
                )
                .label(used, true, scoped_label(&shown))
                .label(span, false, format!("it would be {what} here"))
                .help(SCOPED_HELP);
                result = Err(self.emit_requirement(
                    diagnostic,
                    Requirement::ScopedPlace { ty: ty.id },
                    &[ty.id],
                ));
                continue;
            }
            if let Err(error) = self.scoped_place(ty, span, what) {
                result = Err(error);
            }
        }
        result
    }

    /// `E072` for a format or scoped value stored where it may outlive
    /// what it borrows: through a `ref` (`store_through_ref`), or, for a
    /// format with a temporary hole, into a local that outlives the
    /// statement.
    pub(crate) fn scoped_store(
        &mut self,
        value: &HirExpr,
        store_through_ref: bool,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if value.ty.is_error() {
            return Ok(());
        }
        if value.ty.is_ref {
            return self.lasting_reference(value, span);
        }
        if !self.is_scoped(value.ty.id) {
            return Ok(());
        }
        let is_format = self.format_writer(value.ty.id).is_some();
        if store_through_ref {
            let (message, note) = if is_format {
                ("a format cannot be stored through a `ref`", LIVES_IN_LOCALS)
            } else {
                (
                    "a scoped value cannot be stored through a `ref`",
                    SCOPED_LIVES_IN_LOCALS,
                )
            };
            let diagnostic = Diagnostic::error(codes::E072, message)
                .label(span, true, "the target may outlive this call")
                .note(note);
            return Err(self.emit_requirement(
                diagnostic,
                Requirement::ScopedPlace { ty: value.ty.id },
                &[value.ty.id],
            ));
        }
        if self.has_temporary_hole(value) {
            let (message, help) = if is_format {
                (
                    "this format borrows a temporary that ends with the statement",
                    "declare a new local for it: `name: Format = $\"...\"`",
                )
            } else {
                (
                    "this value borrows a temporary that ends with the statement",
                    "declare a new local with it, which keeps the temporary, or give the temporary a name first",
                )
            };
            let diagnostic = Diagnostic::error(codes::E072, message)
                .label(span, true, "the target outlives the statement")
                .help(help);
            return Err(self.emit_involving(diagnostic, &[value.ty.id]));
        }
        Ok(())
    }

    /// `E072` for a reference into a temporary that something outliving the
    /// statement is set to.
    pub(crate) fn lasting_reference(
        &mut self,
        value: &HirExpr,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let Some(owner) = self.temporary_owner(value) else {
            return Ok(());
        };
        let (ty, at) = (owner.ty, owner.span);
        let shown = self.show_id(ty.id);
        let diagnostic = Diagnostic::error(
            codes::E072,
            "this reference points into a temporary that ends with the statement",
        )
        .label(span, true, "what is set here outlives the statement")
        .label(at, false, format!("this `{shown}` drops at its end"))
        .help(format!("give the `{shown}` a name first, so that it lasts"));
        Err(self.emit_involving(diagnostic, &[ty.id]))
    }

    /// The temporary that the reference `value` points into, if any. One that
    /// is a handle ([`Self::is_handle`]) points at what something else owns,
    /// and what a method hands back is its receiver's.
    fn temporary_owner<'e>(&self, value: &'e HirExpr) -> Option<&'e HirExpr> {
        match &value.kind {
            HirExprKind::RefOf(place) => self.temporary_around(place),
            HirExprKind::Retype(inner) | HirExprKind::Bind { body: inner, .. } => {
                self.temporary_owner(inner)
            }
            HirExprKind::If { then, els, .. } => {
                self.temporary_owner(then).or(self.temporary_owner(els))
            }
            HirExprKind::Match { arms, els, .. } => arms
                .iter()
                .find_map(|arm| self.temporary_owner(&arm.value))
                .or(self.temporary_owner(els)),
            HirExprKind::Call { callee, args, .. } => {
                let from = match callee {
                    HirCallee::Func(key) if self.hands_back_self(key.def) => 1,
                    _ => args.len(),
                };
                args.iter()
                    .take(from)
                    .filter(|arg| arg.ty.is_ref)
                    .find_map(|arg| self.temporary_owner(arg))
            }
            _ => None,
        }
    }

    /// The temporary that `place` is, or lies inside
    /// ([`Self::temporary_owner`]).
    fn temporary_around<'e>(&self, place: &'e HirExpr) -> Option<&'e HirExpr> {
        match &place.kind {
            HirExprKind::Local(_) | HirExprKind::Global(_) => None,
            HirExprKind::Field { base, .. }
            | HirExprKind::Assumed {
                base: Some(base), ..
            } => self.temporary_around(base),
            HirExprKind::Deref(reference) => self.temporary_owner(reference),
            _ if self.is_handle(place.ty.id) || self.is_mere_view(place.ty) => None,
            _ => Some(place),
        }
    }

    /// The initializer of a local, when it is a format: each hole that
    /// borrows a temporary is evaluated, in order, into a hidden local
    /// declared before it, so the temporary lives as long as the local
    /// (and drops with the block, after it). Holes of a nested format are
    /// extended the same way, first, and so are those of the formats a
    /// scoped value is built from (the scoped arguments of a call, the
    /// fields of a structure literal), so they run before the call. What
    /// such a call or literal borrows by `ref` is extended too
    /// ([`Self::extend_borrowed`]): `view: MemoryView[Int] = make().view()`
    /// keeps the list. So does a reference: `first: ref Int = ref
    /// make().get(0)`. For a temporary in an arm of a value `if` or `match` see
    /// [`Self::extend_choice`].
    pub(crate) fn extend_holes(
        &mut self,
        fcx: &mut FnCx,
        value: &mut HirExpr,
        out: &mut Vec<HirStmt>,
    ) {
        if let HirExprKind::Format(format) = &mut value.kind {
            for hole in &mut format.holes {
                self.extend_borrowed(fcx, &mut hole.value, out);
            }
        } else if value.ty.is_ref {
            self.extend_borrowed(fcx, value, out);
        } else if self.scoped_structure(value.ty.id).is_some() {
            match &mut value.kind {
                HirExprKind::Call { args, .. } => {
                    for arg in args {
                        self.extend_part(fcx, arg, out);
                    }
                }
                HirExprKind::Struct(values) => {
                    for field in values {
                        self.extend_part(fcx, field, out);
                    }
                }
                HirExprKind::Move(inner) | HirExprKind::Retype(inner) => {
                    self.extend_holes(fcx, inner, out);
                }
                _ => self.extend_choice(fcx, value, out),
            }
        } else {
            self.extend_choice(fcx, value, out);
        }
    }

    /// [`Self::extend_holes`] for a call whose outs, of types `outs`, go to
    /// new locals: when one is scoped or a reference, it may borrow from any
    /// argument.
    pub(crate) fn extend_call(
        &mut self,
        fcx: &mut FnCx,
        call: &mut HirExpr,
        outs: &[TypeRef],
        out: &mut Vec<HirStmt>,
    ) {
        let HirExprKind::Call { args, .. } = &mut call.kind else {
            return;
        };
        if outs.iter().any(|ty| ty.is_ref || self.is_scoped(ty.id)) {
            for arg in args {
                self.extend_part(fcx, arg, out);
            }
        }
    }

    /// Extends what `part`, an argument or a field a new local's scoped value
    /// is built from, borrows.
    fn extend_part(&mut self, fcx: &mut FnCx, part: &mut HirExpr, out: &mut Vec<HirStmt>) {
        if part.ty.is_ref {
            self.extend_borrowed(fcx, part, out);
        } else if self.is_scoped(part.ty.id) {
            self.extend_holes(fcx, part, out);
        }
    }

    /// Evaluates the temporary that the reference `value` points into, if
    /// any, into a hidden local: the value itself, or what a call that hands
    /// back a reference was given.
    pub(crate) fn extend_borrowed(
        &mut self,
        fcx: &mut FnCx,
        value: &mut HirExpr,
        out: &mut Vec<HirStmt>,
    ) {
        match &mut value.kind {
            HirExprKind::RefOf(place) => self.extend_place(fcx, place, out),
            HirExprKind::Call { args, .. } => {
                for arg in args {
                    self.extend_part(fcx, arg, out);
                }
            }
            HirExprKind::Retype(inner) => self.extend_borrowed(fcx, inner, out),
            _ => self.extend_choice(fcx, value, out),
        }
    }

    /// [`Self::extend_borrowed`] for the place a reference was taken of.
    fn extend_place(&mut self, fcx: &mut FnCx, place: &mut HirExpr, out: &mut Vec<HirStmt>) {
        match &mut place.kind {
            HirExprKind::Local(_) | HirExprKind::Global(_) => {}
            HirExprKind::Field { base, .. }
            | HirExprKind::Assumed {
                base: Some(base), ..
            } => self.extend_place(fcx, base, out),
            HirExprKind::Deref(reference) => self.extend_borrowed(fcx, reference, out),
            _ => {
                self.extend_holes(fcx, place, out);
                let (ty, span) = (place.ty, place.span);
                let local: LocalId = fcx.hidden(ty, span);
                let kind = HirExprKind::Local(local);
                let value = std::mem::replace(place, HirExpr::new(ty, span, kind));
                out.push(HirStmt::Let { local, value });
            }
        }
    }

    /// A new local that takes the value `if` or `match` `value`, an arm of which
    /// borrows a temporary, keeps that: a statement before it does the choosing, and
    /// sets a hidden local for the value and one for each such temporary. The
    /// ownership pass knows which of them are there.
    fn extend_choice(&mut self, fcx: &mut FnCx, value: &mut HirExpr, out: &mut Vec<HirStmt>) {
        let is_kept = if value.ty.is_ref {
            self.borrows_temporary(value)
        } else {
            self.is_scoped(value.ty.id) && self.has_temporary_hole(value)
        };
        if !is_choice(value) || !is_kept {
            return;
        }
        let (ty, span) = (value.ty, value.span);
        let chosen = fcx.hidden(ty, span);
        let taken = std::mem::replace(value, local_expr(chosen, ty, span));
        let mut stmts = Vec::new();
        self.choose(fcx, chosen, taken, out, &mut stmts);
        out.push(unset(chosen, ty, span));
        out.append(&mut stmts);
    }

    /// Sets `chosen` to `value` in `stmts`. What that borrows goes into hidden
    /// locals that `around` declares, where they outlive the arm.
    fn choose(
        &mut self,
        fcx: &mut FnCx,
        chosen: LocalId,
        mut value: HirExpr,
        around: &mut Vec<HirStmt>,
        stmts: &mut Vec<HirStmt>,
    ) {
        let span = value.span;
        if !is_choice(&value) {
            let mut made = Vec::new();
            self.extend_holes(fcx, &mut value, &mut made);
            for stmt in made {
                match stmt {
                    HirStmt::Let { local, value } if !matches!(value.kind, HirExprKind::Unset) => {
                        around.push(unset(local, value.ty, value.span));
                        stmts.push(set(local, value));
                    }
                    HirStmt::Let { .. } => around.push(stmt),
                    _ => stmts.push(stmt),
                }
            }
            stmts.push(set(chosen, value));
            return;
        }

        let mut arm = |checker: &mut Self, value: HirExpr| {
            let span = value.span;
            let mut stmts = Vec::new();
            checker.choose(fcx, chosen, value, around, &mut stmts);
            HirBlock { stmts, span }
        };
        match value.kind {
            HirExprKind::If { cond, then, els } => {
                let (then, els) = (arm(self, *then), arm(self, *els));
                stmts.push(HirStmt::If {
                    cond: *cond,
                    then,
                    els,
                });
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let arms = arms.into_iter().map(|value| HirArm {
                    pattern: value.pattern,
                    capture: value.capture,
                    moves: false,
                    by_ref: value.by_ref,
                    body: arm(self, value.value),
                });
                let arms = arms.collect();
                stmts.push(HirStmt::Match {
                    scrutinee: *scrutinee,
                    arms,
                    els: arm(self, *els),
                });
            }
            HirExprKind::Bind {
                mut locals,
                value,
                body,
                ..
            } => {
                let mut block = arm(self, *body);
                let bind = match (locals.pop(), locals.is_empty()) {
                    (Some(local), true) => HirStmt::Let {
                        local,
                        value: *value,
                    },
                    (last, _) => {
                        locals.extend(last);
                        HirStmt::MultiLet {
                            locals,
                            call: *value,
                        }
                    }
                };
                block.stmts.insert(0, bind);
                stmts.push(HirStmt::Block(block));
            }
            _ => lilac_error::bug!(span, "no choice"),
        }
    }

    /// `E072` when `stmts`, what a condition that captures needs before it, has more
    /// than declarations: a value `if` has no room for a statement.
    pub(crate) fn only_declarations(&mut self, stmts: &[HirStmt]) -> bool {
        let is_declaration =
            |stmt: &HirStmt| matches!(stmt, HirStmt::Let { .. } | HirStmt::MultiLet { .. });
        let Some(other) = stmts.iter().find(|stmt| !is_declaration(stmt)) else {
            return true;
        };
        let span = match other {
            HirStmt::If { cond, .. } => cond.span,
            HirStmt::Match { scrutinee, .. } => scrutinee.span,
            HirStmt::Block(block) => block.span,
            _ => Span::dummy(),
        };
        self.diags.emit(
            Diagnostic::error(
                codes::E072,
                "an arm here borrows a temporary, and a capture may point into it",
            )
            .label(span, true, "chosen here")
            .help("give this value a name first: a new local keeps the temporary"),
        );
        false
    }

    /// Whether a format value (or any arm of a value `if`/`match` of one,
    /// or a format a scoped value is built from) has a hole that borrows a
    /// temporary, or a scoped value borrows one itself.
    fn has_temporary_hole(&self, value: &HirExpr) -> bool {
        let part = |expr: &HirExpr| {
            if expr.ty.is_ref {
                self.borrows_temporary(expr)
            } else {
                self.is_scoped(expr.ty.id) && self.has_temporary_hole(expr)
            }
        };
        match &value.kind {
            HirExprKind::Format(format) => format.holes.iter().any(|hole| match &hole.value.kind {
                HirExprKind::RefOf(inner) if !is_lasting(inner) => true,
                _ => self.borrows_temporary(&hole.value),
            }),
            HirExprKind::Call { args, .. } => args.iter().any(part),
            HirExprKind::Struct(values) => values.iter().any(part),
            HirExprKind::Move(inner) | HirExprKind::Retype(inner) => self.has_temporary_hole(inner),
            HirExprKind::Bind { body, .. } => self.has_temporary_hole(body),
            HirExprKind::If { then, els, .. } => {
                self.has_temporary_hole(then) || self.has_temporary_hole(els)
            }
            HirExprKind::Match { arms, els, .. } => {
                arms.iter().any(|arm| self.has_temporary_hole(&arm.value))
                    || self.has_temporary_hole(els)
            }
            _ => false,
        }
    }

    /// Whether the reference `value` points into a temporary
    /// ([`Self::extend_borrowed`] would extend one).
    fn borrows_temporary(&self, value: &HirExpr) -> bool {
        match &value.kind {
            HirExprKind::RefOf(place) => self.is_in_temporary(place),
            HirExprKind::Call { args, .. } => args.iter().any(|arg| {
                if arg.ty.is_ref {
                    self.borrows_temporary(arg)
                } else {
                    self.is_scoped(arg.ty.id) && self.has_temporary_hole(arg)
                }
            }),
            HirExprKind::Retype(inner) | HirExprKind::Bind { body: inner, .. } => {
                self.borrows_temporary(inner)
            }
            HirExprKind::If { then, els, .. } => {
                self.borrows_temporary(then) || self.borrows_temporary(els)
            }
            HirExprKind::Match { arms, els, .. } => {
                arms.iter().any(|arm| self.borrows_temporary(&arm.value))
                    || self.borrows_temporary(els)
            }
            _ => false,
        }
    }

    /// Whether `place` is, or lies inside, a temporary.
    fn is_in_temporary(&self, place: &HirExpr) -> bool {
        match &place.kind {
            HirExprKind::Local(_) | HirExprKind::Global(_) => false,
            HirExprKind::Field { base, .. }
            | HirExprKind::Assumed {
                base: Some(base), ..
            } => self.is_in_temporary(base),
            HirExprKind::Deref(reference) => self.borrows_temporary(reference),
            // A view made from a temporary view borrows what that one does.
            _ if self.is_mere_view(place.ty) => self.has_temporary_hole(place),
            _ => true,
        }
    }

    /// Whether `ty` is a scoped type with nothing to drop. One that has something may
    /// own what a view made from it points at.
    fn is_mere_view(&self, ty: TypeRef) -> bool {
        self.is_scoped(ty.id) && !CopyRules::default().needs_drop(self, ty)
    }
}

/// An f-string's pieces (one more than its holes: adjacent text joins, and
/// a missing piece is empty) and its hole expressions with their spans.
fn split_parts(parts: &[FStrPart]) -> (Vec<Vec<u8>>, Vec<(&Expr, Span)>) {
    let mut pieces = vec![Vec::new()];
    let mut holes = Vec::new();
    for part in parts {
        match part {
            FStrPart::Lit { bytes, .. } => {
                if let Some(last) = pieces.last_mut() {
                    last.extend_from_slice(bytes);
                }
            }
            FStrPart::Hole { expr, span } => {
                holes.push((expr, *span));
                pieces.push(Vec::new());
            }
        }
    }
    (pieces, holes)
}

/// Whether `value` is an `if` or `match` value, or what a capture is bound for.
fn is_choice(value: &HirExpr) -> bool {
    matches!(
        value.kind,
        HirExprKind::Bind { .. } | HirExprKind::If { .. } | HirExprKind::Match { .. }
    )
}

/// The declaration of `local`, which gets its value later.
fn unset(local: LocalId, ty: TypeRef, span: Span) -> HirStmt {
    HirStmt::Let {
        local,
        value: HirExpr::new(ty, span, HirExprKind::Unset),
    }
}

/// `local = value`; the ownership pass says what was there.
fn set(local: LocalId, value: HirExpr) -> HirStmt {
    HirStmt::Assign {
        place: local_expr(local, value.ty, value.span),
        value,
        old: HirOld::Full,
    }
}

/// Whether a place outlives the statement that names it: a local, a
/// global, a place behind a `ref`, or a field of one of those.
fn is_lasting(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Local(_) | HirExprKind::Global(_) | HirExprKind::Deref(_) => true,
        HirExprKind::Field { base, .. }
        | HirExprKind::Assumed {
            base: Some(base), ..
        } => is_lasting(base),
        _ => false,
    }
}
