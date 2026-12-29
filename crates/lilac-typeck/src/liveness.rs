//! Last uses: which reads of a whole local are the last on every path
//! from them, so the ownership pass may move a copyable value there
//! instead of copying it (`docs/moves-plan.md`, phase 3).
//!
//! It is a backward walk over the body, before the ownership pass: the
//! live set holds the locals some path from the current point still
//! reads. A whole assignment, a declaration or a capture ends a local's
//! value; `return` and `fail` read the outs, and the body's end the
//! success outs (all outs, to keep it simple). A loop is walked until the
//! set at its head stops changing; the sets only grow, so it ends.
//!
//! A read is named by its expression's number ([`HirBlock::number`]),
//! never its span: a desugaring gives one span to reads at different
//! points. It is a last use when in no round its local is live after it.
//! Counting too many reads only keeps a copy, so anything unsure counts
//! as a read.

use lilac_hir::{ExprId, HirBlock, HirCallee, HirExpr, HirExprKind, HirStmt, LocalId};
use lilac_span::hash::{HashMap, HashSet};

use crate::accesses::address;

/// The reads of a whole local that are its last on every path from them.
/// `body` is numbered.
pub(crate) fn last_uses(body: &HirBlock, outs: &[LocalId]) -> HashSet<ExprId> {
    let walk = Walk::run(body, outs, false);
    walk.seen.difference(&walk.live_after).copied().collect()
}

/// The locals live at the start of each block, and after each statement
/// (for one that leaves, where it goes), by [`address`]. `body` is
/// numbered.
pub(crate) fn live_at(body: &HirBlock, outs: &[LocalId]) -> HashMap<usize, Live> {
    Walk::run(body, outs, true).at
}

pub(crate) type Live = HashSet<LocalId>;

/// One enclosing loop: what is live after it (at a `break`) and at its
/// head (at a `continue`).
struct LoopLive {
    breaks: Live,
    continues: Live,
}

struct Walk {
    outs: Live,
    loops: Vec<LoopLive>,
    /// Every read of a whole local met.
    seen: HashSet<ExprId>,
    /// The reads met with their local live after them.
    live_after: HashSet<ExprId>,
    /// What [`live_at`] gives, when it asks.
    at: HashMap<usize, Live>,
    notes: bool,
}

impl Walk {
    fn run(body: &HirBlock, outs: &[LocalId], notes: bool) -> Self {
        let mut walk = Walk {
            outs: outs.iter().copied().collect(),
            loops: Vec::new(),
            seen: HashSet::default(),
            live_after: HashSet::default(),
            at: HashMap::default(),
            notes,
        };
        let end = walk.outs.clone();
        walk.block(body, end);
        walk
    }

    fn note(&mut self, at: usize, live: &Live) {
        if self.notes {
            self.at.entry(at).or_default().extend(live);
        }
    }

    /// The live set at the start of `block`, given `live` at its end.
    fn block(&mut self, block: &HirBlock, mut live: Live) -> Live {
        for stmt in block.stmts.iter().rev() {
            let leaves = stmt.ends_path();
            if !leaves {
                self.note(address(stmt), &live);
            }
            live = self.stmt(stmt, live);
            if leaves {
                self.note(address(stmt), &live);
            }
        }
        self.note(address(block), &live);
        live
    }

    fn stmt(&mut self, stmt: &HirStmt, mut live: Live) -> Live {
        match stmt {
            HirStmt::Let { local, value } => {
                live.remove(local);
                self.expr(value, live)
            }
            HirStmt::MultiLet { locals, call } => {
                for local in locals {
                    live.remove(local);
                }
                self.expr(call, live)
            }
            HirStmt::Assign { place, value, .. } => {
                let live = match place.kind {
                    HirExprKind::Local(local) => {
                        live.remove(&local);
                        live
                    }
                    _ => self.expr(place, live),
                };
                self.expr(value, live)
            }
            HirStmt::Drop { drops, .. } => {
                live.extend(drops.iter().map(|drop| drop.path.local));
                live
            }
            HirStmt::Expr(expr) => {
                if expr.ends_path() {
                    live.clear();
                }
                self.expr(expr, live)
            }
            // Where a value moves is decided as if there were no notes.
            HirStmt::Note(call) if self.notes => self.expr(call, live),
            HirStmt::Note(_) => live,
            HirStmt::Return(_) | HirStmt::Fail(_) => self.outs.clone(),
            HirStmt::Break(_) => self.loops.last().map_or(live, |frame| frame.breaks.clone()),
            HirStmt::Continue(_) => self
                .loops
                .last()
                .map_or(live, |frame| frame.continues.clone()),
            HirStmt::If { cond, then, els } => {
                let mut start = self.block(then, live.clone());
                start.extend(self.block(els, live));
                self.expr(cond, start)
            }
            HirStmt::Loop(body) => {
                let mut head = Live::default();
                loop {
                    self.loops.push(LoopLive {
                        breaks: live.clone(),
                        continues: head.clone(),
                    });
                    let start = self.block(body, head.clone());
                    self.loops.pop();
                    if start.is_subset(&head) {
                        return head;
                    }
                    head.extend(start);
                }
            }
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => {
                let mut start = self.block(els, live.clone());
                for arm in arms {
                    let mut arm_start = self.block(&arm.body, live.clone());
                    if let Some(capture) = arm.capture {
                        arm_start.remove(&capture);
                    }
                    start.extend(arm_start);
                }
                self.expr(scrutinee, start)
            }
            HirStmt::Block(block) => self.block(block, live),
        }
    }

