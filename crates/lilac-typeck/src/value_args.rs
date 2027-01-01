//! Values as generic arguments (`Array[Int, 5]`, SPEC §4): what a parameter
//! `N: Int` is given, and what `N` is where it is read. A value is a type of
//! its own in a list of arguments ([`TypeKind::Value`]), so whatever handles
//! generic types handles it too.
//!
//! In a template, which has no arguments, what `N` or an expression of it
//! says is not known: `N` reads as [`HirExprKind::Unanswered`], and an argument
//! worked out from it is a parameter nothing replaces ([`Checker::open_value`]).

use lilac_ast::{Expr, Type as AstType, TypeShape};
use lilac_error::{codes, Diagnostic};
use lilac_float::{FloatBits, FloatWidth};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, SemanticKind, Value};
use lilac_resolve::DefId;
use lilac_span::Span;
use lilac_ty::{Builtin, ConstValue, TypeId, TypeKind, TypeRef};

use crate::lengths::{Constant, Place};
use crate::paths::path_expr;
use crate::sigs::{CONVERSION_HOOK, NEGATE_HOOK};
use crate::{Checker, Env};

/// Where the numbers of parameters nothing replaces start, past any that a
/// declaration writes.
const OPEN_VALUES: u32 = 0x8000_0000;

impl Checker<'_> {
    /// Whether the generic parameter of `owner` at `position` takes a value.
    pub(crate) fn takes_value(&self, owner: DefId, position: usize) -> bool {
        let types = &self.res.def(owner).generic_types;
        types.get(position).is_some_and(Option::is_some)
    }

    /// The type of the value the generic parameter of `owner` at `position`
    /// takes; `None` when it takes a type.
    pub(crate) fn value_type(&mut self, owner: DefId, position: usize) -> Option<TypeRef> {
        if !self.takes_value(owner, position) {
            return None;
        }
        if let Some(ty) = self.decls.value_types.get(&(owner, position)) {
            return Some(*ty);
        }
        let def = self.res.def(owner);
        let syntax = def.generic_types[position].clone()?;
        // Meeting it again before it is known is a circle.
        if self.decls.open_value_types.contains(&(owner, position)) {
            self.value_type_circle(owner, position, syntax.span);
            return Some(TypeRef::ERROR);
        }
        self.decls.open_value_types.push((owner, position));
        let scope = self.scope_of(owner);
        // It is the same for every instance, so it names no parameter.
        let env = Env {
            file: Some(def.file),
            ..Env::default()
        };
        let resolved = self.with_env(env, |c| {
            if let TypeShape::Named { name, .. } = &syntax.shape {
                if scope.iter().any(|param| param.name == *name) {
                    c.diags.emit(
                        Diagnostic::error(
                            codes::E023,
                            format!("the type of a value cannot be the generic parameter `{name}`"),
                        )
                        .label(
                            syntax.span,
                            true,
                            "write one type, the same for every instance",
                        ),
                    );
                    return TypeRef::ERROR;
                }
            }
            let written = c.resolve_syntax(&syntax);
            let written = c.refuse_reference_argument(written, &syntax);
            let placed = c.scoped_place(written, syntax.span, "a generic argument");
            placed.map_or(TypeRef::ERROR, |()| written)
        });
        self.decls.open_value_types.pop();
        // A circle through it already failed it.
        let known = self.decls.value_types.entry((owner, position));
        Some(*known.or_insert(resolved))
    }

    /// Lays out the types of the values that `owner` takes.
    pub(crate) fn lay_out_value_types(&mut self, owner: DefId) {
        for position in 0..self.res.def(owner).generic_types.len() {
            self.laid_out_value_type(owner, position);
        }
    }

    /// [`Checker::value_type`], laid out, for whoever looks into it: what it
    /// holds may name `owner`, so that is not done for who only names it.
    fn laid_out_value_type(&mut self, owner: DefId, position: usize) -> Option<TypeRef> {
        let known = self.value_type(owner, position)?;
        let def = self.res.def(owner);
        let syntax = def.generic_types[position].clone()?;
        let env = Env {
            file: Some(def.file),
            ..Env::default()
        };
        Some(self.with_env(env, |c| c.instantiate_syntax(known, &syntax)))
    }

    /// `E023`: the type of the value that the generic parameter of `owner` at `position` takes is
    /// needed to know that type. All in the circle fail with it, so it is reported once.
    fn value_type_circle(&mut self, owner: DefId, position: usize, span: Span) {
        let open = &self.decls.open_value_types;
        let start = open.iter().position(|one| *one == (owner, position));
        for one in open[start.unwrap_or(0)..].iter().copied() {
            self.decls.value_types.insert(one, TypeRef::ERROR);
        }
        let name = &self.res.def(owner).generic_params[position];
        self.diags.emit(
            Diagnostic::error(
                codes::E023,
                format!("the type of the generic parameter `{name}` needs itself to be known"),
            )
            .label(
                span,
                true,
                format!("this type takes a value whose type needs `{name}`"),
            )
            .help("give the parameter a type without such an argument, such as `Int`"),
        );
    }

    /// [`Checker::value_type`] of the parameter at `index` of those in scope.
    pub(crate) fn scope_value_type(&mut self, index: usize) -> Option<TypeRef> {
        let param = self.env.params.get(index)?;
        let (owner, position) = (param.owner, param.position);
        self.value_type(owner, position)
    }

    /// [`Checker::laid_out_value_type`] of the parameter at `index` of those in
    /// scope.
    pub(crate) fn scope_laid_out_value_type(&mut self, index: usize) -> Option<TypeRef> {
        let param = self.env.params.get(index)?;
        let (owner, position) = (param.owner, param.position);
        self.laid_out_value_type(owner, position)
    }

    /// The parameter in scope that `name` names, when it takes a value.
    pub(crate) fn value_param(&self, name: &str) -> Option<usize> {
        let index = self.env.param(name)?;
        let param = &self.env.params[index];
        self.takes_value(param.owner, param.position)
            .then_some(index)
    }

    /// The generic argument `arg`, given to the parameter of `owner` at
    /// `position`, at the environment's arguments and laid out.
    pub(crate) fn generic_argument(
        &mut self,
        owner: DefId,
        position: usize,
        arg: &AstType,
    ) -> TypeRef {
        if self.takes_value(owner, position) || matches!(arg.shape, TypeShape::Value(_)) {
            let template = self.argument_syntax(owner, position, arg);
            let args = self.env.args.clone();
            return self.types.substitute(template, &args);
        }
        let resolved = self.resolve_type(arg);
        self.refuse_reference_argument(resolved, arg)
    }

    /// The generic argument `arg`, given to the parameter of `owner` at
    /// `position`, as a template.
    pub(crate) fn argument_syntax(
        &mut self,
        owner: DefId,
        position: usize,
        arg: &AstType,
    ) -> TypeRef {
        let Some(want) = self.value_type(owner, position) else {
            if let TypeShape::Value(_) = arg.shape {
                return self.wrong_kind(owner, position, arg, None);
            }
            let resolved = self.resolve_syntax(arg);
            return self.refuse_reference_argument(resolved, arg);
        };
        if want.is_error() {
            return TypeRef::ERROR;
        }

        match &arg.shape {
            TypeShape::Value(value) => self.value_argument(want, value),
            TypeShape::Named { name, args } if args.is_empty() && !arg.is_ref => {
                if self.types.builtin(name).is_some() {
                    return self.wrong_kind(owner, position, arg, Some(want));
                }
                let index = self.value_param(name).filter(|_| !self.is_local(name));
                if let Some(index) = index {
                    if self.scope_value_type(index) == Some(want) {
                        self.record_semantic(arg.name_span, SemanticKind::Constant);
                        return self.env_param(index);
                    }
                }
                self.value_argument(want, &path_expr(name, arg.name_span))
            }
            _ => self.wrong_kind(owner, position, arg, Some(want)),
        }
    }

    /// `E010` for `arg`, a type where the parameter takes a value of the type
    /// `want`, or a value where it takes a type.
    fn wrong_kind(
        &mut self,
        owner: DefId,
        position: usize,
        arg: &AstType,
        want: Option<TypeRef>,
    ) -> TypeRef {
        let name = &self.res.def(owner).generic_params[position];
        let (message, label) = match want {
            Some(want) => (
                format!("`{name}` takes a value of type `{}`", self.show(want)),
                "a type here",
            ),
            None => (format!("`{name}` takes a type"), "a value here"),
        };
        let declared = self.res.def(owner).generic_spans.get(position).copied();
        let mut diagnostic = Diagnostic::error(codes::E010, format!("mismatched types: {message}"))
            .label(arg.span, true, label);
        if let Some(declared) = declared {
            diagnostic = diagnostic.label(declared, false, "declared here");
        }
        self.diags.emit(diagnostic);
        TypeRef::ERROR
    }

    /// The value `expr`, for a parameter that takes a `want`.
    pub(crate) fn value_argument(&mut self, want: TypeRef, expr: &Expr) -> TypeRef {
        let constant = self.constant_of(expr, Some(want), Place::Argument);
        let value = match constant {
            Constant::Known(value, _) => const_value(&value),
            Constant::Text(bytes) => Some(ConstValue::Text(bytes)),
            Constant::Open => return self.open_value(expr.span()),
            Constant::Failed => return TypeRef::ERROR,
        };
        let Some(value) = value else {
            self.diags.emit(
                Diagnostic::error(codes::E093, "a generic argument cannot hold an address").label(
                    expr.span(),
                    true,
                    "an address is known only as the program runs",
                ),
            );
            return TypeRef::ERROR;
        };
        TypeRef::value(self.intern_value(want.id, value))
    }

    fn intern_value(&mut self, ty: TypeId, value: ConstValue) -> TypeId {
        let text = self.value_text(ty, &value);
        self.types.intern_value(ty, value, text)
    }

    /// A value worked out from a generic parameter, at `span` in a template:
    /// each instance has its own.
    pub(crate) fn open_value(&mut self, span: Span) -> TypeRef {
        // A declaration's types are resolved once, with no arguments.
        if self.env.args.is_empty() {
            self.lengths.open = Some(span);
        }
        let owner = self
            .env
            .params
            .first()
            .map_or(DefId(0), |param| param.owner);
        let index = OPEN_VALUES | span.lo.0;
        TypeRef::value(self.types.intern_param(owner, index, "…"))
    }

    /// The generic parameter at `index` of those in scope, read as a value at
    /// `span`.
    pub(crate) fn read_value_param(&mut self, index: usize, span: Span) -> HirExpr {
        self.record_semantic(span, SemanticKind::Constant);
        let known = self.scope_laid_out_value_type(index);
        let Some(ty) = known.filter(|ty| !ty.is_error()) else {
            // Reported at the declaration.
            return HirExpr::poison(span);
        };
        let arg = self.env.args.get(index).copied();
        let known = arg.and_then(|arg| match self.types.kind(arg.id) {
            TypeKind::Value { value, .. } => Some(value.clone()),
            _ => None,
        });
        match known {
            Some(value) => self.const_expr(ty, &value, span),
            None => HirExpr::new(ty, span, HirExprKind::Unanswered),
        }
    }

    /// An expression of the type `ty` that is `value`.
    fn const_expr(&mut self, ty: TypeRef, value: &ConstValue, span: Span) -> HirExpr {
        let kind = match value {
            ConstValue::Int(bits) => HirExprKind::Int(*bits),
            ConstValue::Float(bits) => {
                let width = self.float_format(ty.id);
                let Some(bits) = FloatBits::from_bits(width, *bits) else {
                    lilac_error::bug!(span, "a float argument of another width");
                };
                HirExprKind::Float(bits)
            }
            ConstValue::Text(bytes) => {
                let text = Builtin::ByteBuffer.value();
                let text = HirExpr::new(text, span, HirExprKind::Str(bytes.clone()));
                return self.coerce(text, ty, span);
            }
            ConstValue::Aggregate(values) => {
                let slots = if let TypeKind::Array { elem, .. } = self.types.kind(ty.id) {
                    vec![TypeRef::value(*elem); values.len()]
                } else {
                    let fields = self.fields_of(ty.id).unwrap_or_default();
                    fields.into_iter().map(|(_, ty)| ty).collect()
                };
                let fields = slots.into_iter().zip(values);
                let fields = fields.map(|(ty, value)| self.const_expr(ty, value, span));
                HirExprKind::Struct(fields.collect())
            }
            ConstValue::Variant(index, payload) => {
                let variants = self.variants_of(ty.id).unwrap_or_default();
                let slot = variants.get(*index as usize).and_then(|(_, slot)| *slot);
                let payload = slot
                    .zip(payload.as_deref())
                    .map(|(slot, value)| Box::new(self.const_expr(slot, value, span)));
                HirExprKind::Variant {
                    index: *index,
                    payload,
                }
            }
        };
        HirExpr::new(ty, span, kind)
    }

    /// The bytes of the text literal that `expr` is, itself or through
    /// constants.
    pub(crate) fn literal_text(&mut self, expr: &HirExpr) -> Option<Vec<u8>> {
        self.text_through(expr, &mut Vec::new())
    }

    /// [`Checker::literal_text`], through the constants `seen`: one that names itself is none.
    fn text_through(&mut self, expr: &HirExpr, seen: &mut Vec<DefId>) -> Option<Vec<u8>> {
        match &expr.kind {
            HirExprKind::Str(bytes) => Some(bytes.clone()),
            HirExprKind::Const(def)
                if !self.lengths.checking.contains(def) && !seen.contains(def) =>
            {
                seen.push(*def);
                self.ensure_const(*def);
                let value = self.out.consts.get(def).cloned()?;
                self.text_through(&value, seen)
            }
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                args,
                ..
            } if self.res.def(key.def).name == CONVERSION_HOOK => match args.as_slice() {
                [from] if from.ty.id == Builtin::ByteBuffer.id() => self.text_through(from, seen),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether what `expr` is hangs on a generic argument nobody has given.
    pub(crate) fn hangs_on_argument(&self, expr: &HirExpr) -> bool {
        let mut open = false;
        expr.walk(&mut |expr| {
            open |= self.types.contains_param(expr.ty.id)
                || match &expr.kind {
                    HirExprKind::Unanswered => true,
                    HirExprKind::SizeOf(ty) | HirExprKind::AlignOf(ty) => {
                        self.types.contains_param(ty.id)
                    }
                    HirExprKind::Call {
                        callee: HirCallee::Func(key),
                        ..
                    } => key.args.iter().any(|arg| self.types.contains_param(arg.id)),
                    _ => false,
                };
        });
        open
    }

    /// Whether `ty` is an integer: a bit type, or a structure of exactly one.
    pub(crate) fn is_integer(&self, ty: TypeRef) -> bool {
        self.integer_width(ty).is_some()
    }

    fn integer_width(&self, ty: TypeRef) -> Option<u32> {
        if ty.is_ref {
            return None;
        }
        if self.is_bit(ty.id) {
            return Some(self.bit_width(ty.id));
        }
        match self.fields_of(ty.id)?.as_slice() {
            [(_, field)] if !self.is_union(ty.id) => self.integer_width(*field),
            _ => None,
        }
    }

    /// `value`, of the type `ty`, as a program writes it.
    fn value_text(&mut self, ty: TypeId, value: &ConstValue) -> String {
        if self.condition_type() == Some(ty) {
            if let Some(name) = self.constant_named(ty, value) {
                return name;
            }
        }
        let width = self.integer_width(TypeRef::value(ty));
        if let Some((width, bits)) = width.zip(value.integer()) {
            // A type of numbers below zero can be negated.
            let is_signed = self.decls.hooks.taking(NEGATE_HOOK, 0, ty).next().is_some();
            let unused = u64::BITS - width;
            return if is_signed {
                ((bits << unused).cast_signed() >> unused).to_string()
            } else {
                bits.to_string()
            };
        }

        match value {
            ConstValue::Int(bits) => bits.to_string(),
            ConstValue::Float(bits) => float_text(self.float_format(ty), *bits),
            ConstValue::Text(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) => format!("{text:?}"),
                Err(_) => format!("\"{}\"", bytes.escape_ascii()),
            },
            ConstValue::Aggregate(values) => {
                let fields = self.fields_of(ty).unwrap_or_default();
                if let ([(_, slot)], [value @ ConstValue::Float(_)]) =
                    (fields.as_slice(), values.as_slice())
                {
                    return self.value_text(slot.id, value);
                }
                let fields = fields.into_iter().zip(values);
                let fields = fields.map(|((name, slot), value)| {
                    let value = self.value_text(slot.id, value);
                    format!("{name} = {value}")
                });
                let fields: Vec<String> = fields.collect();
                format!("{} {{ {} }}", self.show_id(ty), fields.join(", "))
            }
            ConstValue::Variant(index, payload) => {
                let variants = self.variants_of(ty).unwrap_or_default();
                let Some((name, slot)) = variants.get(*index as usize).cloned() else {
                    return format!(".{index}");
                };
                match slot.zip(payload.as_deref()) {
                    Some((slot, value)) => format!(".{name}({})", self.value_text(slot.id, value)),
                    None => format!(".{name}"),
                }
            }
        }
    }

    /// The constant beside the type `ty` that is `value` (`true`).
    fn constant_named(&mut self, ty: TypeId, value: &ConstValue) -> Option<String> {
        let (owner, _) = self.type_parts(ty)?;
        let ns = self.res.def(owner).ns;
        let beside: Vec<DefId> = self
            .res
            .ids()
            .filter(|id| {
                let def = self.res.def(*id);
                let is_constant = matches!(def.kind, lilac_resolve::DefKind::Const { .. });
                is_constant && def.ns == ns && def.parent.is_none()
            })
            .collect();
        for def in beside {
            if self.const_type(def).id != ty || self.lengths.checking.contains(&def) {
                continue;
            }
            self.ensure_const(def);
            let Some(constant) = self.out.consts.get(&def).cloned() else {
                continue;
            };
            let _ = self.check_used(&constant);
            let found = lilac_const::Evaluator::new(&*self).constant(&constant);
            if found.as_ref().and_then(const_value).as_ref() == Some(value) {
                return Some(self.res.def(def).name.clone());
            }
        }
        None
    }

    /// Checks the type of each value that a generic declaration takes: one
    /// with hooks (`E089`) is only right when a text literal makes it. Runs
    /// once hooks are bound.
    pub(crate) fn check_value_types(&mut self) {
        for id in self.checked_ids() {
            for position in 0..self.res.def(id).generic_types.len() {
                let Some(ty) = self.value_type(id, position).filter(|ty| !ty.is_error()) else {
                    continue;
                };
                let hooked = self.has_hooks(ty.id, &mut lilac_span::hash::HashMap::default());
                if !hooked || self.converts(Builtin::ByteBuffer.id(), ty.id) {
                    continue;
                }
                let def = self.res.def(id);
                let span = def.generic_types[position]
                    .as_ref()
                    .map_or(def.name_span, |ty| ty.span);
                let shown = self.show(ty);
                self.diags.emit(
                    Diagnostic::error(
                        codes::E089,
                        format!("a generic argument of type `{shown}` has RAII hooks"),
                    )
                    .label(span, true, "a generic argument is plain data")
                    .note("it is part of a type, so nothing copies or drops it"),
                );
            }
        }
    }
}

