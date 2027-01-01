//! The evaluator: a walk over the HIR with an environment of `=>`
//! parameters and `match` captures.

use std::cell::RefCell;

use lilac_float::{FloatBits, FloatWidth};
use lilac_hir::intrinsics::{Intrinsic, NumOp};
use lilac_hir::{
    FuncKey, HirCallee, HirExpr, HirExprKind, HirFunc, HirPattern, HirStmt, HirValueArm, Layout,
    LocalId,
};
use lilac_resolve::DefId;
use lilac_span::hash::HashMap;
use lilac_ty::{TypeId, TypeKind, TypeRef};

use crate::float::{fold_float_binary, fold_float_unary, is_float_intrinsic};
use crate::int::{division_panic, eval_arith, fold_arith, fold_unary, mask_of, sign_extend};
use crate::{ConstantPanic, Facts, Value};

/// Evaluation state: the `=>` definitions being expanded and one binding
/// frame per expansion.
#[derive(Default)]
struct Eval {
    stack: Vec<DefId>,
    frames: Vec<HashMap<LocalId, Value>>,
    /// Set when evaluation stopped at a division or a `@panic` that
    /// panics: the reason the value is not constant.
    panic: Option<ConstantPanic>,
    /// A `=>` call's arguments that are not constant leave their
    /// parameters unbound instead of making the call not constant
    /// ([`Evaluator::inline_call_panic`]). Only [`Eval::panic`] is read then.
    partial: bool,
}

impl Eval {
    /// The value a literal pattern's subject, the hidden `ref` local
    /// `reference`, stands for. Any other `ref` is an address, or unknown.
    fn subject(&self, reference: &HirExpr) -> Option<Value> {
        let HirExprKind::Local(id) = reference.kind else {
            return None;
        };
        let value = self.frames.last()?.get(&id)?;
        (!value.is_address()).then(|| value.clone())
    }
}

/// A condition's value.
fn condition(holds: bool) -> Value {
    Value::Int(u64::from(holds), 8)
}

/// Which arm a constant scrutinee selects: an arm index, or `None` for
/// `else`.
pub type Choice = Option<usize>;

/// Evaluates constant expressions over what `facts` knows.
pub struct Evaluator<'a, F: Facts> {
    facts: &'a F,
    /// The answers of [`Evaluator::has_hooks`] so far.
    hooked: RefCell<HashMap<TypeId, bool>>,
    /// The answers of [`Evaluator::compares_parts`] so far.
    parts: RefCell<HashMap<TypeId, bool>>,
    /// Whether the value is part of a type ([`Evaluator::for_types`]).
    is_for_types: bool,
}

/// Whether `expr` is a `@panic(…)` or a `@check_failed(…)`.
fn is_panic(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        HirExprKind::Call {
            callee: HirCallee::Intrinsic(Intrinsic::Panic | Intrinsic::CheckFailed),
            ..
        }
    )
}

impl<'a, F: Facts> Evaluator<'a, F> {
    /// An evaluator over `facts`.
    pub fn new(facts: &'a F) -> Self {
        Self {
            facts,
            hooked: RefCell::default(),
            parts: RefCell::default(),
            is_for_types: false,
        }
    }

    /// An evaluator of what is part of a type, such as an array's length. That never exists while
    /// the program runs, so a hook of its type is none that would be left out.
    pub fn for_types(facts: &'a F) -> Self {
        Self {
            is_for_types: true,
            ..Self::new(facts)
        }
    }

