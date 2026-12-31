//! The reflection tests: `@has_field`, `@has_method`, `@has_function`,
//! `@has_constant`, `@has_variant`, `@has_hook`, `@is_copyable`,
//! `@compares_bits`, `@copies_bits` and `@is_same`. Each
//! answers by the lookup a use would take and folds to a `@bit8` literal
//! per instance (like `@needs_drop`); a template whose answer depends on
//! its arguments holds `HirExprKind::Unanswered`. A false test is silent:
//! a missing member, one of another type, a private one or a generic one
//! is `0x0`, never an error.
//!
//! Where a member test holds (`docs/reflection-plan.md`, "Where a test
//! holds") and is not known true, typeck **assumes** the member: a use
//! of it checks against a stand-in of the stated type
//! (`HirExprKind::Assumed`, `HirCallee::Assumed`; a variant's tag is
//! `HirExprKind::AssumedVariant` and `HirPattern::Assumed`; a hook is a
//! `HirCallee::Assumed` that operators, `-`, `@hook(...)` calls, holes
//! and conversions find through [`Checker::find_hook`]), so every arm
//! is checked in every instance. A condition's [`Facts`] say what it proves
//! where it is true and where it is false; `if`, `and` and `or` push them
//! over the code they guard ([`Checker::assume`]: a hook's on
//! [`Assumed::hooks`], the rest on [`FnCx::assumed`]). Lowering compiles only
//! the arm a known condition picks (`Lower::outcome`), so it never meets
//! a stand-in. An `@is_copyable(T)` test not known true is noted in
//! [`HirExpr::copy_test`], and the ownership pass assumes `T` copies
//! where it holds (`places::copy_facts`).

use lilac_ast::{BinOp, Expr, FuncBody, TypeShape};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{HirBlock, HirCallee, HirExpr, HirExprKind, ValueSite};
use lilac_resolve::{DefId, DefKind};
use lilac_span::Span;
use lilac_ty::{Builtin, FuncSig, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::expr::Receiver;
use crate::sigs::is_operator_hook;
use crate::Checker;

/// A member a test assumes where it holds and is not known true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Assumption {
    /// The tested type, through a reference (a hook's: its stated type).
    pub owner: TypeId,
    /// The member's name (a hook's, `@` included).
    pub name: String,
    /// The test: `@has_field`, `@has_method`, `@has_function`,
    /// `@has_constant`, `@has_variant`, `@has_hook`, or `@is_copyable` (in
    /// the ownership pass only).
    pub test: Intrinsic,
    /// The stated type (a function type for the function and hook tests,
    /// the payload's for `@has_variant`); `None` only for a variant with
    /// no payload.
    pub ty: Option<TypeRef>,
}

impl Assumption {
    /// That `ty` copies, which an `@is_copyable` test of it proves.
    pub(crate) fn copyable(ty: TypeId) -> Self {
        Self {
            owner: ty,
            name: String::new(),
            test: Intrinsic::IsCopyable,
            ty: Some(TypeRef::value(ty)),
        }
    }

    /// What holds where a test that is true would have to be false: no code
    /// is there for these types. Nothing looks it up; it only rules out.
    fn never() -> Self {
        Self {
            owner: Builtin::Bit8.id(),
            name: String::new(),
            test: Intrinsic::SeesAllFields,
            ty: None,
        }
    }

    /// The stated type of a member test's member, which always has one.
    fn stated(&self, span: Span) -> TypeRef {
        match self.ty {
            Some(ty) => ty,
            None => lilac_error::bug!(span, "a member assumed with no type"),
        }
    }
}

/// What a condition proves: the assumptions that hold where it is true
/// and where it is false.
#[derive(Clone, Debug, Default)]
pub(crate) struct Facts {
    pub when_true: Vec<Assumption>,
    pub when_false: Vec<Assumption>,
}

impl Facts {
    /// What `not` of the condition proves.
    pub(crate) fn flipped(self) -> Self {
        Self {
            when_true: self.when_false,
            when_false: self.when_true,
        }
    }

    /// What holds after an `if` of the condition: what one side needs, when
    /// the other never gets there.
    pub(crate) fn after(self, then: &HirBlock, els: &HirBlock) -> Vec<Assumption> {
        match (then.never_finishes(), els.never_finishes()) {
            (true, false) => self.when_false,
            (false, true) => self.when_true,
            _ => Vec::new(),
        }
    }

    /// What `a and b` proves: true, both sides held; false, only what
    /// either side's falsity proves alike.
    pub(crate) fn both(self, right: Self) -> Self {
        Self {
            when_true: [self.when_true, right.when_true].concat(),
            when_false: common(self.when_false, &right.when_false),
        }
    }

    /// What `a or b` proves, the reverse of [`Facts::both`].
    pub(crate) fn either(self, right: Self) -> Self {
        self.flipped().both(right.flipped()).flipped()
    }
}

