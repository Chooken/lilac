//! `Type { a, b, c }`: a value made from values with no names. An
//! `@array(T, N)` holds them, and any other type says how it is made from such
//! an array, with its `@from_values`:
//!
//! ```text
//! @from_values: function (values: @array(T, N)) array: Array[T, N]
//! @from_values[N: Int]: function (values: @array(T, N)) list: List[T]
//! ```
//!
//! The first takes as many as its type says, the second any number: its one
//! generic parameter is how many there are. It is an ordinary static function
//! of the type (`DefKind::Func`), but for its name, which no call can write.

use lilac_ast::{Expr, Type as AstType};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{FuncKey, HirCallee, HirExpr, HirExprKind};
use lilac_resolve::{DefId, FROM_VALUES};
use lilac_span::Span;
use lilac_ty::{FuncSig, Length, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::Checker;

impl Checker<'_> {
    /// `ty { values }`.
    pub(crate) fn check_listed(
        &mut self,
        fcx: &mut FnCx,
        ty: &AstType,
        values: &[Expr],
        span: Span,
    ) -> HirExpr {
        let resolved = self.resolve_type(ty);
        if resolved.is_error() {
            return self.listed_failed(fcx, values, span);
        }
        let object = resolved.deref();
        if matches!(self.types.kind(object.id), TypeKind::Array { .. }) {
            return self.listed_array(fcx, object, values, span);
        }

        let parts = self.type_parts(object.id);
        let maker = parts.and_then(|(def, args)| Some((self.maker_of(def)?, args)));
        let Some((maker, mut args)) = maker else {
            self.not_listed(object, values, span);
            return self.listed_failed(fcx, values, span);
        };
        let Ok(sig) = self.sig_of(maker) else {
            return self.listed_failed(fcx, values, span);
        };
        // The declaration was checked (`check_maker`).
        let Some(param) = self.maker_param(&sig) else {
            return self.listed_failed(fcx, values, span);
        };
        if self.takes_value(maker, 0) {
            let Some(want) = self.value_type(maker, 0) else {
                lilac_error::bug!(span, "a parameter that takes a value has its type");
            };
            let count = Expr::Number(values.len().to_string(), span);
            args.push(self.value_argument(want, &count));
        }
        let array = self.types.substitute(param, &args);
        if array.is_error() || self.ensure_type(array, span).is_err() {
            return self.listed_failed(fcx, values, span);
        }

        let array = self.listed_array(fcx, array, values, span);
        let key = FuncKey { def: maker, args };
        // An error in the declaration was reported there.
        if self.request_call(key.clone(), span).is_err() || array.ty.is_error() {
            return HirExpr::poison(span);
        }
        HirExpr::new(
            object,
            span,
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                args: vec![array],
                rest: Vec::new(),
            },
        )
    }

    /// The `@array(T, N)` of `values`, `N` of them.
    fn listed_array(
        &mut self,
        fcx: &mut FnCx,
        array: TypeRef,
        values: &[Expr],
        span: Span,
    ) -> HirExpr {
        let TypeKind::Array { elem, len } = *self.types.kind(array.id) else {
            lilac_error::bug!(span, "listed values make an array");
        };
        let elem = TypeRef::value(elem);
        let mut failed = false;
        let mut elements = Vec::with_capacity(values.len());
        for value in values {
            let checked = self.check_expr(fcx, value, Some(elem.id));
            let checked = self.coerce(checked, elem, value.span());
            failed |= checked.ty.is_error();
            elements.push(checked);
        }

        // In a template, each instance has its own length.
        let wanted = match len {
            Length::Known(wanted) => wanted,
            Length::Param(_) => values.len() as u64,
        };
        let count = values.len() as u64;
        if count != wanted {
            let first_extra = usize::try_from(wanted).ok().and_then(|at| values.get(at));
            let (at, label) = match first_extra {
                Some(extra) => (extra.span(), "one too many".to_owned()),
                None => (span, format!("{} missing", wanted - count)),
            };
            let plural = if wanted == 1 { "" } else { "s" };
            self.diags.emit(
                Diagnostic::error(
                    codes::E022,
                    format!("this takes {wanted} value{plural}, found {count}"),
                )
                .label(at, true, label),
            );
            failed = true;
        }
        if failed {
            return HirExpr::poison(span);
        }
        HirExpr::new(array, span, HirExprKind::Struct(elements))
    }

    /// The `@from_values` of the type `def`.
    pub(crate) fn maker_of(&self, def: DefId) -> Option<DefId> {
        self.res.member(def, FROM_VALUES)
    }

    /// The one parameter of an `@from_values`, an array.
    fn maker_param(&self, sig: &FuncSig) -> Option<TypeRef> {
        let [param] = sig.params.as_slice() else {
            return None;
        };
        let is_array = matches!(self.types.kind(param.id), TypeKind::Array { .. });
        (is_array && !param.is_ref).then_some(*param)
    }

    /// `E022` for the `@from_values` `def` of another shape than
    /// `function (values: @array(T, N)) made: Type`, where a generic
    /// parameter of its own can only be `N`.
    pub(crate) fn check_maker(&mut self, def: DefId, sig: &FuncSig) -> Result<(), ErrorGuaranteed> {
        let data = self.res.def(def);
        let (name, own) = (data.name_span, data.generic_params.len());
        let Some(owner) = data.parent else {
            return Ok(());
        };
        let made = self.template_of(owner);
        let type_params = self.res.def(owner).generic_params.len();
        let counts = |c: &Self, param: TypeRef| match c.types.kind(param.id) {
            TypeKind::Array {
                len: Length::Param(len),
                ..
            } => {
                let is_own = |kind: &TypeKind| matches!(kind, TypeKind::Param { index, .. } if *index as usize == type_params);
                is_own(c.types.kind(*len))
            }
            _ => false,
        };
        let fits = self.maker_param(sig).is_some_and(|param| {
            sig.returns == [made]
                && (own == 0 || (own == 1 && self.takes_value(def, 0) && counts(self, param)))
        });
        if fits {
            return Ok(());
        }
        let made = self.show(made);
        Err(self.diags.emit(
            Diagnostic::error(codes::E022, "this `@from_values` has the wrong shape")
                .label(name, true, "takes one array and gives one value of its type")
                .help(format!(
                    "for any number of values: `@from_values[N: Int]: function (values: @array(T, N)) made: {made}`"
                )),
        ))
    }

    /// `E022` for values without names where `object` takes none.
    fn not_listed(&mut self, object: TypeRef, values: &[Expr], span: Span) {
        let shown = self.show(object);
        let at = values.first().map_or(span, Expr::span);
        let fields = self.fields_of(object.id).unwrap_or_default();
        let help = match fields.first() {
            Some((field, _)) => format!("name each field: `{shown} {{ {field} = ... }}`"),
            None => "a type takes values without names through its `@from_values`".to_owned(),
        };
        self.emit_involving(
            Diagnostic::error(
                codes::E022,
                format!("`{shown}` is not made from values without names"),
            )
            .label(at, true, "a value with no name")
            .help(help),
            &[object.id],
        );
    }

    /// Checks `values` all the same, for the errors in them.
    fn listed_failed(&mut self, fcx: &mut FnCx, values: &[Expr], span: Span) -> HirExpr {
        for value in values {
            let _ = self.check_expr(fcx, value, Some(lilac_ty::TypeId::ERROR));
        }
        HirExpr::poison(span)
    }
}