    /// What is evaluated over.
    pub(crate) fn facts(&self) -> &'a F {
        self.facts
    }

    /// The value of `expr` if it is a constant expression.
    pub fn constant(&self, expr: &HirExpr) -> Option<Value> {
        self.constant_or_panic(expr).ok()
    }

    /// Which way a branch on `cond` goes when that is known though part of
    /// `cond` runs (`x() and @has_field(T, n, Int)` with a false test):
    /// a constant's truth, `not c` flipped, `a and b` false when either
    /// side is and true when both are, `a or b` the reverse. It evaluates
    /// nothing a run would: the caller still lowers `cond` for its
    /// effects, then only the arm it picks.
    pub fn outcome(&self, cond: &HirExpr) -> Option<bool> {
        match &cond.kind {
            HirExprKind::Not(inner) => self.outcome(inner).map(|known| !known),
            HirExprKind::Logic { and, lhs, rhs } => {
                let (left, right) = (self.outcome(lhs), self.outcome(rhs));
                if left == Some(!*and) || right == Some(!*and) {
                    Some(!*and)
                } else if left == Some(*and) && right == Some(*and) {
                    Some(*and)
                } else {
                    None
                }
            }
            _ => self.constant(cond).and_then(|value| value.truthy()),
        }
    }

    /// The value of `expr` if it is a constant expression, else why not:
    /// `Some` when evaluating it reaches a division that panics.
    pub fn constant_or_panic(&self, expr: &HirExpr) -> Result<Value, Option<ConstantPanic>> {
        let mut eval = Eval::default();
        eval.frames.push(HashMap::default());
        self.eval(&mut eval, expr).ok_or(eval.panic)
    }

    /// A global initializer's value, like [`Self::constant_or_panic`]. Its
    /// struct and variant literals are constant even when their types
    /// have hooks: building a value runs no hook, and a global is never
    /// dropped, so nothing is skipped (`Optional[Arena] = .None`), and so
    /// are the bodies of the constants and `=>` functions that build them.
    /// What they are built from follows `eval`.
    pub fn global_constant(&self, expr: &HirExpr) -> Result<Value, Option<ConstantPanic>> {
        let mut eval = Eval::default();
        eval.frames.push(HashMap::default());
        self.eval_built(&mut eval, expr).ok_or(eval.panic)
    }

    /// `expr` as a value built in place ([`Self::global_constant`]).
    fn eval_built(&self, eval: &mut Eval, expr: &HirExpr) -> Option<Value> {
        match &expr.kind {
            HirExprKind::Struct(fields) if !expr.ty.is_ref => fields
                .iter()
                .map(|field| self.eval_built(eval, field))
                .collect::<Option<Vec<_>>>()
                .map(Value::Aggregate),
            HirExprKind::Variant { index, payload } if !expr.ty.is_ref => {
                let payload = match payload {
                    Some(payload) => Some(Box::new(self.eval_built(eval, payload)?)),
                    None => None,
                };
                Some(Value::Variant(*index, payload))
            }
            // A constant's body builds the value in place too, so one of a
            // hooked type (`GeneralAllocator.EMPTY`) is as constant as its
            // literal.
            HirExprKind::Const(def) if !expr.ty.is_ref => {
                self.expand_built(eval, *def, HashMap::default(), self.facts.constant(*def)?)
            }
            // So does a `=>` function's (`Mutex[T].new(value)`). An
            // argument with a hook is built in place too (`.None`), and
            // its parameter is constant only where the body moves it into
            // the value (below): a move runs no hook, while a copy would
            // run `@on_copy`, and a parameter the body leaves unmoved
            // drops, which `inline_body` refuses.
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                args,
                ..
            } if !expr.ty.is_ref => {
                let callee = self.facts.func(key)?;
                let body = inline_body(callee)?;
                let mut frame = HashMap::default();
                for (param, arg) in callee.params.iter().zip(args) {
                    let value = if self.has_hooks(arg.ty) {
                        self.eval_built(eval, arg)?
                    } else {
                        self.eval(eval, arg)?
                    };
                    frame.insert(*param, value);
                }
                self.expand_built(eval, key.def, frame, body)
            }
            // A parameter moved into the value being built leaves the
            // frame, as it leaves the local. Any other read of a hooked
            // parameter goes through `eval`, which refuses it.
            HirExprKind::Move(inner) if !expr.ty.is_ref => match inner.kind {
                HirExprKind::Local(id) => eval.frames.last_mut()?.remove(&id),
                _ => self.eval(eval, expr),
            },
            // An `if` value builds the side it takes
            // (`if n < 1 then @panic(…) else Semaphore { … }`).
            HirExprKind::If { cond, then, els } if !expr.ty.is_ref => {
                let taken = if self.eval(eval, cond)?.truthy()? {
                    then
                } else {
                    els
                };
                self.eval_built(eval, taken)
            }
            _ => self.eval(eval, expr),
        }
    }

    /// [`Self::expand`] for a body built in place ([`Self::eval_built`]).
    fn expand_built(
        &self,
        eval: &mut Eval,
        def: DefId,
        frame: HashMap<LocalId, Value>,
        body: &HirExpr,
    ) -> Option<Value> {
        if eval.stack.contains(&def) {
            return None;
        }
        eval.stack.push(def);
        eval.frames.push(frame);
        let value = self.eval_built(eval, body);
        eval.frames.pop();
        eval.stack.pop();
        value
    }

    /// The panic a call to the `=>` function `key` reaches whatever its
    /// non-constant arguments hold: its body evaluated with the constant
    /// arguments bound and the others unknown. A panic in an argument is
    /// not the call's (each argument is lowered and checked on its own),
    /// nor is one behind a condition that reads an unknown, nor one the
    /// body reaches with no argument known (the body's own function
    /// reports that one, where it is lowered).
    pub fn inline_call_panic(&self, key: &FuncKey, args: &[HirExpr]) -> Option<ConstantPanic> {
        let callee = self.facts.func(key)?;
        let body = inline_body(callee)?;
        if self
            .partial_panic(key.def, HashMap::default(), body)
            .is_some()
        {
            return None;
        }
        let mut frame = HashMap::default();
        for (param, arg) in callee.params.iter().zip(args) {
            if let Some(value) = self.constant(arg) {
                frame.insert(*param, value);
            }
        }
        self.partial_panic(key.def, frame, body)
    }

    /// The panic of `expr` when it is an `@array_at` whose index is known to
    /// be past the end.
    fn index_panic(&self, eval: &mut Eval, expr: &HirExpr) -> Option<ConstantPanic> {
        let HirExprKind::Call {
            callee: HirCallee::Intrinsic(Intrinsic::ArrayAt),
            args,
            ..
        } = &expr.kind
        else {
            return None;
        };
        let [array, index] = args.as_slice() else {
            return None;
        };
        let Value::Int(index, _) = self.eval(eval, index)? else {
            return None;
        };
        let TypeKind::Array { len, .. } = *self.facts.types().kind(array.ty.id) else {
            return None;
        };
        let len = len.known().filter(|len| index >= *len)?;
        let message = format!("index {index} is out of bounds: the length is {len}");
        Some(ConstantPanic::Message(message))
    }

    /// The panic evaluating `def`'s `body` with `frame` bound (and every
    /// other parameter unknown) reaches.
    fn partial_panic(
        &self,
        def: DefId,
        frame: HashMap<LocalId, Value>,
        body: &HirExpr,
    ) -> Option<ConstantPanic> {
        let mut eval = Eval {
            partial: true,
            ..Eval::default()
        };
        self.expand(&mut eval, def, frame, body);
        eval.panic
    }

    /// The arm a `match` on `scrutinee` takes, when the scrutinee is
    /// constant.
    pub fn constant_choice<'p>(
        &self,
        scrutinee: &HirExpr,
        patterns: impl Iterator<Item = &'p HirPattern>,
    ) -> Option<Choice> {
        let value = self.constant(scrutinee)?;
        let mut eval = Eval {
            frames: vec![HashMap::default()],
            ..Eval::default()
        };
        self.choose(&mut eval, &value, patterns)
    }

    /// The first pattern `value` matches (`None` when undecidable).
    fn choose<'p>(
        &self,
        eval: &mut Eval,
        value: &Value,
        patterns: impl Iterator<Item = &'p HirPattern>,
    ) -> Option<Choice> {
        for (index, pattern) in patterns.enumerate() {
            let hit = match (pattern, value) {
                (HirPattern::Variant(want), Value::Variant(have, _)) => want == have,
                (HirPattern::Int(want), Value::Int(bits, _)) => want == bits,
                (HirPattern::Eql { subject, test }, _) => {
                    eval.frames.last_mut()?.insert(*subject, value.clone());
                    self.eval(eval, test)?.truthy()?
                }
                _ => return None,
            };
            if hit {
                return Some(Some(index));
            }
        }
        Some(None)
    }

    /// Whether dropping or copying a `ty` runs a hook, of its own or of
    /// something in it.
    fn has_hooks(&self, ty: TypeRef) -> bool {
        if ty.is_ref || self.is_for_types {
            return false;
        }
        if let Some(known) = self.hooked.borrow().get(&ty.id) {
            return *known;
        }
        let result = self.facts.has_own_hook(ty.id)
            || self
                .slots(ty.id)
                .into_iter()
                .any(|slot| self.has_hooks(slot));
        self.hooked.borrow_mut().insert(ty.id, result);
        result
    }

    /// Whether an `@eql` is anywhere in `ty`, so it compares part by part.
    fn compares_parts(&self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return false;
        }
        if self.facts.equality(ty.id).is_some() {
            return true;
        }
        if let Some(known) = self.parts.borrow().get(&ty.id) {
            return *known;
        }
        let parts = match self.facts.types().kind(ty.id) {
            // A `tagless either` compares as bytes.
            _ if matches!(self.facts.layout(ty.id), Some(Layout::Union { .. })) => Vec::new(),
            _ => self.slots(ty.id),
        };
        let result = parts.into_iter().any(|part| self.compares_parts(part));
        self.parts.borrow_mut().insert(ty.id, result);
        result
    }

    /// The types the structure, either or array `id` holds.
    fn slots(&self, id: TypeId) -> Vec<TypeRef> {
        if let TypeKind::Array { elem, .. } = self.facts.types().kind(id) {
            return vec![TypeRef::value(*elem)];
        }
        let slots = self.facts.layout(id).map(Layout::slots);
        slots.into_iter().flatten().map(|(_, ty)| ty).collect()
    }

    /// Width of an integer type, or `None` for anything else.
    pub fn int_width(&self, ty: TypeRef) -> Option<u32> {
        if ty.is_ref {
            return None;
        }
        Some(match self.facts.types().kind(ty.id) {
            TypeKind::Bit8 => 8,
            TypeKind::Bit16 => 16,
            TypeKind::Bit32 => 32,
            TypeKind::Bit64 => 64,
            TypeKind::BitNative => self.facts.target().bit_native_width(),
            _ => return None,
        })
    }

    /// Width of a float type, or `None` for anything else.
    fn float_width(&self, ty: TypeRef) -> Option<FloatWidth> {
        if ty.is_ref {
            return None;
        }
        FloatWidth::from_bits(match self.facts.types().kind(ty.id) {
            TypeKind::FBit16 => 16,
            TypeKind::FBit32 => 32,
            TypeKind::FBit64 => 64,
            TypeKind::FBit128 => 128,
            _ => return None,
        })
    }

    /// The value of `expr`, which takes an address (`ref`, or a `ref`
    /// cast, or a `ref` local): a function's address and a global's are
    /// constant, and so is one cast to another `ref` type; any other `ref`
    /// is not.
    fn eval_address(&self, eval: &mut Eval, expr: &HirExpr) -> Option<Value> {
        match &expr.kind {
            HirExprKind::FuncRef(key) => Some(Value::Func(key.clone())),
            HirExprKind::RefOf(place) => match place.kind {
                HirExprKind::Global(def) => Some(Value::Global(def)),
                _ => None,
            },
            HirExprKind::Retype(inner) => self.eval(eval, inner).filter(Value::is_address),
            // A `=>` function's `ref` parameter given one.
            HirExprKind::Local(id) => {
                let held = eval.frames.last()?.get(id)?;
                held.is_address().then(|| held.clone())
            }
            _ => None,
        }
    }

    /// `@size_of(ty)` or `@align_of(ty)`, as `expr`'s type.
    fn eval_size(&self, expr: &HirExpr, ty: TypeRef) -> Option<Value> {
        let sized = self.facts.size_align(ty)?;
        let value = if matches!(expr.kind, HirExprKind::SizeOf(_)) {
            sized.size
        } else {
            sized.align
        };
        let width = self.int_width(expr.ty)?;
        Some(Value::Int(value & mask_of(width), width))
    }

    #[allow(clippy::too_many_lines)] // One arm a kind.
    fn eval(&self, eval: &mut Eval, expr: &HirExpr) -> Option<Value> {
        if matches!(
            expr.kind,
            HirExprKind::FuncRef(_) | HirExprKind::RefOf(_) | HirExprKind::Retype(_)
        ) || (expr.ty.is_ref && matches!(expr.kind, HirExprKind::Local(_)))
        {
            return self.eval_address(eval, expr);
        }
        // The element of an array is no constant, but may be past the end.
        if let Some(panic) = self.index_panic(eval, expr) {
            eval.panic = Some(panic);
            return None;
        }
        // A value with a drop or copy hook is never constant: skipping its
        // lowering would skip the hook. A panic makes no value.
        if expr.ty.is_ref || (self.has_hooks(expr.ty) && !is_panic(expr)) {
            return None;
        }
        match &expr.kind {
            HirExprKind::Int(bits) => {
                let width = self.int_width(expr.ty)?;
                Some(Value::Int(bits & mask_of(width), width))
            }
            HirExprKind::Float(bits) => Some(Value::Float(*bits)),
            HirExprKind::SizeOf(ty) | HirExprKind::AlignOf(ty) => self.eval_size(expr, *ty),
            HirExprKind::Const(def) => {
                self.expand(eval, *def, HashMap::default(), self.facts.constant(*def)?)
            }
            HirExprKind::Struct(fields) => fields
                .iter()
                .map(|field| self.eval(eval, field))
                .collect::<Option<Vec<_>>>()
                .map(Value::Aggregate),
            HirExprKind::Variant { index, payload } => {
                let payload = match payload {
                    Some(payload) => Some(Box::new(self.eval(eval, payload)?)),
                    None => None,
                };
                Some(Value::Variant(*index, payload))
            }
            // Only values with no hooks get here, so a move reads like a copy.
            HirExprKind::Move(inner) => self.eval(eval, inner),
            HirExprKind::Field { base, index } => match self.eval(eval, base)? {
                Value::Aggregate(mut fields) if (*index as usize) < fields.len() => {
                    Some(fields.swap_remove(*index as usize))
                }
                _ => None,
            },
            HirExprKind::Eq(lhs, rhs) => self.eval_eq(eval, lhs, rhs),
            HirExprKind::PartsEq(lhs, rhs) => {
                let (left, right) = (self.eval(eval, lhs)?, self.eval(eval, rhs)?);
                self.parts_equal(eval, lhs.ty, left, right).map(condition)
            }
            HirExprKind::Tag(_) | HirExprKind::IsTag { .. } | HirExprKind::FromTag(_) => {
                self.eval_tag(eval, expr)
            }
            HirExprKind::Not(inner) => {
                let truthy = self.eval(eval, inner)?.truthy()?;
                Some(condition(!truthy))
            }
            HirExprKind::If { cond, then, els } => {
                if self.eval(eval, cond)?.truthy()? {
                    self.eval(eval, then)
                } else {
                    self.eval(eval, els)
                }
            }
            HirExprKind::Logic { and, lhs, rhs } => {
                // Like the lowered form: `rhs` itself when it decides.
                if self.eval(eval, lhs)?.truthy()? == *and {
                    self.eval(eval, rhs)
                } else {
                    Some(Value::Int(u64::from(!*and), 8))
                }
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => self.eval_match(eval, scrutinee, arms, els),
            HirExprKind::Local(id) => eval.frames.last()?.get(id).cloned(),
            HirExprKind::Deref(inner) => eval.subject(inner),
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(intrinsic),
                args,
                ..
            } => self.eval_intrinsic(eval, *intrinsic, args, expr.ty),
            HirExprKind::Call {
                callee: HirCallee::Func(key),
                args,
                ..
            } => self.eval_inline_call(eval, key, args),
            HirExprKind::Call { .. }
            | HirExprKind::Global(_)
            | HirExprKind::Str(_)
            | HirExprKind::Format(_)
            | HirExprKind::CompileError { .. }
            | HirExprKind::Unanswered
            | HirExprKind::Unset
            | HirExprKind::Assumed { .. }
            | HirExprKind::AssumedVariant { .. }
            | HirExprKind::Poison
            // Taken by `eval_address`.
            | HirExprKind::FuncRef(_)
            | HirExprKind::RefOf(_)
            | HirExprKind::Never(_)
            | HirExprKind::Bind { .. }
            | HirExprKind::Then { .. }
            | HirExprKind::Retype(_) => None,
        }
    }

    /// `lhs == rhs`, bit equality as lowered: both sides have one type, so
    /// equal values (an integer, the fields of an object, an enum's tag
    /// and payload) are equal bits. Not constant when either holds an
    /// address.
    fn eval_eq(&self, eval: &mut Eval, lhs: &HirExpr, rhs: &HirExpr) -> Option<Value> {
        let (left, right) = (self.eval(eval, lhs)?, self.eval(eval, rhs)?);
        if left.has_address() || right.has_address() || !left.is_shaped_like(&right) {
            return None;
        }
        Some(Value::Int(u64::from(left == right), 8))
    }

    /// Whether two `ty` values are equal part by part, as
    /// lowering compares them.
    fn parts_equal(&self, eval: &mut Eval, ty: TypeRef, left: Value, right: Value) -> Option<bool> {
        if !ty.is_ref {
            if let Some(hook) = self.facts.equality(ty.id) {
                let equal = self.eval_hook(eval, &hook.key, vec![left, right])?;
                let equal = match &hook.condition {
                    Some(key) => self.eval_hook(eval, key, vec![equal])?,
                    None => equal,
                };
                return equal.truthy();
            }
        }
        if !self.compares_parts(ty) {
            let comparable =
                !left.has_address() && !right.has_address() && left.is_shaped_like(&right);
            return comparable.then(|| left == right);
        }
        match (left, right) {
            (Value::Aggregate(left), Value::Aggregate(right)) => {
                let parts = match self.facts.types().kind(ty.id) {
                    // One that starts zeroed lists no elements.
                    TypeKind::Array { elem, .. } if left.len() == right.len() => {
                        if left.is_empty() {
                            return None;
                        }
                        vec![TypeRef::value(*elem); left.len()]
                    }
                    _ => match self.facts.layout(ty.id)? {
                        Layout::Object { fields } => fields.iter().map(|(_, ty)| *ty).collect(),
                        _ => return None,
                    },
                };
                if left.len() != parts.len() {
                    return None;
                }
                for ((left, right), part) in left.into_iter().zip(right).zip(parts) {
                    if !self.parts_equal(eval, part, left, right)? {
                        return Some(false);
                    }
                }
                Some(true)
            }
            (Value::Variant(left, _), Value::Variant(right, _)) if left != right => Some(false),
            (Value::Variant(index, Some(left)), Value::Variant(_, Some(right))) => {
                let Layout::Enum { variants, .. } = self.facts.layout(ty.id)? else {
                    return None;
                };
                let part = variants.get(index as usize)?.1?;
                self.parts_equal(eval, part, *left, *right)
            }
            (Value::Variant(_, None), Value::Variant(_, None)) => Some(true),
            _ => None,
        }
    }

    /// A call of the `=>` function `key` on values.
    fn eval_hook(&self, eval: &mut Eval, key: &FuncKey, args: Vec<Value>) -> Option<Value> {
        let callee = self.facts.func(key)?;
        // A `ref` is an address, which a value has none of.
        if callee
            .params
            .iter()
            .any(|param| callee.local(*param).ty.is_ref)
        {
            return None;
        }
        let frame = callee.params.iter().copied().zip(args).collect();
        self.expand(eval, key.def, frame, inline_body(callee)?)
    }

    /// A call to the `=>` function `key`: its body with the arguments bound.
    fn eval_inline_call(&self, eval: &mut Eval, key: &FuncKey, args: &[HirExpr]) -> Option<Value> {
        let callee = self.facts.func(key)?;
        let body = inline_body(callee)?;
        let mut frame = HashMap::default();
        for (param, arg) in callee.params.iter().zip(args) {
            match self.eval(eval, arg) {
                Some(value) => {
                    frame.insert(*param, value);
                }
                // Every argument is evaluated before the call: an unknown
                // one leaves its parameter unknown, and a panic in one is
                // reached.
                None if eval.partial && eval.panic.is_none() => {}
                None => return None,
            }
        }
        self.expand(eval, key.def, frame, body)
    }

    /// Evaluates the body of `def` (an inline constant or `=>` function)
    /// with `frame` bound; a definition already being expanded is not
    /// constant.
    fn expand(
        &self,
        eval: &mut Eval,
        def: DefId,
        frame: HashMap<LocalId, Value>,
        body: &HirExpr,
    ) -> Option<Value> {
        if eval.stack.contains(&def) {
            return None;
        }
        eval.stack.push(def);
        eval.frames.push(frame);
        let value = self.eval(eval, body);
        eval.frames.pop();
        eval.stack.pop();
        value
    }

    /// A value `match`: the chosen arm (its capture bound), else `els`.
    fn eval_match(
        &self,
        eval: &mut Eval,
        scrutinee: &HirExpr,
        arms: &[HirValueArm],
        els: &HirExpr,
    ) -> Option<Value> {
        let value = self.eval(eval, scrutinee)?;
        let patterns = arms.iter().map(|arm| &arm.pattern);
        let Some(index) = self.choose(eval, &value, patterns)? else {
            return self.eval(eval, els);
        };
        let arm = &arms[index];
        if let Some(capture) = arm.capture {
            // An address into the matched value is no constant, like `ref`.
            if arm.by_ref {
                return None;
            }
            let Value::Variant(_, Some(payload)) = value else {
                return None;
            };
            eval.frames.last_mut()?.insert(capture, *payload);
        }
        self.eval(eval, &arm.value)
    }

    fn eval_intrinsic(
        &self,
        eval: &mut Eval,
        intrinsic: Intrinsic,
        args: &[HirExpr],
        ty: TypeRef,
    ) -> Option<Value> {
        if matches!(intrinsic, Intrinsic::Panic | Intrinsic::CheckFailed) {
            // Reached with every condition on the way known: the
            // evaluation panics (`Standard`'s overflow checks).
            eval.panic = args
                .first()
                .and_then(literal_message)
                .map(ConstantPanic::Message);
            return None;
        }
        if let (Intrinsic::Int(op, _), [dividend, divisor]) = (intrinsic, args) {
            if op.is_division() {
                return self.eval_division(eval, op, dividend, divisor);
            }
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval(eval, arg)?);
        }
        if is_float_intrinsic(intrinsic) {
            return self.eval_float_intrinsic(intrinsic, &values, ty);
        }
        let width = self.int_width(ty)?;
        let mut ints = Vec::with_capacity(values.len());
        for value in values {
            let Value::Int(bits, arg_width) = value else {
                return None;
            };
            ints.push((bits, arg_width));
        }
        match (intrinsic, ints.as_slice()) {
            (Intrinsic::Int(NumOp::Negate, _), [(bits, _)]) => {
                fold_arith(NumOp::Sub, 0, *bits, width)
            }
            (Intrinsic::Int(NumOp::Not, _), [(bits, _)]) => {
                fold_arith(NumOp::Xor, *bits, u64::MAX, width)
            }
            (Intrinsic::Int(op, _), [(bits, operand_width)]) => {
                fold_unary(op, *bits, *operand_width)
            }
            (Intrinsic::Int(op, _), [(left, operand_width), (right, _)]) => {
                fold_arith(op, *left, *right, *operand_width)
            }
            (Intrinsic::Truncate | Intrinsic::ExtendZero, [(bits, _)]) => {
                Some(Value::Int(bits & mask_of(width), width))
            }
            (Intrinsic::ExtendSign, [(bits, from)]) => {
                let sign = 1u64 << (from - 1);
                let extended = if bits & sign == 0 {
                    *bits
                } else {
                    bits | !mask_of(*from)
                };
                Some(Value::Int(extended & mask_of(width), width))
            }
            _ => None,
        }
    }

    /// Float intrinsic or conversion `intrinsic` on `values`.
    fn eval_float_intrinsic(
        &self,
        intrinsic: Intrinsic,
        values: &[Value],
        ty: TypeRef,
    ) -> Option<Value> {
        let floats: Option<Vec<FloatBits>> = values
            .iter()
            .map(|value| match value {
                Value::Float(bits) => Some(*bits),
                _ => None,
            })
            .collect();
        let float = |bits: Option<FloatBits>| bits.map(Value::Float);
        match (intrinsic, values) {
            (Intrinsic::Float(op, _), _) => match floats.as_deref() {
                Some(&[value]) => float(fold_float_unary(op, value)),
                Some(&[left, right]) => fold_float_binary(op, left, right),
                Some(&[a, b, c]) if op == NumOp::MultiplyAdd => float(a.multiply_add(b, c)),
                _ => None,
            },
            (Intrinsic::FbitToBits(_), [Value::Float(bits)]) => {
                let width = bits.width().bits();
                u64::try_from(bits.to_bits())
                    .ok()
                    .map(|bits| Value::Int(bits, width))
            }
            (Intrinsic::BitsToFbit(_), [Value::Int(bits, _)]) => float(FloatBits::from_bits(
                self.float_width(ty)?,
                u128::from(*bits),
            )),
            (Intrinsic::IntToFloat | Intrinsic::UintToFloat, [Value::Int(bits, width)]) => {
                let (negative, magnitude) = if intrinsic == Intrinsic::IntToFloat {
                    let value = sign_extend(*bits, *width);
                    (value < 0, value.unsigned_abs())
                } else {
                    (false, *bits)
                };
                let to = self.float_width(ty)?;
                float(Some(FloatBits::from_int(
                    negative,
                    u128::from(magnitude),
                    to,
                )))
            }
            (Intrinsic::FloatToInt | Intrinsic::FloatToUint, [Value::Float(bits)]) => {
                let width = self.int_width(ty)?;
                let signed = intrinsic == Intrinsic::FloatToInt;
                Some(Value::Int(bits.to_int(width, signed), width))
            }
            (Intrinsic::FloatConvert, [Value::Float(bits)]) => {
                float(bits.convert(self.float_width(ty)?))
            }
            _ => None,
        }
    }

    /// A division or remainder: the divisor first, since a zero divisor
    /// panics whatever the dividend is, then the dividend. A panic is
    /// recorded in `eval` as the reason the value is not constant.
    fn eval_division(
        &self,
        eval: &mut Eval,
        op: NumOp,
        dividend: &HirExpr,
        divisor: &HirExpr,
    ) -> Option<Value> {
        let Value::Int(right, width) = self.eval(eval, divisor)? else {
            return None;
        };
        if let Some(panic) = division_panic(op, None, right, width) {
            eval.panic = Some(panic);
            return None;
        }
        let Value::Int(left, _) = self.eval(eval, dividend)? else {
            return None;
        };
        match eval_arith(op, left, right, width) {
            Ok(value) => value,
            Err(panic) => {
                eval.panic = Some(panic);
                None
            }
        }
    }

    /// A tag `number` as a constant of the tag type `ty`: the scalar,
    /// inside each one-field structure of the type.
    fn tag_constant(&self, number: u64, ty: TypeRef) -> Option<Value> {
        if let Some(width) = self.int_width(ty) {
            return Some(Value::Int(number, width));
        }
        let Layout::Object { fields } = self.facts.layout(ty.id)? else {
            return None;
        };
        let (_, inner) = fields.first()?;
        Some(Value::Aggregate(vec![self.tag_constant(number, *inner)?]))
    }

    /// The scalar bits of a constant of a tag type.
    fn tag_bits(value: &Value) -> Option<u64> {
        match value {
            Value::Int(bits, _) => Some(*bits),
            Value::Aggregate(fields) => match fields.as_slice() {
                [field] => Self::tag_bits(field),
                _ => None,
            },
            _ => None,
        }
    }

    /// `@tag`, `@is_tag` and `@from_tag` in the constant evaluator. A
    /// `@from_tag` number no variant has is not constant: it panics when
    /// it runs.
    fn eval_tag(&self, eval: &mut Eval, expr: &HirExpr) -> Option<Value> {
        match &expr.kind {
            HirExprKind::Tag(inner) => {
                let Value::Variant(index, _) = self.eval(eval, inner)? else {
                    return None;
                };
                let number = self.facts.layout(inner.ty.id)?.tag_number(index);
                self.tag_constant(number, expr.ty)
            }
            HirExprKind::IsTag { number, either } => {
                let number = Self::tag_bits(&self.eval(eval, number)?)?;
                let Layout::Enum { numbers, .. } = self.facts.layout(*either)? else {
                    return None;
                };
                Some(Value::Int(u64::from(numbers.contains(&number)), 8))
            }
            HirExprKind::FromTag(number) => {
                let number = Self::tag_bits(&self.eval(eval, number)?)?;
                let Layout::Enum { numbers, .. } = self.facts.layout(expr.ty.id)? else {
                    return None;
                };
                let index = numbers.iter().position(|&n| n == number)?;
                Some(Value::Variant(u32::try_from(index).ok()?, None))
            }
            _ => None,
        }
    }
}

/// The text of a `@panic` message written as a literal: a string, or a
/// format with no holes.
fn literal_message(message: &HirExpr) -> Option<String> {
    let bytes = match &message.kind {
        HirExprKind::Str(bytes) => bytes.clone(),
        HirExprKind::Format(format) if format.holes.is_empty() => format.pieces.concat(),
        _ => return None,
    };
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The value expression of a `=>` body (`{ out = expr }`).
fn inline_body(func: &HirFunc) -> Option<&HirExpr> {
    if !func.inline {
        return None;
    }
    let [HirStmt::Assign { place, value, .. }] = func.body.as_ref()?.stmts.as_slice() else {
        return None;
    };
    match (&place.kind, func.returns.as_slice()) {
        (HirExprKind::Local(id), [out]) if id == out => Some(value),
        _ => None,
    }
}