/// The assumptions in both lists.
fn common(left: Vec<Assumption>, right: &[Assumption]) -> Vec<Assumption> {
    left.into_iter().filter(|a| right.contains(a)).collect()
}

/// Whether `expr` is itself (not one inside it) a test whose answer the
/// code it guards may assume: a member's, a hook's, a thread or a copy test.
pub(crate) fn is_member_test(expr: &Expr) -> bool {
    let Expr::Call { callee, .. } = expr else {
        return false;
    };
    let Expr::Ident(name, _) = &**callee else {
        return false;
    };
    matches!(
        Intrinsic::lookup(name),
        Some(
            Intrinsic::HasField
                | Intrinsic::HasMethod
                | Intrinsic::HasFunction
                | Intrinsic::HasConstant
                | Intrinsic::HasVariant
                | Intrinsic::HasHook
                | Intrinsic::IsSendable
                | Intrinsic::IsShareable
                | Intrinsic::IsCopyable
                | Intrinsic::SeesAllFields
        )
    )
}

/// Whether `expr` compares `@variant_count(T)` with something, which asks
/// whether `T` is an either: what is only for the other kind of type is ruled
/// out.
fn counts_variants(expr: &Expr) -> bool {
    let is_count = |side: &Expr| {
        let Expr::Call { callee, .. } = side else {
            return false;
        };
        matches!(&**callee, Expr::Ident(name, _)
            if Intrinsic::lookup(name) == Some(Intrinsic::VariantCount))
    };
    matches!(expr, Expr::BinOp { lhs, op: BinOp::EqEq | BinOp::NotEq, rhs, .. }
        if is_count(lhs) || is_count(rhs))
}

