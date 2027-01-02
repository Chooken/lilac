//! An array's length (`@array(T, N)`), and the other numbers the compiler has
//! to know (a vector's length, a shuffle's lanes): a literal, or any constant
//! expression (`@array(Int, WIDTH * HEIGHT)`).
//!
//! A length is needed while the type holding it is resolved, before the
//! program's constants and functions are checked, so what one uses is
//! checked here, on demand. It also needs the hooks its operators and
//! conversions call, so a hook or an alias over a type with such a length is
//! resolved after every other hook is known ([`Checker::needs_length`]).

use lilac_ast::{Expr, FuncDecl, Type as AstType, TypeShape};
use lilac_const::{ConstantPanic, Evaluator, Value};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::{FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind, SemanticKind};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::HashSet;
use lilac_span::Span;
use lilac_ty::{Builtin, Length, TypeRef};

use crate::body::FnCx;
use crate::expr::tail_span;
use crate::literals::{integer_magnitude, is_foldable_literal};
use crate::sigs::NEGATE_HOOK;
use crate::{Checker, State};

impl Checker<'_> {
    /// The length `len` spells, from 1 to `u32::MAX` (LLVM's array limit), or
    /// the generic parameter that says it; `None` after an error.
    pub(crate) fn array_length(&mut self, len: &Expr) -> Option<Length> {
        if let Expr::Ident(name, span) = len {
            let index = self.value_param(name).filter(|_| !self.is_local(name));
            if let Some(index) = index {
                let ty = self.scope_laid_out_value_type(index)?;
                self.record_semantic(*span, SemanticKind::Constant);
                if !ty.is_error() && !self.is_integer(ty) {
                    self.not_an_integer(ty, *span);
                    return None;
                }
                return (!ty.is_error()).then(|| Length::Param(self.env_param(index).id));
            }
        }
        match self.constant_number(len) {
            Number::Known(number) => {
                let number = self.length_in_range(number, len.span())?;
                Some(Length::Known(number))
            }
            Number::Open => Some(Length::Param(self.open_value(len.span()).id)),
            Number::Failed => None,
        }
    }

    /// How many lanes `len` says a vector has, which is the same for every
    /// instance of a generic; `None` after an error.
    pub(crate) fn vector_length(&mut self, len: &Expr) -> Option<u64> {
        let number = self.settled_number(len)?;
        self.length_in_range(number, len.span())
    }

    /// The lane `lane` names in a `@vector_shuffle` of `count` lanes in all;
    /// `None` after an error.
    pub(crate) fn lane_number(&mut self, lane: &Expr, count: u64) -> Option<u64> {
        let number = self.settled_number(lane)?;
        if let Some(lane) = number.filter(|lane| *lane < u128::from(count)) {
            return u64::try_from(lane).ok();
        }
        self.diags.emit(
            Diagnostic::error(
                codes::E060,
                format!("the two vectors have {count} lanes, numbered from 0"),
            )
            .label(lane.span(), true, "no such lane"),
        );
        None
    }

    /// The integer `len` spells (`Some(None)` for a literal too large), which
    /// may hang on no generic argument; `None` after an error.
    #[allow(clippy::option_option)]
    fn settled_number(&mut self, len: &Expr) -> Option<Option<u128>> {
        match self.constant_number(len) {
            Number::Known(number) => Some(number),
            Number::Failed => None,
            Number::Open => {
                self.not_constant(len.span(), None, Place::Length);
                None
            }
        }
    }

    /// The integer `len` spells. One that hangs on nothing generic is worked
    /// out once, and so is an error.
    fn constant_number(&mut self, len: &Expr) -> Number {
        if let Expr::Number(text, _) = len {
            return Number::Known(integer_magnitude(text));
        }
        let span = len.span();
        if let Some(known) = self.lengths.known.get(&span) {
            return known.map_or(Number::Failed, |known| Number::Known(Some(known.into())));
        }
        let number = self.computed_number(len);
        match number {
            Number::Known(known) if self.env.params.is_empty() => {
                let known = known.and_then(|known| u64::try_from(known).ok());
                self.lengths.known.insert(span, known);
            }
            Number::Failed => {
                self.lengths.known.insert(span, None);
            }
            _ => {}
        }
        number
    }

    fn length_in_range(&mut self, len: Option<u128>, span: Span) -> Option<u64> {
        let len = len.filter(|len| is_array_length(*len));
        if len.is_none() {
            self.diags.emit(Self::bad_length(span));
        }
        len.and_then(|len| u64::try_from(len).ok())
    }

    /// `E060` for a length at `span` that no array has.
    pub(crate) fn bad_length(span: Span) -> Diagnostic {
        Diagnostic::error(codes::E060, "an array length must be from 1 to 0xffffffff").label(
            span,
            true,
            "not a valid length",
        )
    }

    fn computed_number(&mut self, len: &Expr) -> Number {
        let (value, ty) = match self.constant_of(len, None, Place::Length) {
            Constant::Known(value, ty) => (value, ty),
            Constant::Open => return Number::Open,
            Constant::Failed => return Number::Failed,
            Constant::Text(_) => {
                self.not_an_integer(Builtin::ByteBuffer.value(), len.span());
                return Number::Failed;
            }
        };
        if let Some(bits) = integer(&value) {
            return Number::Known(Some(bits.into()));
        }
        self.not_an_integer(ty, len.span());
        Number::Failed
    }

    fn not_an_integer(&mut self, found: TypeRef, span: Span) {
        let found = self.show(found);
        self.diags.emit(
            Diagnostic::error(
                codes::E010,
                format!("mismatched types: expected an integer, found `{found}`"),
            )
            .label(span, true, "an array length is an integer"),
        );
    }

    /// The constant `expr` spells, which `place` needs, of the type `want`
    /// where there is one.
    pub(crate) fn constant_of(
        &mut self,
        expr: &Expr,
        want: Option<TypeRef>,
        place: Place,
    ) -> Constant {
        let span = expr.span();
        if let Some((name, at)) = self.local_in(expr) {
            self.diags.emit(
                Diagnostic::error(codes::E093, place.must_be_constant())
                    .label(
                        at,
                        true,
                        format!("`{name}` has a value only when the program runs"),
                    )
                    .help(place.use_a_constant()),
            );
            return Constant::Failed;
        }
        // One has a value only while the program runs, whatever its type is. That may need this one.
        if let Some(global) = self.global_named(expr) {
            self.record_use(tail_span(span, &self.res.def(global).name), global);
            self.not_constant(span, None, place);
            return Constant::Failed;
        }
        let errors = self.diags.error_count();
        // A type being laid out is no part of what the value uses.
        let stack = std::mem::take(&mut self.layouts.type_stack);
        let deferred = std::mem::take(&mut self.layouts.deferred_refs);
        let undecided = std::mem::take(&mut self.layouts.undecided_hooks);
        let mut fcx = FnCx::new(Span::dummy());
        let mut hir = self.check_expr(&mut fcx, expr, want.map(|ty| ty.id));
        let text = self.literal_text(&hir);
        if let Some(want) = want {
            hir = self.coerce(hir, want, span);
        }
        let open = self.hangs_on_argument(&hir);
        let cycle = if open { None } else { self.check_used(&hir) };
        self.layouts.type_stack = stack;
        self.layouts.deferred_refs = deferred;
        self.layouts.undecided_hooks.extend(undecided);
        if let Some(def) = self.lengths.circle.take() {
            let name = self.res.def(def).name.clone();
            let _ = self.length_cycle(&name, span);
            return Constant::Failed;
        }
        if hir.ty.is_error() || self.diags.error_count() > errors {
            return Constant::Failed;
        }
        if let Some(cycle) = cycle {
            let name = self.res.def(cycle).name.clone();
            let _ = self.length_cycle(&name, span);
            return Constant::Failed;
        }
        if let Some(text) = text {
            return Constant::Text(text);
        }
        if open {
            return Constant::Open;
        }

        match Evaluator::for_types(&*self).constant_or_panic(&hir) {
            Ok(value) => Constant::Known(value, hir.ty),
            // Its mistake was reported, maybe for somebody else who uses it.
            Err(None) if self.uses_mistake(&hir) => Constant::Failed,
            Err(panic) => {
                self.not_constant(hir.span, panic.as_ref(), place);
                Constant::Failed
            }
        }
    }

    /// `E093` at `span`, inside an array length: `name`, a definition or a
    /// type, cannot be known before the length is.
    pub(crate) fn length_cycle(&mut self, name: &str, span: Span) -> ErrorGuaranteed {
        self.diags.emit(
            Diagnostic::error(codes::E093, "an array length needs itself to be known").label(
                span,
                true,
                format!("`{name}` depends on this length"),
            ),
        )
    }

    /// What is at `span` has no value, or panics.
    fn not_constant(&mut self, span: Span, panic: Option<&ConstantPanic>, place: Place) {
        let diagnostic = match panic {
            Some(panic) => {
                Diagnostic::error(codes::E085, panic.message()).label(span, true, panic.label())
            }
            None => Diagnostic::error(codes::E093, place.must_be_constant())
                .label(span, true, "not a constant expression")
                .help("use literals, constants, and `=>` functions of them"),
        };
        self.diags.emit(diagnostic);
    }

    /// Whether the body being checked has declared a local named `name`.
    pub(crate) fn is_local(&self, name: &str) -> bool {
        self.lengths.body_locals.contains(name)
    }

    /// The local of the body being checked that `len` names, if any.
    fn local_in(&self, len: &Expr) -> Option<(String, Span)> {
        match len {
            Expr::Ident(name, span) => self
                .lengths
                .body_locals
                .contains(name)
                .then(|| (name.clone(), *span)),
            Expr::Member { obj, .. } => self.local_in(obj),
            Expr::BinOp { lhs, rhs, .. } => self.local_in(lhs).or_else(|| self.local_in(rhs)),
            Expr::Cast(value, ..) => self.local_in(value),
            Expr::Call { callee, args, .. } => self
                .local_in(callee)
                .or_else(|| args.iter().find_map(|arg| self.local_in(arg))),
            _ => None,
        }
    }

    /// Checks every constant and `=>` function the value of `expr` uses, at
    /// any depth. Returns one that is being checked already: it needs the
    /// length to be known first.
    pub(crate) fn check_used(&mut self, expr: &HirExpr) -> Option<DefId> {
        let mut seen = HashSet::default();
        let mut compared = HashSet::default();
        let mut uses = Vec::new();
        collect_uses(expr, &mut uses);
        while let Some(used) = uses.pop() {
            match used {
                Use::Parts(ty) => {
                    for part in self.parts_of(ty) {
                        if part.is_ref || !compared.insert(part.id) {
                            continue;
                        }
                        if let Some(hook) = self.out.equality.get(&part.id) {
                            uses.push(Use::Func(hook.key.clone()));
                            uses.extend(hook.condition.clone().map(Use::Func));
                        } else {
                            uses.push(Use::Parts(part));
                        }
                    }
                }
                Use::Const(def) => {
                    if !seen.insert(FuncKey::plain(def)) {
                        continue;
                    }
                    if self.lengths.checking.contains(&def) {
                        return Some(def);
                    }
                    self.ensure_const(def);
                    if let Some(value) = self.out.consts.get(&def) {
                        collect_uses(value, &mut uses);
                    }
                }
                Use::Func(key) => {
                    let inline = (self.res.def(key.def).func()).is_some_and(|decl| {
                        matches!(decl.body, Some(lilac_ast::FuncBody::Inline(_)))
                    });
                    if !inline || !seen.insert(key.clone()) {
                        continue;
                    }
                    if self.lengths.checking.contains(&key.def) {
                        return Some(key.def);
                    }
                    if matches!(self.work.instances.get(&key), Some(instance) if instance.state == State::Queued)
                    {
                        self.check_instance(&key);
                    }
                    self.decide_early(&key);
                    let func = self
                        .work
                        .func_index
                        .get(&key)
                        .map(|index| &self.out.funcs[*index]);
                    if let Some(body) = func.and_then(|func| func.body.as_ref()) {
                        collect_block_uses(body, &mut uses);
                    }
                }
            }
        }
        None
    }

    /// Whether a constant that the value of `expr` uses, at any depth, has a mistake in it.
    fn uses_mistake(&self, expr: &HirExpr) -> bool {
        let mut seen = HashSet::default();
        let mut waiting = vec![expr];
        while let Some(expr) = waiting.pop() {
            let mut is_wrong = false;
            expr.walk(&mut |expr| match &expr.kind {
                HirExprKind::Poison => is_wrong = true,
                HirExprKind::Const(def) if seen.insert(*def) => {
                    is_wrong |= expr.ty.is_error();
                    waiting.extend(self.out.consts.get(def));
                }
                _ => {}
            });
            if is_wrong {
                return true;
            }
        }
        false
    }

    /// The types whose syntax holds a computed length, directly or through
    /// another such type, by the last name of their path. Two types of one
    /// name count as one: being listed only moves a hook later.
    pub(crate) fn computed_length_types(&self) -> HashSet<String> {
        // One that takes a value needs what the value does.
        let mut late: HashSet<String> = self
            .res
            .ids()
            .map(|id| self.res.def(id))
            .filter(|def| def.is_type() || matches!(def.kind, DefKind::Alias(_)))
            .filter(|def| def.generic_types.iter().any(Option::is_some))
            .map(|def| def.name.clone())
            .collect();
        loop {
            let before = late.len();
            for id in self.res.ids() {
                let def = self.res.def(id);
                let (name, ty) = match &def.kind {
                    DefKind::Field(ty)
                    | DefKind::Variant {
                        payload: Some(ty), ..
                    } => {
                        let Some(parent) = def.parent else { continue };
                        (&self.res.def(parent).name, ty)
                    }
                    DefKind::Alias(ty) => (&def.name, ty),
                    _ => continue,
                };
                if !late.contains(name) && needs_length(ty, &late) {
                    late.insert(name.clone());
                }
            }
            if late.len() == before {
                return late;
            }
        }
    }

    /// Whether the signature or the owner of the hook `def` holds one of the
    /// `late` types, or a computed length itself.
    pub(crate) fn needs_length(&self, def: DefId, late: &HashSet<String>) -> bool {
        let data = self.res.def(def);
        let owner = data.parent.map(|parent| &self.res.def(parent).name);
        owner.is_some_and(|owner| late.contains(owner))
            || data.func().is_some_and(|decl| signature_needs(decl, late))
    }
}

