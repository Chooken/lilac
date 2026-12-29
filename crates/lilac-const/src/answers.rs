//! The walk over a checked body: it records what is known before the
//! program runs ([`Known`]) on the expressions lowering asks about, and
//! finds the operations that fail whenever they run.
//!
//! It visits what lowering lowers: an arm a constant condition rules out is
//! never compiled, so nothing in it is a mistake.

use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{ExprId, HirBlock, HirCallee, HirExpr, HirExprKind, HirPattern, HirStmt, Known};
use lilac_span::hash::HashMap;
use lilac_span::Span;
use lilac_ty::TypeKind;

use crate::int::{division_panic, mask_of};
use crate::{Choice, ConstantPanic, Evaluator, Facts, Value};

/// An operation that fails whenever it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bad {
    /// The index, the division or the `=>` call.
    pub span: Span,
    /// What is wrong with it.
    pub kind: BadKind,
}

/// What is wrong with a constant operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadKind {
    /// An `@array_at` index past the array's end: `E037`.
    Index {
        /// The index.
        index: u64,
        /// The array's length.
        len: u64,
    },
    /// A division, or a call of a `=>` function, that panics: `E085`.
    Panic(ConstantPanic),
    /// A global's initializer that is not constant: `E038`.
    Global,
    /// A global's initializer that holds the address of a `thread_local`,
    /// which each thread has its own of: `E038`.
    ThreadLocal,
}

/// What the walk over one body found.
#[derive(Debug, Default)]
pub struct Answers {
    /// What is known, by expression.
    pub known: HashMap<ExprId, Known>,
    /// The operations that fail, each once.
    pub bad: Vec<Bad>,
}

impl Answers {
    fn bad(&mut self, span: Span, kind: BadKind) {
        let bad = Bad { span, kind };
        if !self.bad.contains(&bad) {
            self.bad.push(bad);
        }
    }
}

impl<F: Facts> Evaluator<'_, F> {
    /// Walks the numbered `body`. When `unsure`, the body is a template
    /// (or uses code that did not check), so a condition with no value now
    /// may have one later: code behind one that reads no local is skipped.
    pub fn answers(&self, body: &HirBlock, unsure: bool) -> Answers {
        let mut walk = Walk::new(self, unsure);
        walk.block(body);
        walk.answers
    }

    /// [`Self::answers`] for a constant's value.
    pub fn answers_of(&self, value: &HirExpr, unsure: bool) -> Answers {
        let mut walk = Walk::new(self, unsure);
        walk.expr(value);
        walk.answers
    }
}

struct Walk<'e, 'a, F: Facts> {
    eval: &'e Evaluator<'a, F>,
    unsure: bool,
    answers: Answers,
}

impl<'e, 'a, F: Facts> Walk<'e, 'a, F> {
    fn new(eval: &'e Evaluator<'a, F>, unsure: bool) -> Self {
        Self {
            eval,
            unsure,
            answers: Answers::default(),
        }
    }

    fn block(&mut self, block: &HirBlock) {
        for stmt in &block.stmts {
            self.stmt(stmt);
            if self.leaves(stmt) {
                return;
            }
        }
    }

    /// Whether `stmt` is an `if` known to take a side that never gets to the
    /// statement after it, which lowering then leaves out.
    fn leaves(&self, stmt: &HirStmt) -> bool {
        let HirStmt::If { cond, then, els } = stmt else {
            return false;
        };
        let leaves = (then.never_finishes(), els.never_finishes());
        // Most have no such side, and need no answer.
        if leaves == (false, false) {
            return false;
        }
        match self.eval.outcome(cond) {
            Some(true) => leaves.0,
            Some(false) => leaves.1,
            None => false,
        }
    }