    /// The live set before `expr`, given `live` after it. Operands are
    /// walked in reverse of the order the ownership pass reads them.
    #[allow(clippy::too_many_lines)] // One arm per expression kind.
    fn expr(&mut self, expr: &HirExpr, mut live: Live) -> Live {
        match &expr.kind {
            HirExprKind::Local(local) => {
                self.seen.insert(expr.id);
                if live.contains(local) {
                    self.live_after.insert(expr.id);
                }
                live.insert(*local);
                live
            }
            HirExprKind::Field { base: inner, .. }
            | HirExprKind::Deref(inner)
            | HirExprKind::Move(inner)
            | HirExprKind::RefOf(inner)
            | HirExprKind::Never(inner)
            | HirExprKind::Retype(inner)
            | HirExprKind::Not(inner)
            | HirExprKind::Tag(inner)
            | HirExprKind::Then { value: inner, .. }
            | HirExprKind::FromTag(inner)
            | HirExprKind::IsTag { number: inner, .. }
            | HirExprKind::Assumed {
                base: Some(inner), ..
            } => self.expr(inner, live),
            HirExprKind::Struct(values) => {
                for value in values.iter().rev() {
                    live = self.expr(value, live);
                }
                live
            }
            HirExprKind::Format(format) => {
                for hole in format.holes.iter().rev() {
                    live = self.expr(&hole.value, live);
                }
                live
            }
            HirExprKind::Variant { payload, .. } | HirExprKind::AssumedVariant { payload, .. } => {
                match payload {
                    Some(payload) => self.expr(payload, live),
                    None => live,
                }
            }
            HirExprKind::Call { callee, args, .. } => {
                for arg in args.iter().rev() {
                    live = self.expr(arg, live);
                }
                match callee {
                    HirCallee::Value(callee) => self.expr(callee, live),
                    HirCallee::Func(_) | HirCallee::Intrinsic(_) | HirCallee::Assumed { .. } => {
                        live
                    }
                }
            }
            HirExprKind::Eq(lhs, rhs) | HirExprKind::PartsEq(lhs, rhs) => {
                let live = self.expr(rhs, live);
                self.expr(lhs, live)
            }
            HirExprKind::Bind {
                locals,
                value,
                body,
                ..
            } => {
                let mut start = self.expr(body, live);
                for local in locals {
                    start.remove(local);
                }
                self.expr(value, start)
            }
            HirExprKind::If { cond, then, els } => {
                let mut start = self.expr(then, live.clone());
                start.extend(self.expr(els, live));
                self.expr(cond, start)
            }
            HirExprKind::Logic { lhs, rhs, .. } => {
                let mut start = self.expr(rhs, live.clone());
                start.extend(live);
                self.expr(lhs, start)
            }
            HirExprKind::Match {
                scrutinee,
                arms,
                els,
            } => {
                let mut start = self.expr(els, live.clone());
                for arm in arms {
                    let mut arm_start = self.expr(&arm.value, live.clone());
                    if let Some(capture) = arm.capture {
                        arm_start.remove(&capture);
                    }
                    start.extend(arm_start);
                }
                self.expr(scrutinee, start)
            }
            HirExprKind::Int(_)
            | HirExprKind::Float(_)
            | HirExprKind::Str(_)
            | HirExprKind::FuncRef(_)
            | HirExprKind::Const(_)
            | HirExprKind::Global(_)
            | HirExprKind::SizeOf(_)
            | HirExprKind::AlignOf(_)
            | HirExprKind::Unanswered
            | HirExprKind::Unset
            | HirExprKind::Assumed { base: None, .. }
            | HirExprKind::CompileError { .. }
            | HirExprKind::Poison => live,
        }
    }
}