fn signature_needs(decl: &FuncDecl, late: &HashSet<String>) -> bool {
    let slots = decl.params.iter().chain(&decl.returns);
    slots
        .chain(decl.failures.iter().flatten())
        .any(|slot| needs_length(&slot.ty, late))
}

/// Whether `ty` is written with a computed array length, or a `late` type.
pub(crate) fn needs_length(ty: &AstType, late: &HashSet<String>) -> bool {
    match &ty.shape {
        TypeShape::Array { element, len } | TypeShape::Vector { element, len } => {
            !is_written_number(len) || needs_length(element, late)
        }
        TypeShape::Named { name, args } => {
            let last = name.rsplit('.').next().unwrap_or(name);
            late.contains(last) || args.iter().any(|arg| needs_length(arg, late))
        }
        TypeShape::Function(func) => func
            .params
            .iter()
            .chain(&func.returns)
            .chain(func.failures.iter().flatten())
            .any(|slot| needs_length(&slot.ty, late)),
        TypeShape::FormatArgs { writer } => needs_length(writer, late),
        TypeShape::Value(_) => true,
        TypeShape::SelfType | TypeShape::Omitted | TypeShape::Error => false,
    }
}

/// Whether `len` is known from itself alone: literals, and what is calculated with them.
fn is_written_number(len: &Expr) -> bool {
    match len {
        // `-5`.
        Expr::Call { callee, args, .. } => {
            matches!(&**callee, Expr::Ident(name, _) if name == NEGATE_HOOK)
                && matches!(args.as_slice(), [Expr::Number(..)])
        }
        _ => is_foldable_literal(len),
    }
}