    fn stmt(&mut self, stmt: &HirStmt) {
        match stmt {
            HirStmt::Let { value, .. } | HirStmt::Expr(value) => self.expr(value),
            HirStmt::MultiLet { call, .. } => self.expr(call),
            HirStmt::Assign { place, value, .. } => {
                self.expr(place);
                self.expr(value);
            }
            HirStmt::Return(_)
            | HirStmt::Fail(_)
            | HirStmt::Break(_)
            | HirStmt::Continue(_)
            | HirStmt::Drop { .. }
            | HirStmt::Note(_) => {}
            HirStmt::If { cond, then, els } => match self.condition(cond) {
                Some(taken) => self.block(if taken { then } else { els }),
                None if self.skips(cond) => {}
                None => {
                    self.block(then);
                    self.block(els);
                }
            },
            HirStmt::Loop(body) | HirStmt::Block(body) => self.block(body),
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                let captures = |index: usize| arms[index].capture.is_some();
                let patterns = arms.iter().map(|arm| &arm.pattern);
                match self.arm(scrutinee, patterns, captures) {
                    Some(Some(index)) => self.block(&arms[index].body),
                    Some(None) => self.block(els),
                    None if self.skips(scrutinee) => {}
                    None => {
                        for arm in arms {
                            self.pattern(&arm.pattern);
                            self.block(&arm.body);
                        }
                        self.block(els);
                    }
                }
            }
        }
    }

    fn expr(&mut self, expr: &HirExpr) {
        match &expr.kind {
            HirExprKind::If { cond, then, els } => match self.condition(cond) {
                Some(taken) => self.expr(if taken { then } else { els }),
                None if self.skips(cond) => {}
                None => {
                    self.expr(then);
                    self.expr(els);
                }
            },
            HirExprKind::Logic { and, lhs, rhs } => match self.condition(lhs) {
                Some(left) if left != *and => {}
                None if self.skips(lhs) => {}
                _ => self.expr(rhs),
            },
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let captures = |index: usize| arms[index].capture.is_some();
                let patterns = arms.iter().map(|arm| &arm.pattern);
                match self.arm(scrutinee, patterns, captures) {
                    Some(Some(index)) => self.expr(&arms[index].value),
                    Some(None) => self.expr(els),
                    None if self.skips(scrutinee) => {}
                    None => {
                        for arm in arms {
                            self.pattern(&arm.pattern);
                            self.expr(&arm.value);
                        }
                        self.expr(els);
                    }
                }
            }
            HirExprKind::Call { callee, args, .. } => {
                match callee {
                    HirCallee::Intrinsic(intrinsic) => self.intrinsic(expr, *intrinsic, args),
                    // A `=>` body that divides by a constant argument (`a / 0`
                    // through an operator hook) panics at this call, since
                    // the body itself sees only parameters.
                    HirCallee::Func(key) => {
                        if let Some(panic) = self.eval.inline_call_panic(key, args) {
                            self.answers.bad(expr.span, BadKind::Panic(panic));
                        }
                    }
                    HirCallee::Value(_) | HirCallee::Assumed { .. } => {}
                }
                expr.parts(&mut |part| self.expr(part));
            }
            _ => expr.parts(&mut |part| self.expr(part)),
        }
    }

    /// The constant operands lowering asks for, and whether `call` fails.
    fn intrinsic(&mut self, call: &HirExpr, intrinsic: Intrinsic, args: &[HirExpr]) {
        match (intrinsic, args) {
            (Intrinsic::ArrayAt, [array, index]) => {
                let TypeKind::Array { len, .. } = *self.eval.facts().types().kind(array.ty.id)
                else {
                    return;
                };
                let known = self.int(index).zip(len.known());
                if let Some((value, len)) = known.filter(|(index, len)| index >= len) {
                    let kind = BadKind::Index { index: value, len };
                    self.answers.bad(index.span, kind);
                }
            }
            (Intrinsic::Int(op, _), [dividend, divisor]) if op.is_division() => {
                let (left, right) = (self.int(dividend), self.int(divisor));
                let Some(width) = self.eval.int_width(divisor.ty) else {
                    return;
                };
                let panic = right.and_then(|right| {
                    let mask = mask_of(width);
                    division_panic(op, left.map(|left| left & mask), right & mask, width)
                });
                if let Some(panic) = panic {
                    self.answers.bad(call.span, BadKind::Panic(panic));
                }
            }
            _ => {}
        }
    }

    /// The bits of `expr` when it is a constant integer.
    fn int(&mut self, expr: &HirExpr) -> Option<u64> {
        let Value::Int(bits, _) = self.eval.constant(expr)? else {
            return None;
        };
        self.know(expr, Known::Int(bits));
        Some(bits)
    }

    /// Which way a branch on `cond` goes, when known. What of it runs is
    /// walked.
    fn condition(&mut self, cond: &HirExpr) -> Option<bool> {
        let constant = self.eval.constant(cond).and_then(|value| value.truthy());
        let taken = constant.or_else(|| self.eval.outcome(cond));
        if constant.is_none() {
            self.expr(cond);
        }
        let taken = taken?;
        let runs = constant.is_none();
        self.know(cond, Known::Goes { taken, runs });
        Some(taken)
    }

    /// The arm a `match` on `scrutinee` takes, when known (`None` in it is
    /// the `else`). The scrutinee of a known one runs only for a capture.
    fn arm<'p>(
        &mut self,
        scrutinee: &HirExpr,
        patterns: impl Iterator<Item = &'p HirPattern>,
        captures: impl Fn(usize) -> bool,
    ) -> Option<Choice> {
        let choice = self.eval.constant_choice(scrutinee, patterns);
        if choice.is_none_or(|choice| choice.is_some_and(captures)) {
            self.expr(scrutinee);
        }
        self.know(scrutinee, Known::Arm(choice?));
        choice
    }

    /// The test of a literal pattern runs.
    fn pattern(&mut self, pattern: &HirPattern) {
        pattern.parts(&mut |test| self.expr(test));
    }

    /// Whether the code behind `cond`, which has no value, may be ruled
    /// out by one it has later.
    fn skips(&self, cond: &HirExpr) -> bool {
        self.unsure && may_be_constant(cond)
    }

    /// Notes what is known of `expr`, by its number. One without a number is left
    /// out, since its answer would be that of all others without one. Only code
    /// that is never lowered has such a condition.
    fn know(&mut self, expr: &HirExpr, known: Known) {
        if expr.id == ExprId::NONE {
            debug_assert!(self.unsure, "{:?} has no number", expr.span);
            return;
        }
        self.answers.known.insert(expr.id, known);
    }
}

/// Whether `cond` might be a constant condition: it reads no local.
fn may_be_constant(cond: &HirExpr) -> bool {
    let mut reads_local = false;
    cond.walk(&mut |expr| {
        reads_local |= matches!(expr.kind, HirExprKind::Local(_) | HirExprKind::Global(_));
    });
    !reads_local
}
