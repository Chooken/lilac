//! Walking a structure's fields (`docs/fields-plan.md`): the statement
//! `@fields(value, visitor)` becomes one call of the hook
//! `@field(visitor, name, ref field)` per field the call can see, each
//! overload picked by the field's exact type, as a format hole's
//! `@format` is; and `@type_name(T)` folds to `T` as written.

use lilac_ast::Expr;
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{HirExpr, HirExprKind, HirStmt};
use lilac_span::Span;
use lilac_ty::{Builtin, TypeId, TypeRef};

use crate::body::{bind_call_refs, FnCx};
use crate::calls::Called;
use crate::readonly::borrow;
use crate::{Checker, Requirement};

/// The longest type name `@type_name` gives, in bytes: far past any type a
/// program spells, short of one whose text doubles at each level.
const TYPE_NAME_LIMIT: usize = 1 << 16;

impl Checker<'_> {
    /// `@type_name(T)`: `T` as written, a `@byte_buffer` constant; not yet
    /// known in a template.
    pub(crate) fn check_type_name(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        self.intrinsic_arity("@type_name", 1, args.len(), span)?;
        let ty = self.size_of_operand(fcx, &args[0])?;
        if ty.is_error() {
            // `size_of_operand` reported it.
            return Err(self.diags.already_reported());
        }
        let kind = if self.types.contains_param(ty.id) {
            HirExprKind::Unanswered
        } else {
            HirExprKind::Str(self.types.display_bounded(ty, TYPE_NAME_LIMIT).into_bytes())
        };
        Ok(Called::Value(HirExpr::new(
            Builtin::ByteBuffer.value(),
            span,
            kind,
        )))
    }

    /// `@fields` used as a value: it is a statement.
    pub(crate) fn fields_as_value(&mut self, span: Span) -> ErrorGuaranteed {
        self.diags.emit(
            Diagnostic::error(codes::E098, "`@fields` is a statement, not a value")
                .label(span, true, "used as a value here")
                .help("call it on a line of its own: `@fields(ref value, ref visitor)`"),
        )
    }

    /// `@fields(value, visitor)` as a statement: each field `@fields` can
    /// see, in order, as `@field(visitor, "name", ref value.name)` in `out`
    /// (a `ref` field passed as the reference it holds). A call that a
    /// place reads through runs once, first. In a template nothing is
    /// walked until an instance knows the type.
    pub(crate) fn check_fields(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
        out: &mut Vec<HirStmt>,
    ) {
        let arity = self.intrinsic_arity("@fields", 2, args.len(), span);
        let checked: Vec<HirExpr> = args
            .iter()
            .map(|arg| self.check_expr(fcx, arg, None))
            .collect();
        if arity.is_err() || checked.iter().any(|arg| arg.ty.is_error()) {
            // `intrinsic_arity` or `check_expr` reported it.
            return;
        }
        let mut checked = checked.into_iter();
        let (Some(value), Some(visitor)) = (checked.next(), checked.next()) else {
            return;
        };
        let (Some(value), Some(visitor)) = (
            self.walked_place(value, "value"),
            self.walked_place(visitor, "visitor"),
        ) else {
            return;
        };
        let (target, walker) = (value.ty.id, visitor.ty.id);
        if self.types.contains_param(target) || self.types.contains_param(walker) {
            return;
        }
        let Some(fields) = self.walked_fields(target, value.span) else {
            return;
        };
        let value = bind_call_refs(fcx, value, out);
        let visitor = bind_call_refs(fcx, visitor, out);
        for (index, name, field) in fields {
            let place = HirExpr::new(
                field,
                span,
                HirExprKind::Field {
                    base: Box::new(value.clone()),
                    index,
                },
            );
            let operand = if field.is_ref { place } else { borrow(place) };
            if let Some(call) = self.field_hook_call(&visitor, &name, operand, target, span) {
                out.push(HirStmt::Expr(call));
            }
        }
    }

    /// The place `@fields` walks for `operand` (`what` names it): a place
    /// as it is, a `ref` of one as the place. `E098` for anything else.
    fn walked_place(&mut self, operand: HirExpr, what: &str) -> Option<HirExpr> {
        if operand.ty.is_ref && !self.types.is_opaque_ref(operand.ty) {
            if let HirExprKind::RefOf(inner) = operand.kind {
                return Some(*inner);
            }
            let ty = TypeRef::value(operand.ty.id);
            return Some(HirExpr::new(
                ty,
                operand.span,
                HirExprKind::Deref(Box::new(operand)),
            ));
        }
        if operand.is_place() && !operand.ty.is_ref {
            return Some(operand);
        }
        self.diags.emit(
            Diagnostic::error(
                codes::E098,
                format!("`@fields` walks a place; this {what} is not one"),
            )
            .label(operand.span, true, "a value with no place")
            .help("name it first: `value: T = …`, then `@fields(ref value, ref visitor)`"),
        );
        None
    }

    /// The fields of the structure `ty` the call can see: `(index, name,
    /// type)`. `E098` when `ty` is not a structure.
    fn walked_fields(&mut self, ty: TypeId, span: Span) -> Option<Vec<(u32, String, TypeRef)>> {
        let fields = self
            .fields_of(ty)
            .filter(|_| !self.is_union(ty))
            .zip(self.type_parts(ty));
        let Some((fields, (owner, _))) = fields else {
            let shown = self.show_id(ty);
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`@fields` walks a structure; `{shown}` is not one"),
                )
                .label(span, true, format!("a `{shown}`"))
                .help(
                    "walk a structure's fields; give the visitor an `@field` for this type instead",
                ),
                Requirement::Field,
                &[ty],
            );
            return None;
        };
        Some(
            fields
                .into_iter()
                .enumerate()
                .filter(|(_, (name, _))| {
                    self.res
                        .member(owner, name)
                        .is_none_or(|member| !self.private_hidden(member, owner))
                })
                .map(|(index, (name, field))| {
                    (u32::try_from(index).unwrap_or(u32::MAX), name, field)
                })
                .collect(),
        )
    }

    /// `@field(visitor, "name", operand)`, through the overload for the
    /// visitor's and the field's types; `E098` when there is none.
    fn field_hook_call(
        &mut self,
        visitor: &HirExpr,
        name: &str,
        operand: HirExpr,
        owner: TypeId,
        span: Span,
    ) -> Option<HirExpr> {
        let walker = visitor.ty.id;
        let field = operand.ty.id;
        let hook = self.find_hook("@field", span, |sig| {
            sig.returns.is_empty()
                && sig.params.len() == 3
                && sig.params[0].is_ref
                && sig.params[0].id == walker
                && sig.params[1] == Builtin::ByteBuffer.value()
                && sig.params[2].is_ref
                && sig.params[2].id == field
        });
        let Some((callee, sig)) = hook else {
            let (shown_walker, shown_field) = (self.show_id(walker), self.show_id(field));
            let shown_owner = self.show_id(owner);
            let slot = self.show(operand.ty);
            self.emit_requirement(
                Diagnostic::error(
                    codes::E098,
                    format!("`{shown_walker}` has no `@field` for `{shown_owner}.{name}`, a `{shown_field}`"),
                )
                .label(span, true, format!("walks `{name}`"))
                .help(format!(
                    "add `@field: function (visitor: ref {shown_walker}, name: @byte_buffer, value: {slot}) nothing`"
                )),
                Requirement::Field,
                &[walker, field],
            );
            return None;
        };
        let walker_arg = borrow(visitor.clone());
        for (argument, param, noun) in [
            (&walker_arg, sig.params[0], "visitor"),
            (&operand, sig.params[2], "value"),
        ] {
            if argument.ty.is_readonly && !param.is_readonly {
                self.readonly_operand(argument, "@field", noun, span);
                return None;
            }
            if crate::lent::is_lent_value(argument) && !param.is_readonly && !param.is_lent {
                self.lent_operand(argument, "@field", noun, span);
                return None;
            }
        }
        let name = HirExpr::new(
            Builtin::ByteBuffer.value(),
            span,
            HirExprKind::Str(name.as_bytes().to_vec()),
        );
        Some(HirExpr::new(
            TypeRef::ERROR,
            span,
            HirExprKind::Call {
                callee,
                args: vec![walker_arg, name, operand],
                rest: Vec::new(),
            },
        ))
    }
}