/// Whether an array may have `len` elements.
pub(crate) fn is_array_length(len: u128) -> bool {
    (1..=u32::MAX.into()).contains(&len)
}

/// Where a constant is needed.
#[derive(Clone, Copy)]
pub(crate) enum Place {
    /// An array's length, or a number like it.
    Length,
    /// A generic argument.
    Argument,
}

impl Place {
    fn must_be_constant(self) -> &'static str {
        match self {
            Self::Length => "an array length must be constant",
            Self::Argument => "a generic argument must be constant",
        }
    }

    fn use_a_constant(self) -> &'static str {
        match self {
            Self::Length => {
                "an array's length is part of its type: use a constant (`SIZE: @bit32 => 16`)"
            }
            Self::Argument => {
                "a generic argument is part of a type: use a constant (`SIZE: @bit32 => 16`)"
            }
        }
    }
}

/// What a constant expression is.
pub(crate) enum Constant {
    /// This value, of this type.
    Known(Value, TypeRef),
    /// A text literal.
    Text(Vec<u8>),
    /// It hangs on a generic argument, in a template.
    Open,
    /// An error, reported.
    Failed,
}

/// [`Constant`], for an integer (`Known(None)` is a literal too large).
#[derive(Clone, Copy)]
enum Number {
    Known(Option<u128>),
    Open,
    Failed,
}

