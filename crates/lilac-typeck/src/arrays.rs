//! `@array(T, N)`: the type syntax, the zeroed literal `@array(T, N) {}`,
//! `@array_at`/`@array_len`, and the rule that elements have no RAII hooks.

use lilac_ast::{Expr, StructField, Type as AstType};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{Intrinsic, Slot};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, Layout, SemanticKind};
use lilac_resolve::DefId;
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::{Checker, Requirement};

impl Checker<'_> {
    /// Resolves `@array(T, N)` syntax: `T` by value, `N` a constant
    /// ([`Checker::array_length`]).
    pub(crate) fn resolve_array(&mut self, ty: &AstType, element: &AstType, len: &Expr) -> TypeRef {
        if !ty.name_span.is_dummy() {
            self.record_semantic(ty.name_span, SemanticKind::BuiltinType);
        }
        let elem = self.resolve_syntax(element);
        if elem.is_error() {
            return TypeRef::ERROR;
        }
        // An array type keeps its element's `TypeId` alone, so it could not
        // say the element is a reference, `unsafe` or not.
        if elem.is_ref {
            self.diags.emit(
                Diagnostic::error(codes::E087, "an array element cannot be a `ref`")
                    .label(element.span, true, "a reference element")
                    .help("wrap the reference in a structure, as an `unsafe ref` field"),
            );
            return TypeRef::ERROR;
        }
        let Some(len) = self.array_length(len) else {
            return TypeRef::ERROR;
        };
        TypeRef {
            id: self.types.intern_array(elem.id, len),
            is_ref: ty.is_ref,
            is_readonly: false,
        }
    }

    /// `@array(T, N) {}`: a zeroed array. An array has no fields to set.
    pub(crate) fn array_literal(
        &mut self,
        ty: TypeRef,
        fields: &[StructField],
        span: Span,
    ) -> HirExpr {
        if let Some(field) = fields.first() {
            self.diags.emit(
                Diagnostic::error(codes::E022, "an array literal takes no fields")
                    .label(field.span, true, "not a field of an array")
                    .help("write `@array(T, N) {}` and set elements with `@array_at`"),
            );
            return HirExpr::poison(span);
        }
        HirExpr::new(ty, span, HirExprKind::Struct(Vec::new()))
    }

    /// `@array_at(ref array, index)`: a `ref` to the element, bounds
    /// checked at run time. An element of a readonly array is reached
    /// through it, so its `ref` is readonly too, as a field's is.
    pub(crate) fn check_array_at(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let arity = self.intrinsic_arity("@array_at", 2, args.len(), span);
        self.callee(fcx, args, arity)?;
        let array = self.check_expr(fcx, &args[0], None);
        if array.ty.is_error() {
            // The array reported it.
            return Err(self.callee_failed(fcx, &args[1..], self.diags.already_reported()));
        }
        let elem = match self.types.kind(array.ty.id) {
            TypeKind::Array { elem, .. } if array.ty.is_ref => *elem,
            _ => {
                let found = self.show(array.ty);
                let mut diagnostic = Diagnostic::error(
                    codes::E010,
                    format!("mismatched types: expected a `ref` array, found `{found}`"),
                )
                .label(args[0].span(), true, "pass `ref array`");
                let is_array = matches!(self.types.kind(array.ty.id), TypeKind::Array { .. });
                if is_array && !array.ty.is_ref && array.is_place() {
                    let at = array.span;
                    diagnostic = diagnostic.fix(
                        Span::new(at.lo.0, at.lo.0, at.file),
                        "ref ",
                        "write `ref` to pass a reference to it",
                    );
                }
                return Err(self.emit_requirement(
                    diagnostic,
                    Requirement::Mismatch {
                        expected_ref: false,
                    },
                    &[array.ty.id],
                ));
            }
        };
        let index = self
            .intrinsic_arg(
                fcx,
                &args[1],
                Slot::Builtin(Builtin::BitNative),
                false,
                span,
            )
            .ok_or_else(|| self.diags.already_reported())?;
        let readonly = array.ty.is_readonly;
        Ok(Called::Call {
            callee: HirCallee::Intrinsic(Intrinsic::ArrayAt),
            args: vec![array, index],
            outs: vec![TypeRef::reference_of(elem, readonly)],
        })
    }

    /// `@array_len(Type)` / `@array_len(value)`: the length as a
    /// `@bit_native` literal.
    pub(crate) fn check_array_len(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity("@array_len", 1, args.len(), span)?;
        let ty = self.size_of_operand(fcx, &args[0])?;
        let TypeKind::Array { len, .. } = *self.types.kind(ty.id) else {
            let found = self.show(ty);
            return Err(self.diags.emit(
                Diagnostic::error(
                    codes::E010,
                    format!("mismatched types: expected an array, found `{found}`"),
                )
                .label(args[0].span(), true, "not an array"),
            ));
        };
        Ok(Called::Value(HirExpr::new(
            Builtin::BitNative.value(),
            span,
            len.known()
                .map_or(HirExprKind::Unanswered, HirExprKind::Int),
        )))
    }

    /// Remembers a concrete array type for [`Self::check_array_hooks`].
    ///
    /// One inside a generic type is blamed on the program that names the type,
    /// whose arguments made the element.
    pub(crate) fn note_array(&mut self, id: TypeId, span: Span) {
        let outermost = self.layouts.type_stack.first();
        let in_generic = outermost
            .is_some_and(|outer| matches!(self.types.kind(*outer), TypeKind::Instance { .. }));
        let named_at = self.layouts.named_at.filter(|_| in_generic);
        let span = named_at.unwrap_or(span);
        if self.layouts.noted_arrays.insert(id) {
            self.layouts.arrays.push((id, span));
        }
    }

    /// `E102` for each `thread_local` whose type has something to drop:
    /// nothing runs when a thread ends, so each thread would leave its value
    /// behind. Runs once hooks are bound.
    pub(crate) fn check_thread_locals(&mut self) {
        let mut found: Vec<(DefId, TypeRef, Span)> = self
            .out
            .globals
            .iter()
            .filter(|(_, global)| global.thread_local)
            .map(|(def, global)| (*def, global.ty, global.span))
            .collect();
        found.sort_by_key(|(def, _, _)| def.0);
        for (def, ty, span) in found {
            if !self.needs_drop(ty) {
                continue;
            }
            let shown = self.show(ty);
            let name = &self.res.def(def).name;
            self.diags.emit(
                Diagnostic::error(
                    codes::E102,
                    format!("a `thread_local` cannot hold `{shown}`, which has to be dropped"),
                )
                .label(span, true, format!("each thread's `{name}` would be left behind"))
                .note("nothing runs when a thread ends, so its thread-locals are never dropped")
                .help("keep the value in the thread's job, or share one between threads through a `Mutex`"),
            );
        }
    }

    /// `E089` for each array whose element, and each `tagless either`
    /// payload that, has an RAII hook, itself or inside: both copy and drop
    /// as plain bytes. Runs once hooks are bound.
    pub(crate) fn check_array_hooks(&mut self) {
        let mut known = HashMap::default();
        for (id, span) in std::mem::take(&mut self.layouts.arrays) {
            let TypeKind::Array { elem, .. } = *self.types.kind(id) else {
                continue;
            };
            if self.has_hooks(elem, &mut known) {
                let elem = self.show_id(elem);
                self.diags.emit(
                    Diagnostic::error(
                        codes::E089,
                        format!("array element `{elem}` has RAII hooks"),
                    )
                    .label(span, true, "arrays hold plain data only")
                    .note("an array copies and drops its elements as plain bytes"),
                );
            }
        }
        for (id, def) in std::mem::take(&mut self.layouts.unions) {
            let Some(Layout::Union { variants }) = self.out.layouts.get(&id) else {
                continue;
            };
            let variants = variants.clone();
            let slots = self.res.def(def).slots().to_vec();
            for ((name, payload), slot) in variants.into_iter().zip(slots) {
                if payload.is_ref || !self.has_hooks(payload.id, &mut known) {
                    continue;
                }
                let shown = self.show(payload);
                let either = self.show_id(id);
                self.diags.emit(
                    Diagnostic::error(
                        codes::E089,
                        format!("payload `{shown}` of `{either}.{name}` has RAII hooks"),
                    )
                    .label(self.res.def(slot).span, true, "a tagless either holds plain data only")
                    .note("a tagless either has no tag to say which payload to copy or drop, so it copies and drops as plain bytes"),
                );
            }
        }
    }

    /// Whether `id` or anything it holds by value has an RAII hook. Each
    /// type is walked once across every array (`known`). By-value cycles
    /// have no layout (`E053`), so a type met again while it is walked
    /// (only possible through one) counts as hook-free.
    pub(crate) fn has_hooks(&self, id: TypeId, known: &mut HashMap<TypeId, bool>) -> bool {
        if let Some(&hooks) = known.get(&id) {
            return hooks;
        }
        known.insert(id, false);
        let hooks = self.out.hooks.contains_key(&id)
            || if let TypeKind::Array { elem, .. } = self.types.kind(id) {
                self.has_hooks(*elem, known)
            } else {
                let slots: Vec<TypeRef> = match self.out.layouts.get(&id) {
                    Some(Layout::Object { fields } | Layout::Union { variants: fields }) => {
                        fields.iter().map(|(_, ty)| *ty).collect()
                    }
                    Some(Layout::Enum { variants, .. }) => {
                        variants.iter().filter_map(|(_, ty)| *ty).collect()
                    }
                    None => Vec::new(),
                };
                slots
                    .into_iter()
                    .any(|slot| !slot.is_ref && self.has_hooks(slot.id, known))
            };
        known.insert(id, hooks);
        hooks
    }
}