/// Whether two numbers are the same, or not the same, when `cond` asks that.
fn is_so(cond: &HirExpr) -> Option<bool> {
    match &cond.kind {
        HirExprKind::Not(inner) => is_so(inner).map(|is_so| !is_so),
        HirExprKind::Eq(left, right) => match (&left.kind, &right.kind) {
            (HirExprKind::Int(left), HirExprKind::Int(right)) => Some(left == right),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a test may be in `body` for the code after a call to rely on:
/// itself, under `not`, `and` or `or`, or in a call that takes nothing.
fn may_name_test(body: &Expr) -> bool {
    match body {
        Expr::Not { value, .. } => may_name_test(value),
        Expr::BinOp {
            lhs,
            op: BinOp::And | BinOp::Or,
            rhs,
            ..
        } => may_name_test(lhs) || may_name_test(rhs),
        Expr::Call { args, .. } => args.is_empty() || is_member_test(body),
        _ => false,
    }
}

/// Whether an operator on the `stated` operands finds a hook that takes
/// `found` ([`Checker::operator_hook`]): it passes each by value or by
/// reference, whichever the hook takes, and one it may change only where the
/// operand is not `readonly`.
fn operands_fit(found: &[TypeRef], stated: &[TypeRef]) -> bool {
    found.len() == stated.len()
        && found.iter().zip(stated).all(|(found, stated)| {
            let changes = found.is_ref && !found.is_readonly;
            found.id == stated.id
                && (found.is_ref || !stated.is_ref || stated.is_readonly)
                && !(changes && stated.is_readonly)
        })
}

/// The stand-in field `base.name` for `assumed`: a place of the stated
/// type. `base` is the object, through any reference.
pub(crate) fn stand_in_field(assumed: Assumption, base: HirExpr, span: Span) -> HirExpr {
    HirExpr::new(
        assumed.stated(span),
        span,
        HirExprKind::Assumed {
            base: Some(Box::new(base)),
            name: assumed.name,
        },
    )
}

/// Where some facts start to hold: what [`Checker::unassume`] restores.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    members: usize,
    hooks: usize,
    ruled_out: usize,
}

impl FnCx {
    /// The `@has_field` assumed of `name` on the object `base` (through
    /// any reference), if any.
    pub(crate) fn assumed_field(&self, base: &HirExpr, name: &str) -> Option<Assumption> {
        self.assumption(base.ty.id, name, Intrinsic::HasField)
    }

    /// `Type.NAME` where a `@has_constant` is assumed: the stand-in
    /// constant, a value of the stated type.
    pub(crate) fn assumed_constant(
        &self,
        receiver: Receiver,
        name: &str,
        span: Span,
    ) -> Option<HirExpr> {
        let Receiver::Type(ty) = receiver else {
            return None;
        };
        let assumed = self
            .assumption(ty.id, name, Intrinsic::HasConstant)
            .filter(|_| !ty.is_ref)?;
        Some(HirExpr::new(
            assumed.stated(span),
            span,
            HirExprKind::Assumed {
                base: None,
                name: assumed.name,
            },
        ))
    }

    /// The innermost assumption of `name` on `owner` by `test`.
    pub(crate) fn assumption(
        &self,
        owner: TypeId,
        name: &str,
        test: Intrinsic,
    ) -> Option<Assumption> {
        self.assumed
            .iter()
            .rev()
            .find(|a| a.owner == owner && a.name == name && a.test == test)
            .cloned()
    }
}

impl Checker<'_> {
    /// Assumes `facts` over the code checked next: a hook's on
    /// [`Assumed::hooks`], the rest on [`FnCx::assumed`].
    pub(crate) fn assume(&mut self, fcx: &mut FnCx, facts: &[Assumption]) -> Mark {
        let mark = Mark {
            members: fcx.assumed.len(),
            hooks: self.assumed.hooks.len(),
            ruled_out: self.assumed.ruled_out,
        };
        for fact in facts {
            if self.is_false(fact) {
                self.assumed.ruled_out += 1;
            }
            if fact.test == Intrinsic::HasHook {
                self.assumed.hooks.push(fact.clone());
            } else {
                fcx.assumed.push(fact.clone());
            }
        }
        mark
    }

    /// Ends the facts assumed since `mark`.
    pub(crate) fn unassume(&mut self, fcx: &mut FnCx, mark: Mark) {
        fcx.assumed.truncate(mark.members);
        self.assumed.hooks.truncate(mark.hooks);
        self.assumed.ruled_out = mark.ruled_out;
    }

    /// Whether a fact assumed since `mark` is false of the types here.
    pub(crate) fn is_ruled_out_since(&self, mark: Mark) -> bool {
        self.assumed.ruled_out > mark.ruled_out
    }

    /// Whether the code being checked is an instance's behind a test that rules
    /// it out for its types, so that what depends on them is left alone.
    pub(crate) fn is_left_out(&self) -> bool {
        self.assumed.ruled_out > 0 && !self.env.args.is_empty()
    }

    /// Whether `fact` does not hold: one that does is never assumed, so only a
    /// type parameter leaves it open.
    fn is_false(&self, fact: &Assumption) -> bool {
        let stated = fact.ty.map(|ty| ty.id);
        ![Some(fact.owner), stated]
            .into_iter()
            .flatten()
            .any(|ty| self.types.contains_param(ty))
    }

    /// The hook `name` whose first parameter is a `first`, by value or by
    /// reference, and whose signature `matches`: a stand-in a `@has_hook`
    /// assumes first, else a real overload, used at `span`.
    pub(crate) fn find_hook(
        &mut self,
        name: &str,
        first: TypeId,
        span: Span,
        matches: impl Fn(&FuncSig) -> bool,
    ) -> Option<(HirCallee, FuncSig)> {
        for (callee, mut sig) in self.stand_in_hooks(name) {
            if is_operator_hook(name) {
                // An operator borrows what its hook only reads, and nothing
                // says this one takes its operands.
                for param in sig.params.iter_mut().filter(|param| !param.is_ref) {
                    *param = TypeRef::readonly(param.id);
                }
            }
            if matches(&sig) {
                return Some((callee, sig));
            }
        }
        let real = self
            .decls
            .hooks
            .taking(name, 0, first)
            .find(|hook| matches(&hook.sig));
        let hook = real?.clone();
        self.use_hook(&hook.key, span);
        Some((HirCallee::Func(hook.key), hook.sig))
    }

    /// The stand-in hooks named `name` assumed here, innermost first.
    pub(crate) fn stand_in_hooks(&self, name: &str) -> Vec<(HirCallee, FuncSig)> {
        let stand_in = |assumed: &Assumption| {
            let ty = assumed.ty?;
            let TypeKind::Func {
                params, returns, ..
            } = self.types.kind(ty.id)
            else {
                return None;
            };
            let callee = HirCallee::Assumed {
                name: assumed.name.clone(),
                ty: ty.id,
            };
            let sig = FuncSig {
                params: params.clone(),
                returns: returns.clone(),
            };
            Some((callee, sig))
        };
        self.assumed
            .hooks
            .iter()
            .rev()
            .filter(|assumed| assumed.name == name)
            .filter_map(stand_in)
            .collect()
    }

    /// Checks a condition and what it proves: `not`, `and` and `or` pass
    /// on their operands' [`Facts`], a member test its assumption, and
    /// anything else proves nothing.
    pub(crate) fn check_condition(
        &mut self,
        fcx: &mut FnCx,
        cond: &Expr,
        what: &str,
    ) -> (HirExpr, Facts) {
        let is_logic = matches!(
            cond,
            Expr::Not { .. }
                | Expr::BinOp {
                    op: BinOp::And | BinOp::Or,
                    ..
                }
        );
        if self.options.meaning && is_logic {
            // These two aren't checked as values, whose type they have all the same.
            let ty = self.condition_type().unwrap_or(Builtin::Bit8.id());
            let (span, ty) = (cond.span(), TypeRef::value(ty));
            self.out.meaning.values.push(ValueSite { span, ty });
        }
        match cond {
            Expr::Not { value, span } => {
                let (inner, facts) = self.check_condition(fcx, value, "not");
                let hir = if inner.ty.is_error() {
                    HirExpr::poison(*span)
                } else {
                    HirExpr::new(
                        Builtin::Bit8.value(),
                        *span,
                        HirExprKind::Not(Box::new(inner)),
                    )
                };
                (hir, facts.flipped())
            }
            Expr::BinOp {
                lhs,
                op: op @ (BinOp::And | BinOp::Or),
                rhs,
                span,
            } => self.check_logic(fcx, lhs, *op == BinOp::And, rhs, *span),
            _ if is_member_test(cond) => {
                fcx.tested = None;
                let hir = self.check_cond(fcx, cond, what);
                let is_true = matches!(hir.kind, HirExprKind::Int(1));
                let facts = Facts {
                    when_true: fcx.tested.take().into_iter().collect(),
                    when_false: is_true.then(Assumption::never).into_iter().collect(),
                };
                (hir, facts)
            }
            _ if counts_variants(cond) => {
                let hir = self.check_cond(fcx, cond, what);
                let never = |is_so: bool| is_so.then(Assumption::never).into_iter().collect();
                let facts = is_so(&hir).map_or_else(Facts::default, |is_so| Facts {
                    when_true: never(!is_so),
                    when_false: never(is_so),
                });
                (hir, facts)
            }
            Expr::Call { .. } => {
                let value = self.check_expr(fcx, cond, None);
                self.read_through(value, what)
            }
            _ => (self.check_cond(fcx, cond, what), Facts::default()),
        }
    }

    /// The condition `value`, a call, and what it proves: a `=>` function
    /// that takes nothing and only names a test (`can_sort[T]()`) proves what
    /// its body does, so the body stands for the call here.
    pub(crate) fn read_through(&mut self, value: HirExpr, what: &str) -> (HirExpr, Facts) {
        self.named_test(&value)
            .unwrap_or_else(|| (self.cond_of(value, what), Facts::default()))
    }

    /// The body of the function that `call` calls, as a condition, when the
    /// code a call of it guards may rely on something.
    fn named_test(&mut self, call: &HirExpr) -> Option<(HirExpr, Facts)> {
        let HirExprKind::Call {
            callee: HirCallee::Func(key),
            args,
            ..
        } = &call.kind
        else {
            return None;
        };
        let decl = self.res.def(key.def).func()?;
        let Some(FuncBody::Inline(body)) = &decl.body else {
            return None;
        };
        let is_plain = args.is_empty() && decl.failures.is_none() && !decl.never;
        if !is_plain || !may_name_test(body) || self.assumed.reading.contains(key) {
            return None;
        }
        let is_condition = !call.ty.is_ref
            && (call.ty.id == Builtin::Bit8.id() || Some(call.ty.id) == self.condition_type());
        if !is_condition {
            return None;
        }

        // Its own errors are its own instance's to report.
        let (key, body) = (key.clone(), body.clone());
        let env = self.env_of(key.def, key.args.clone(), Some(key.clone()));
        self.assumed.reading.push(key);
        let outer = self.diags.hold();
        let mut fcx = FnCx::new(body.span());
        let (cond, facts) = self.with_env(env, |c| c.check_condition(&mut fcx, &body, "if"));
        let failed = self.diags.release_outside(outer, body.span());
        self.assumed.reading.pop();

        // A hidden local of the body's has no place in this one.
        if failed || cond.ty.is_error() || !fcx.locals.is_empty() {
            return None;
        }
        let proves = !facts.when_true.is_empty() || !facts.when_false.is_empty();
        proves.then_some((cond, facts))
    }

    /// `lhs and rhs` (`and`) or `lhs or rhs`: `rhs` runs only when `lhs`
    /// does not decide, so it is checked under what that proves.
    pub(crate) fn check_logic(
        &mut self,
        fcx: &mut FnCx,
        lhs: &Expr,
        and: bool,
        rhs: &Expr,
        span: Span,
    ) -> (HirExpr, Facts) {
        let what = if and { "and" } else { "or" };
        let (left, left_facts) = self.check_condition(fcx, lhs, what);
        let left_true = if and {
            &left_facts.when_true
        } else {
            &left_facts.when_false
        };
        let mark = self.assume(fcx, left_true);
        let (right, right_facts) = self.check_condition(fcx, rhs, what);
        self.unassume(fcx, mark);
        let facts = if and {
            left_facts.both(right_facts)
        } else {
            left_facts.either(right_facts)
        };
        let hir = HirExpr::new(
            Builtin::Bit8.value(),
            span,
            HirExprKind::Logic {
                and,
                lhs: Box::new(left),
                rhs: Box::new(right),
            },
        );
        (hir, facts)
    }

    /// A call of an assumed member. A stand-in method or static function
    /// checks its arguments (after the `receiver`, passed as the stated
    /// type takes it) and outs against the stated type, and one that can
    /// fail must be handled where it is called, as a named call must; a
    /// stand-in field is called through the function reference it holds.
    pub(crate) fn assumed_call(
        &mut self,
        fcx: &mut FnCx,
        assumed: Assumption,
        receiver: Option<HirExpr>,
        generic_args: usize,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        if generic_args > 0 {
            // No test states a generic member.
            let error = self.generic_arity(span, &assumed.name, 0, generic_args);
            return Err(self.callee_failed(fcx, args, error));
        }
        if assumed.test == Intrinsic::HasField {
            let Some(receiver) = receiver else {
                lilac_error::bug!(span, "a field call with no receiver");
            };
            let what = format!("field `{}`", assumed.name);
            let base = self.auto_deref(receiver);
            let at = base.span;
            let callee = stand_in_field(assumed, base, at);
            return self.value_call(fcx, callee, &what, args, span);
        }
        let stated = assumed.stated(span);
        let TypeKind::Func {
            params,
            returns,
            failures,
            ..
        } = self.types.kind(stated.id).clone()
        else {
            lilac_error::bug!(span, "an assumed function of a non-function type");
        };
        let mut hir_args = Vec::new();
        if let Some(receiver) = receiver {
            // Only a method type that takes the owner first is assumed.
            let receiver = match params.first() {
                Some(first) if first.is_ref && !receiver.ty.is_ref => {
                    crate::readonly::borrow(receiver)
                }
                Some(first) if first.is_ref => receiver,
                _ => self.auto_deref(receiver),
            };
            hir_args.push(receiver);
        }
        let skip = hir_args.len().min(params.len());
        hir_args.extend(self.check_args(fcx, &params[skip..], args, span)?);
        hir_args.shrink_to_fit();
        let mut outs = returns;
        if let Some(failures) = failures {
            if fcx.handled != Some(span) {
                return Err(self.diags.emit(
                    Diagnostic::error(
                        codes::E057,
                        format!(
                            "`{}` can fail, and the failure is not handled",
                            assumed.name
                        ),
                    )
                    .label(span, true, "this call can fail")
                    .help(
                        "handle it where it happens: `value: T = call else { return }`, \
                         `if call -> value: T { ... }`, or `loop if call -> value: T { ... }`",
                    ),
                ));
            }
            // The failure outs, then the flag (`HirFunc::failure`).
            outs.extend(failures);
            outs.push(Builtin::Bit8.value());
        }
        Ok(Called::Call {
            callee: HirCallee::Assumed {
                name: assumed.name,
                ty: stated.id,
            },
            args: hir_args,
            outs,
        })
    }

    /// Whether copying a `ty` only copies its bits. `None` when a type
    /// parameter decides.
    fn copies_bits(&mut self, ty: TypeRef) -> Option<bool> {
        (!self.types.contains_param(ty.id)).then(|| self.is_copyable(ty) && !self.needs_copy(ty))
    }

    /// One of the reflection tests (see the module docs).
    pub(crate) fn check_reflect(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let arity = match intrinsic {
            Intrinsic::IsCopyable
            | Intrinsic::ComparesBits
            | Intrinsic::CopiesBits
            | Intrinsic::IsSendable
            | Intrinsic::IsShareable
            | Intrinsic::IsScoped
            | Intrinsic::SeesAllFields => 1,
            Intrinsic::IsSame | Intrinsic::HasHook => 2,
            Intrinsic::HasVariant if args.len() == 2 => 2,
            _ => 3,
        };
        self.intrinsic_arity(name, arity, args.len(), span)?;
        let mut copy_test = None;
        let answer = match intrinsic {
            Intrinsic::IsCopyable => {
                let ty = self.test_type(fcx, &args[0])?;
                let is_open = self.types.contains_param(ty.id);
                let answer = (!is_open).then(|| self.is_copyable(ty));
                // Known true, it copies anyway.
                copy_test = (answer != Some(true)).then_some(ty.id);
                fcx.tested = copy_test.map(Assumption::copyable);
                answer
            }
            Intrinsic::ComparesBits | Intrinsic::CopiesBits => {
                let ty = self.test_type(fcx, &args[0])?;
                match intrinsic {
                    Intrinsic::CopiesBits => self.copies_bits(ty),
                    _ => self.compares_bits(ty),
                }
            }
            Intrinsic::SeesAllFields => self.check_sees_all(fcx, &args[0])?,
            Intrinsic::IsScoped | Intrinsic::IsSendable | Intrinsic::IsShareable => {
                self.check_thread_test(fcx, intrinsic, &args[0])?
            }
            Intrinsic::IsSame => {
                let first = self.test_type(fcx, &args[0]);
                let second = self.test_type(fcx, &args[1]);
                self.same_type(first?, second?)
            }
            Intrinsic::HasVariant => {
                let owner = self.test_type(fcx, &args[0]);
                let variant = self.member_name(&args[1]);
                let payload = args.get(2).map(|arg| self.test_type(fcx, arg));
                let (owner, (variant, variant_span)) = (owner?, variant?);
                let payload = payload.transpose()?;
                let answer = self.has_variant(owner, &variant, variant_span, payload);
                // Known true, a tag finds the real variant.
                fcx.tested = (answer != Some(true)).then(|| Assumption {
                    owner: owner.deref().id,
                    name: variant,
                    test: intrinsic,
                    ty: payload,
                });
                answer
            }
            Intrinsic::HasHook => {
                let hook = self.hook_operand(&args[0]);
                let stated = self.test_type(fcx, &args[1]);
                let ((hook, hook_span), stated) = (hook?, stated?);
                self.stated_function(intrinsic, stated, args[1].span())?;
                let answer = self.has_hook(&hook, hook_span, stated);
                // Known true, a use finds the real hook. No use of a hook
                // handles a failure, so a failing one is never assumed.
                let fails = matches!(
                    self.types.kind(stated.id),
                    TypeKind::Func {
                        failures: Some(_),
                        ..
                    }
                );
                fcx.tested = (answer != Some(true) && !fails).then_some(Assumption {
                    owner: stated.id,
                    name: hook,
                    test: intrinsic,
                    ty: Some(stated),
                });
                answer
            }
            _ => {
                // Every operand is checked, so each reports its own error.
                let owner = self.test_type(fcx, &args[0]);
                let member = self.member_name(&args[1]);
                let stated = self.test_type(fcx, &args[2]);
                let (owner, (member, member_span), stated) = (owner?, member?, stated?);
                self.stated_function(intrinsic, stated, args[2].span())?;
                let answer = self.has_member(intrinsic, owner, &member, member_span, stated)?;
                // Known true, a use finds the real member. A method type
                // that does not take the owner first is no method's, so
                // nothing is assumed of it.
                let assumable = answer != Some(true)
                    && (intrinsic != Intrinsic::HasMethod || self.takes_owner(owner, stated));
                fcx.tested = assumable.then(|| Assumption {
                    owner: owner.deref().id,
                    name: member,
                    test: intrinsic,
                    ty: Some(stated),
                });
                answer
            }
        };
        let kind = answer.map_or(HirExprKind::Unanswered, |yes| {
            HirExprKind::Int(u64::from(yes))
        });
        Ok(Called::Value(HirExpr {
            copy_test,
            ..HirExpr::new(Builtin::Bit8.value(), span, kind)
        }))
    }

    /// `@sees_all_fields(T)`. Where it says no, nothing walks the fields:
    /// `@fields` and `@build` behind it are left alone.
    fn check_sees_all(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
    ) -> Result<Option<bool>, ErrorGuaranteed> {
        let ty = self.test_type(fcx, arg)?;
        let answer = self.sees_all_fields(ty);
        fcx.tested = (answer != Some(true)).then(|| Assumption {
            owner: ty.id,
            name: String::new(),
            test: Intrinsic::SeesAllFields,
            ty: None,
        });
        Ok(answer)
    }

    /// A test's type operand: a type, a value standing for its type
    /// ([`Self::size_of_operand`]), or a function type, which may fail and
    /// needs no `ref` (it states a member's type, like an alias's target).
    pub(crate) fn test_type(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
    ) -> Result<TypeRef, ErrorGuaranteed> {
        let function = |expr: &Expr| match expr {
            Expr::TypeApp(ty) => match &ty.shape {
                TypeShape::Function(func) => Some((ty.clone(), func.clone())),
                _ => None,
            },
            _ => None,
        };
        let ty = if let Some((_, func)) = function(arg) {
            let template = TypeRef::value(self.resolve_function(&func));
            self.substitute_env(template)
        } else if let Some((syntax, func)) = match arg {
            Expr::RefOf { value, .. } => function(value),
            _ => None,
        } {
            let template = TypeRef::reference(self.resolve_function(&func));
            let ty = self.function_value(&syntax, template);
            self.substitute_env(ty)
        } else {
            self.size_of_operand(fcx, arg)?
        };
        if ty.is_error() {
            // `resolve_function` or `function_value` reported it.
            return Err(self.diags.already_reported());
        }
        self.ensure_type(ty, arg.span())?;
        Ok(ty)
    }

    /// `ty` at the arguments of the body being checked.
    fn substitute_env(&mut self, ty: TypeRef) -> TypeRef {
        if self.env.args.is_empty() || ty.is_error() {
            return ty;
        }
        let args = self.env.args.clone();
        self.types.substitute(ty, &args)
    }

    /// A test's member name: a bare identifier (`E022` otherwise).
    fn member_name(&mut self, arg: &Expr) -> Result<(String, Span), ErrorGuaranteed> {
        if let Expr::Ident(name, span) = arg {
            if !name.starts_with('@') {
                return Ok((name.clone(), *span));
            }
        }
        Err(self.diags.emit(
            Diagnostic::error(codes::E022, "expected a member name")
                .label(arg.span(), true, "write the member's name here")
                .help("a member is named by its identifier: `@has_field(T, count, Int)`"),
        ))
    }

    /// `@has_hook`'s hook: an `@`-name that is no intrinsic (`E022`
    /// otherwise).
    fn hook_operand(&mut self, arg: &Expr) -> Result<(String, Span), ErrorGuaranteed> {
        if let Expr::Ident(name, span) = arg {
            if name.starts_with('@') && Intrinsic::lookup(name).is_none() {
                return Ok((name.clone(), *span));
            }
        }
        let diagnostic = Diagnostic::error(codes::E022, "expected a hook name").label(
            arg.span(),
            true,
            "write the hook's `@`-name here",
        );
        let diagnostic = match arg {
            Expr::Ident(name, _) if name.starts_with('@') => {
                diagnostic.note(format!("`{name}` is an intrinsic, not a hook"))
            }
            _ => diagnostic
                .help("a hook is named with its `@`: `@has_hook(@add, function (T, T) T)`"),
        };
        Err(self.diags.emit(diagnostic))
    }

    /// `E010` unless the type a `@has_method`, `@has_function` or
    /// `@has_hook` states is a function type (written without `ref`).
    fn stated_function(
        &mut self,
        intrinsic: Intrinsic,
        stated: TypeRef,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if !matches!(
            intrinsic,
            Intrinsic::HasMethod | Intrinsic::HasFunction | Intrinsic::HasHook
        ) {
            return Ok(());
        }
        if !stated.is_ref && matches!(self.types.kind(stated.id), TypeKind::Func { .. }) {
            return Ok(());
        }
        let found = self.show(stated);
        let mut diagnostic = Diagnostic::error(
            codes::E010,
            format!("expected a function type, found `{found}`"),
        )
        .label(span, true, "the member's function type goes here");
        diagnostic = if stated.is_ref {
            diagnostic.help("a test states the function's type itself: drop the `ref`")
        } else {
            diagnostic.help("state its type: `function (ref T) @bit8`")
        };
        Err(self.diags.emit(diagnostic))
    }

    /// Whether the stated function type takes `owner` first, as a method
    /// of it does (`ref T`, or `T` for `self: T`).
    fn takes_owner(&self, owner: TypeRef, stated: TypeRef) -> bool {
        match self.types.kind(stated.id) {
            TypeKind::Func { params, .. } => {
                params.first().is_some_and(|first| first.id == owner.id)
            }
            _ => false,
        }
    }

    /// Whether `a` and `b` are one type; `None` while a parameter in
    /// either could still make them so, or not.
    fn same_type(&self, a: TypeRef, b: TypeRef) -> Option<bool> {
        if a == b {
            return Some(true);
        }
        let open = self.types.contains_param(a.id) || self.types.contains_param(b.id);
        // A parameter may stand for a `ref`, so `ref`-ness decides nothing.
        let could = a.is_ref != b.is_ref || self.could_match(a.id, b.id);
        (!(open && could)).then_some(false)
    }

    /// `@has_field`, `@has_method`, `@has_function` or `@has_constant` on
    /// `owner` (looked through a reference): the member a use of `name`
    /// would find, if it is there, visible and of exactly the `stated`
    /// type. A found member's name is a use of it.
    fn has_member(
        &mut self,
        intrinsic: Intrinsic,
        owner: TypeRef,
        name: &str,
        name_span: Span,
        stated: TypeRef,
    ) -> Result<Option<bool>, ErrorGuaranteed> {
        let owner = owner.deref();
        let Some((def, type_args)) = self.type_parts(owner.id) else {
            // A parameter has its argument's members; any other type
            // (a builtin, an array, a function) has none.
            let param = matches!(self.types.kind(owner.id), TypeKind::Param { .. });
            return Ok((!param).then_some(false));
        };
        let Some(member) = self.res.member(def, name) else {
            return Ok(Some(false));
        };
        if self.private_hidden(member, def) {
            return Ok(Some(false));
        }
        let found = match (intrinsic, &self.res.def(member).kind) {
            (Intrinsic::HasField, DefKind::Field(_)) => {
                let field = self
                    .fields_of(owner.id)
                    .and_then(|fields| fields.into_iter().find(|(field, _)| *field == name));
                match field {
                    Some((_, ty)) => ty,
                    // A template's type may have no layout yet.
                    None if self.types.contains_param(owner.id) => return Ok(None),
                    None => return Ok(Some(false)),
                }
            }
            (Intrinsic::HasConstant, DefKind::Const { .. }) => self.const_type(member),
            (Intrinsic::HasMethod | Intrinsic::HasFunction, DefKind::Func(_)) => {
                let method = intrinsic == Intrinsic::HasMethod;
                match self.member_function_type(member, def, &type_args, method)? {
                    Some(ty) => ty,
                    None => return Ok(Some(false)),
                }
            }
            _ => return Ok(Some(false)),
        };
        if found.is_error() {
            // `const_type` or the member's signature reported it.
            return Err(self.diags.already_reported());
        }
        let answer = if self.function_fits(found, stated) {
            Some(true)
        } else {
            self.same_type(found, stated)
        };
        if answer != Some(false) {
            self.record_use(name_span, member);
        }
        Ok(answer)
    }

    /// `@has_variant` on `owner` (looked through a reference): whether a
    /// tag `.name` of it is a variant with exactly the `stated` payload
    /// (`None`: none). A found variant's name is a use of it.
    fn has_variant(
        &mut self,
        owner: TypeRef,
        name: &str,
        name_span: Span,
        stated: Option<TypeRef>,
    ) -> Option<bool> {
        let owner = owner.deref();
        let member = match self.type_parts(owner.id) {
            Some((def, _)) => match self.res.member(def, name) {
                Some(member) if matches!(self.res.def(member).kind, DefKind::Variant { .. }) => {
                    Some(member)
                }
                _ => return Some(false),
            },
            None => None,
        };
        let Some(variants) = self.variants_of(owner.id) else {
            // A parameter, or a template's either, which has no layout,
            // may have it; any other type has no variants.
            return (!self.types.contains_param(owner.id)).then_some(false);
        };
        let Some((_, payload)) = variants.into_iter().find(|(variant, _)| variant == name) else {
            return Some(false);
        };
        let answer = match (payload, stated) {
            (None, None) => Some(true),
            (Some(payload), Some(stated)) => self.same_type(payload, stated),
            _ => Some(false),
        };
        if let Some(member) = member.filter(|_| answer != Some(false)) {
            self.record_use(name_span, member);
        }
        answer
    }

    /// `@has_hook`: whether hook `name` has an overload of exactly the
    /// `stated` function type (a failing one never: no use of a hook
    /// handles a failure). An operator's takes its operands as the operator
    /// passes them, by value or by reference. A found overload's name is a use of it.
    fn has_hook(&mut self, name: &str, name_span: Span, stated: TypeRef) -> Option<bool> {
        if self.types.contains_param(stated.id) {
            // An instance's types may bring it (a generic type's member
            // hooks register per instance).
            return None;
        }
        let TypeKind::Func {
            params,
            returns,
            failures: None,
            ..
        } = self.types.kind(stated.id).clone()
        else {
            return Some(false);
        };
        let found = self.overloads(name).iter().find(|hook| {
            let fails = self
                .res
                .def(hook.key.def)
                .func()
                .is_some_and(|decl| decl.failures.is_some());
            let takes = if is_operator_hook(name) {
                operands_fit(&hook.sig.params, &params)
            } else {
                crate::readonly::slots_fit(&hook.sig.params, &params)
            };
            takes && crate::readonly::outs_fit(&hook.sig.returns, &returns) && !fails
        });
        let found = found.map(|hook| hook.key.def);
        if let Some(def) = found {
            self.record_use(name_span, def);
        }
        Some(found.is_some())
    }

    /// The function type of `member`, a function of `owner` at
    /// `type_args`: its parameters (a method's receiver first), success
    /// outs and failure outs. `None` when it is not what the test asks
    /// for: a method (`method`) or a static function, and never a generic
    /// one, whose type no test can spell.
    fn member_function_type(
        &mut self,
        member: DefId,
        owner: DefId,
        type_args: &[TypeRef],
        method: bool,
    ) -> Result<Option<TypeRef>, ErrorGuaranteed> {
        let def = self.res.def(member);
        let Some(decl) = def.func() else {
            return Ok(None);
        };
        let receiver = decl
            .params
            .first()
            .is_some_and(lilac_ast::Param::is_receiver);
        if !def.generic_params.is_empty() || receiver != method {
            return Ok(None);
        }
        let (successes, fails) = (decl.returns.len(), decl.failures.is_some());
        let c_abi = decl.is_export || decl.is_extern;
        let sig = self.sig_of(member)?;
        let at = |c: &mut Self, slots: &[TypeRef]| -> Vec<TypeRef> {
            slots
                .iter()
                .map(|ty| c.types.substitute(*ty, type_args))
                .collect()
        };
        let params = at(self, &sig.params);
        // A method's receiver is the owner itself (`ref T`, or `T` for
        // `self: T`), as `method_call` requires.
        let of_owner = |first: &TypeRef| self.type_parts(first.id).is_some_and(|(d, _)| d == owner);
        if method && !params.first().is_some_and(of_owner) {
            return Ok(None);
        }
        let returns = at(self, &sig.returns[..successes]);
        // The failure outs, then the hidden flag (`HirFunc::failure`).
        let failures = fails.then(|| at(self, &sig.returns[successes..sig.returns.len() - 1]));
        let id = self.types.intern_function(params, returns, failures, c_abi);
        Ok(Some(TypeRef::value(id)))
    }
}