/// `value` as part of a type; `None` when it is or holds an address.
fn const_value(value: &Value) -> Option<ConstValue> {
    Some(match value {
        Value::Int(bits, _) => ConstValue::Int(*bits),
        Value::Float(bits) => ConstValue::Float(bits.to_bits()),
        Value::Aggregate(values) => {
            ConstValue::Aggregate(values.iter().map(const_value).collect::<Option<_>>()?)
        }
        Value::Variant(index, payload) => {
            let payload = match payload {
                Some(payload) => Some(Box::new(const_value(payload)?)),
                None => None,
            };
            ConstValue::Variant(*index, payload)
        }
        Value::Func(_) | Value::Global(_) => return None,
    })
}

/// The float with the pattern `bits`, in the fewest digits that say which it
/// is.
fn float_text(width: FloatWidth, bits: u128) -> String {
    match (width, u32::try_from(bits), u64::try_from(bits)) {
        (FloatWidth::W32, Ok(bits), _) if !f32::from_bits(bits).is_nan() => {
            format!("{:?}", f32::from_bits(bits))
        }
        (FloatWidth::W64, _, Ok(bits)) if !f64::from_bits(bits).is_nan() => {
            format!("{:?}", f64::from_bits(bits))
        }
        _ => format!("{bits:#x}"),
    }
}