/// A definition a value may be computed from.
enum Use {
    Const(DefId),
    Func(FuncKey),
    /// A type that is compared part by part, so by the `@eql` of each part that has one.
    Parts(TypeRef),
}

fn collect_uses(expr: &HirExpr, uses: &mut Vec<Use>) {
    expr.walk(&mut |expr| push_use(expr, uses));
}

fn collect_block_uses(block: &HirBlock, uses: &mut Vec<Use>) {
    block.walk_exprs(&mut |expr| push_use(expr, uses));
}

fn push_use(expr: &HirExpr, uses: &mut Vec<Use>) {
    match &expr.kind {
        HirExprKind::Const(def) => uses.push(Use::Const(*def)),
        HirExprKind::Call {
            callee: HirCallee::Func(key),
            ..
        } => uses.push(Use::Func(key.clone())),
        HirExprKind::PartsEq(left, _) => uses.push(Use::Parts(left.ty)),
        _ => {}
    }
}

/// The bits of an integer constant: a bit type's, or a structure's holding
/// exactly one (`Int`).
fn integer(value: &Value) -> Option<u64> {
    match value {
        Value::Int(bits, _) => Some(*bits),
        Value::Aggregate(fields) => match fields.as_slice() {
            [field] => integer(field),
            _ => None,
        },
        _ => None,
    }
}
