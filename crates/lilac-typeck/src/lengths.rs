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
use lilac_hir::{FuncKey, HirBlock, HirCallee, HirExpr, HirExprKind};
use lilac_resolve::{DefId, DefKind};
use lilac_span::hash::HashSet;
use lilac_span::Span;

use crate::body::FnCx;
use crate::literals::integer_magnitude;
use crate::{Checker, Env, State};

impl Checker<'_> {
    /// The length `len` spells, from 1 to `u32::MAX` (LLVM's array limit);
    /// `None` after an error. Each is worked out once.
    pub(crate) fn array_length(&mut self, len: &Expr) -> Option<u64> {
        let number = self.constant_number(len)?;
        self.length_in_range(number, len.span())
    }

    /// The lane `lane` names in a `@vector_shuffle` of `count` lanes in all;
    /// `None` after an error.
    pub(crate) fn lane_number(&mut self, lane: &Expr, count: u64) -> Option<u64> {
        let number = self.constant_number(lane)?;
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

    /// The integer `len` spells (`Some(None)` for a literal too large);
    /// `None` after an error. Each is worked out once.
    #[allow(clippy::option_option)]
    fn constant_number(&mut self, len: &Expr) -> Option<Option<u128>> {
        if let Expr::Number(text, _) = len {
            return Some(integer_magnitude(text));
        }
        let span = len.span();
        if let Some(known) = self.lengths.known.get(&span) {
            return known.map(|known| Some(known.into()));
        }
        let known = self.computed_number(len);
        self.lengths.known.insert(span, known);
        known.map(|known| Some(known.into()))
    }

    fn length_in_range(&mut self, len: Option<u128>, span: Span) -> Option<u64> {
        let len = len
            .and_then(|len| u32::try_from(len).ok())
            .filter(|len| *len > 0);
        if len.is_none() {
            self.diags.emit(
                Diagnostic::error(codes::E060, "an array length must be from 1 to 0xffffffff")
                    .label(span, true, "not a valid length"),
            );
        }
        len.map(u64::from)
    }

    fn computed_number(&mut self, len: &Expr) -> Option<u64> {
        let span = len.span();
        if let Some((name, at)) = self.local_in(len) {
            self.diags.emit(
                Diagnostic::error(codes::E093, "an array length must be constant")
                    .label(at, true, format!("`{name}` has a value only when the program runs"))
                    .help("an array's length is part of its type: use a constant (`SIZE: @bit32 => 16`)"),
            );
            return None;
        }
        let errors = self.diags.error_count();
        // A type being laid out is no part of what the length uses.
        let stack = std::mem::take(&mut self.layouts.type_stack);
        let deferred = std::mem::take(&mut self.layouts.deferred_refs);
        // The length is the same for every instance, so a generic parameter
        // in scope stays abstract.
        let env = Env {
            args: Vec::new(),
            ..self.env.clone()
        };
        let hir = self.with_env(env, |c| {
            let mut fcx = FnCx::new(Span::dummy());
            c.check_expr(&mut fcx, len, None)
        });
        let cycle = self.check_used(&hir);
        self.layouts.type_stack = stack;
        self.layouts.deferred_refs = deferred;
        if hir.ty.is_error() || self.diags.error_count() > errors {
            return None;
        }
        if let Some(cycle) = cycle {
            let name = self.res.def(cycle).name.clone();
            let _ = self.length_cycle(&name, span);
            return None;
        }
        let value = match Evaluator::new(&*self).constant_or_panic(&hir) {
            Ok(value) => value,
            Err(panic) => {
                self.not_constant(&hir, panic.as_ref());
                return None;
            }
        };
        if let Some(bits) = integer(&value) {
            return Some(bits);
        }
        let found = self.show(hir.ty);
        self.diags.emit(
            Diagnostic::error(
                codes::E010,
                format!("mismatched types: expected an integer, found `{found}`"),
            )
            .label(span, true, "an array length is an integer"),
        );
        None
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

    /// The length `hir` has no value, or panics.
    fn not_constant(&mut self, hir: &HirExpr, panic: Option<&ConstantPanic>) {
        let diagnostic = match panic {
            Some(panic) => {
                Diagnostic::error(codes::E085, panic.message()).label(hir.span, true, panic.label())
            }
            None => Diagnostic::error(codes::E093, "an array length must be constant")
                .label(hir.span, true, "not a constant expression")
                .help("use literals, constants, and `=>` functions of them"),
        };
        self.diags.emit(diagnostic);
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
        let mut uses = Vec::new();
        collect_uses(expr, &mut uses);
        while let Some(used) = uses.pop() {
            match used {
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

    /// The types whose syntax holds a computed length, directly or through
    /// another such type, by the last name of their path. Two types of one
    /// name count as one: being listed only moves a hook later.
    pub(crate) fn computed_length_types(&self) -> HashSet<String> {
        let mut late: HashSet<String> = HashSet::default();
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
            !matches!(**len, Expr::Number(..)) || needs_length(element, late)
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
        TypeShape::SelfType | TypeShape::Omitted | TypeShape::Error => false,
    }
}

/// A definition a value may be computed from.
enum Use {
    Const(DefId),
    Func(FuncKey),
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
