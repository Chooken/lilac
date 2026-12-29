//! Statements and control flow: blocks, `if`, `match`, loops and
//! assignment, and the value forms of `if` and `match`.

use lilac_hir::intrinsics::Intrinsic;
use lilac_hir::{
    HirArm, HirBlock, HirCallee, HirDrop, HirExpr, HirExprKind, HirFunc, HirLocal, HirOld, HirPath,
    HirPattern, HirStmt, HirValueArm, Known, Layout, LocalId,
};
use lilac_ir::{ArithOp, LirCallee, LirConst, LirInst, LirOperand, LirTerm, LirTy, PlaceName, Reg};
use lilac_span::Span;
use lilac_ty::TypeRef;

use crate::{end_of, stmt_span, FnState, Lower, Place, Scope};

impl Lower<'_> {
    pub(crate) fn lower_block(&mut self, state: &mut FnState, func: &HirFunc, block: &HirBlock) {
        state.scopes.push(Scope::default());
        for stmt in &block.stmts {
            if !state.open {
                // A known condition may leave here, and the rest be checked
                // only against what its test says.
                break;
            }
            self.lower_stmt(state, func, stmt);
        }
        if state.open {
            let index = state.scopes.len() - 1;
            self.drop_scope(state, index, end_of(block.span));
        }
        state.scopes.pop();
    }

    /// Binds `local` to `value`.
    fn bind_local(&mut self, state: &mut FnState, func: &HirFunc, local: LocalId, value: &HirExpr) {
        let place = self.declare(state, func, local);
        if matches!(value.kind, HirExprKind::Unset) {
            return;
        }
        let operand = self.read(state, func, value);
        state.emit(LirInst::CopyPlace {
            src: operand,
            dst: place,
            span: value.span,
        });
        if !func.flags.is_empty() {
            Self::mark(state, func, &HirPath::local(local), true, value.span);
        }
    }

    /// Binds `locals` to the first outs of `call`.
    fn bind_outs(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        locals: &[LocalId],
        call: &HirExpr,
    ) {
        let places: Vec<PlaceName> = locals
            .iter()
            .map(|id| self.declare(state, func, *id))
            .collect();
        if let HirExprKind::Call {
            callee: callee @ (HirCallee::Func(_) | HirCallee::Value(_)),
            args,
            rest,
        } = &call.kind
        {
            // `rest` holds every out after the first; the locals
            // bind a prefix, and the outs past them drop.
            let unbound = &rest[places.len().saturating_sub(1).min(rest.len())..];
            let extra: Vec<PlaceName> = unbound
                .iter()
                .map(|ty| self.tmp(state, *ty, call.span))
                .collect();
            let outs: Vec<PlaceName> = places.iter().chain(&extra).cloned().collect();
            self.emit_call(state, func, callee, args, &outs, call.span);
            self.own_rest(state, &extra, unbound);
        } else {
            let operand = self.read(state, func, call);
            state.emit(LirInst::CopyPlace {
                src: operand,
                dst: places[0].clone(),
                span: call.span,
            });
        }
        for id in locals {
            Self::mark(state, func, &HirPath::local(*id), true, call.span);
        }
    }

    /// `body` with `locals` bound to `value` first, in a scope of its own:
    /// what it still owns drops once the value is taken.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn bind_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        locals: &[LocalId],
        value: &HirExpr,
        body: &HirExpr,
        drops: &[HirDrop],
    ) -> LirOperand {
        let result = self.tmp(state, body.ty, body.span);
        state.scopes.push(Scope::default());
        match locals {
            [local] => self.bind_local(state, func, *local, value),
            locals => self.bind_outs(state, func, locals, value),
        }
        let operand = self.read(state, func, body);
        state.emit(LirInst::CopyPlace {
            src: operand,
            dst: result.clone(),
            span: body.span,
        });
        self.lower_drops(state, func, drops, body.span);
        let scope = state.scopes.len() - 1;
        self.drop_scope(state, scope, body.span);
        state.scopes.pop();
        self.own_temp(state, &result, body.ty);
        LirOperand::Place(result)
    }

    /// `value`, kept in `slot` while `effects` run.
    pub(crate) fn then_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        slot: LocalId,
        value: &HirExpr,
        effects: &[HirStmt],
    ) -> LirOperand {
        let Some(kept) = state.places.get(&slot).cloned() else {
            lilac_error::bug!(value.span, "an undeclared slot");
        };
        let copy = |src: LirOperand, dst: PlaceName| LirInst::CopyPlace {
            src,
            dst,
            span: value.span,
        };
        let operand = self.read(state, func, value);
        state.emit(copy(operand, kept.clone()));
        for effect in effects {
            self.lower_stmt(state, func, effect);
        }
        let result = self.tmp(state, value.ty, value.span);
        state.emit(copy(LirOperand::Place(kept), result.clone()));
        self.own_temp(state, &result, value.ty);
        LirOperand::Place(result)
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn lower_stmt(&mut self, state: &mut FnState, func: &HirFunc, stmt: &HirStmt) {
        let scope = state.scopes.len() - 1;
        let mark = state.scopes[scope].temps.len();
        match stmt {
            HirStmt::Let { local, value } => self.bind_local(state, func, *local, value),
            HirStmt::MultiLet { locals, call } => self.bind_outs(state, func, locals, call),
            HirStmt::Assign { place, value, old } => {
                self.lower_assign(state, func, place, value, old);
            }
            HirStmt::Drop { drops, span } => self.lower_drops(state, func, drops, *span),
            HirStmt::Expr(expr) => match &expr.kind {
                HirExprKind::Call { callee, args, .. } if expr.ty.is_error() => {
                    if let HirCallee::Intrinsic(intrinsic) = callee {
                        let _ =
                            self.lower_intrinsic(state, func, *intrinsic, args, expr.ty, expr.span);
                    } else {
                        self.emit_call(state, func, callee, args, &[], expr.span);
                    }
                }
                HirExprKind::CompileError { msg, msg_span } => {
                    state.emit(LirInst::CompileError {
                        msg: msg.clone(),
                        msg_span: *msg_span,
                        call_span: expr.span,
                    });
                }
                _ => {
                    let _ = self.value(state, func, expr);
                }
            },
            HirStmt::Return(span) | HirStmt::Fail(span) => {
                for index in (0..state.scopes.len()).rev() {
                    self.drop_scope(state, index, *span);
                }
                state.end(LirTerm::Return { span: *span });
            }
            HirStmt::Break(span) | HirStmt::Continue(span) => {
                let Some((head, exit, depth)) = state.loops.last().cloned() else {
                    lilac_error::bug!(*span, "break or continue outside a loop");
                };
                for index in (depth..state.scopes.len()).rev() {
                    self.drop_scope(state, index, *span);
                }
                let target = if matches!(stmt, HirStmt::Break(_)) {
                    exit
                } else {
                    head
                };
                state.branch(&target, *span);
            }
            HirStmt::If { cond, then, els } => {
                // A known condition lowers only its live arm, after what
                // of the condition runs.
                if let Some(taken) = self.known_condition(state, func, cond) {
                    self.lower_block(state, func, if taken { then } else { els });
                    // A `@compile_error` leaves the path open, so that the
                    // rest can report its own.
                    if state.open && func.ruled_out.contains(&cond.span) {
                        state.end(LirTerm::Unreachable { span: cond.span });
                    }
                } else {
                    self.lower_if(state, func, cond, then, els);
                }
            }
            HirStmt::Loop(body) => {
                let (head, exit) = (state.label(), state.label());
                state.branch(&head, body.span);
                state.at(head.clone());
                state
                    .loops
                    .push((head.clone(), exit.clone(), state.scopes.len()));
                self.lower_block(state, func, body);
                state.loops.pop();
                state.branch(&head, body.span);
                state.at(exit);
            }
            HirStmt::Match {
                scrutinee,
                arms,
                els,
            } => self.lower_match(state, func, scrutinee, arms, els),
            HirStmt::Block(block) => self.lower_block(state, func, block),
            HirStmt::Note(call) => self.lower_note(state, func, call),
        }
        if state.open {
            let temps: Vec<(PlaceName, TypeRef)> = state.scopes[scope].temps[mark..]
                .iter()
                .rev()
                .cloned()
                .collect();
            let span = stmt_span(stmt);
            for (place, ty) in temps {
                self.drop_place(state, &Place::Direct(place), ty, span);
            }
        }
        state.scopes[scope].temps.truncate(mark);
    }

    /// Which way a branch on `cond` goes, when typeck knows
    /// ([`Known::Goes`]): a condition that is not constant is lowered first
    /// for its effects (its value is not needed). `None` lowers nothing.
    fn known_condition(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        cond: &HirExpr,
    ) -> Option<bool> {
        let Some(Known::Goes { taken, runs }) = cond.known else {
            return None;
        };
        if runs {
            self.value_reg(state, func, cond);
        }
        Some(taken)
    }

    pub(crate) fn lower_if(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        cond: &HirExpr,
        then: &HirBlock,
        els: &HirBlock,
    ) {
        let cond = self.value_reg(state, func, cond);
        let (then_label, els_label, join) = (state.label(), state.label(), state.label());
        state.end(LirTerm::BranchIf {
            cond,
            then: then_label.clone(),
            els: Some(els_label.clone()),
            span: then.span,
        });
        state.at(then_label);
        self.lower_block(state, func, then);
        state.branch(&join, then.span);
        state.at(els_label);
        self.lower_block(state, func, els);
        state.branch(&join, els.span);
        state.at(join);
    }

    /// `place = value`: the value is evaluated, the old value handled as
    /// `old` says, then the new one moves in (and the place's drop flags
    /// are set).
    pub(crate) fn lower_assign(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        place: &HirExpr,
        value: &HirExpr,
        old: &HirOld,
    ) {
        if let HirOld::Taken { may_overlap } = old {
            self.assign_taking(state, func, place, value, *may_overlap);
            return;
        }
        let ty = place.ty;
        let operand = self.read(state, func, value);
        let operand = if self.branches(place) {
            LirOperand::Place(self.fresh_place(state, operand, ty, value.span))
        } else {
            operand
        };
        let target = self.place_of(state, func, place);
        let override_ = self
            .hir
            .hooks
            .get(&ty.id)
            .and_then(|hooks| hooks.override_.clone())
            .filter(|_| !ty.is_ref);
        let drops = self.needs_drop(ty);
        match old {
            HirOld::Full | HirOld::Maybe(_) if override_.is_none() && !drops => {
                state.write(&target, operand, value.span);
            }
            HirOld::Empty(old) if old.is_empty() => state.write(&target, operand, value.span),
            HirOld::Empty(old) => {
                // The drops may branch, so the value waits in a place.
                let new = self.fresh_place(state, operand, ty, value.span);
                self.lower_drops(state, func, old, place.span);
                state.write(&target, LirOperand::Place(new), value.span);
            }
            HirOld::Full => {
                let new = self.fresh_place(state, operand, ty, value.span);
                self.replace(state, &target, ty, &new, place.span, value.span);
            }
            HirOld::Maybe(flag) => {
                let new = self.fresh_place(state, operand, ty, value.span);
                let Some(flag) = state.places.get(flag).cloned() else {
                    lilac_error::bug!(place.span, "an undeclared drop flag");
                };
                let flag = state.read_place(&Place::Direct(flag), &LirTy::Bit(8), place.span);
                let cond = state.reg_of(flag, &LirTy::Bit(8), place.span);
                let (full, empty, join) = (state.label(), state.label(), state.label());
                state.end(LirTerm::BranchIf {
                    cond,
                    then: full.clone(),
                    els: Some(empty.clone()),
                    span: place.span,
                });
                state.at(full);
                self.replace(state, &target, ty, &new, place.span, value.span);
                state.branch(&join, place.span);
                state.at(empty);
                state.write(&target, LirOperand::Place(new), value.span);
                state.branch(&join, place.span);
                state.at(join);
            }
            HirOld::Taken { .. } => lilac_error::bug!(place.span, "lowered above"),
        }
        Self::mark_expr(state, func, place, true);
    }

    /// `place = place op right`, where the operator takes the value at the
    /// place ([`HirOld::Taken`]), but a copy where `right` points into it.
    fn assign_taking(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        place: &HirExpr,
        value: &HirExpr,
        may_overlap: bool,
    ) {
        let (ty, span) = (place.ty, value.span);
        let HirExprKind::Call { callee, args, .. } = &value.kind else {
            lilac_error::bug!(span, "no operator takes the old value");
        };
        let (HirCallee::Func(key), [_, right]) = (callee, args.as_slice()) else {
            lilac_error::bug!(span, "no operator hook takes the old value");
        };
        let right_place = self.arg(state, func, right);
        let target = self.place_of(state, func, place);
        let left = self.tmp(state, ty, span);
        let lir = self.lir_ty(ty);

        let overlaps = may_overlap.then(|| {
            let test = self.overlap(state, (&target, ty), (&right_place, right.ty), span);
            let kept = state.tmp_lir(LirTy::Bit(8), span);
            state.emit(LirInst::CopyPlace {
                src: LirOperand::Reg(test.clone()),
                dst: kept.clone(),
                span,
            });
            let (copy, take, join) = (state.label(), state.label(), state.label());
            state.end(LirTerm::BranchIf {
                cond: test,
                then: copy.clone(),
                els: Some(take.clone()),
                span,
            });
            state.at(copy);
            let copied = self.copy_out(state, &target, ty, span);
            state.emit(LirInst::CopyPlace {
                src: copied,
                dst: left.clone(),
                span,
            });
            state.branch(&join, span);
            state.at(take);
            state.read_into(&target, &lir, &left, span);
            state.branch(&join, span);
            state.at(join);
            kept
        });
        if overlaps.is_none() {
            state.read_into(&target, &lir, &left, span);
        }

        let new = self.tmp(state, ty, span);
        let operator = self.symbol(key);
        state.emit(LirInst::Call {
            func: LirCallee::Func(operator),
            ins: vec![left, right_place],
            outs: vec![new.clone()],
            span,
        });

        if let Some(overlaps) = overlaps {
            let cond = state.reg_of(LirOperand::Place(overlaps), &LirTy::Bit(8), span);
            let (full, join) = (state.label(), state.label());
            state.end(LirTerm::BranchIf {
                cond,
                then: full.clone(),
                els: Some(join.clone()),
                span,
            });
            state.at(full);
            self.drop_place(state, &target, ty, place.span);
            state.branch(&join, span);
            state.at(join);
        }
        state.write(&target, LirOperand::Place(new), span);
    }

    /// Whether what the reference in `right` points at shares a byte with
    /// the value at `target`.
    fn overlap(
        &mut self,
        state: &mut FnState,
        (target, ty): (&Place, TypeRef),
        (right, right_ty): (&PlaceName, TypeRef),
        span: Span,
    ) -> Reg {
        let target = self.ref_place(state, target, ty, span);
        let (pointer, other) = (self.lir_ty(ty).to_ref(), self.lir_ty(right_ty));
        let target = state.reg_of(LirOperand::Place(target), &pointer, span);
        let right = state.reg_of(LirOperand::Place(right.clone()), &other, span);
        let target = state.bitcast(target, LirTy::BitNative, span);
        let right = state.bitcast(right, LirTy::BitNative, span);
        let mut arith = |op, lhs: &Reg, rhs: &Reg, ty| {
            let dst = state.reg();
            state.emit(LirInst::Arith {
                op,
                lhs: lhs.clone(),
                rhs: rhs.clone(),
                dst: dst.clone(),
                ty,
                span,
            });
            dst
        };
        if ty.id == right_ty.id {
            return arith(ArithOp::Eq, &target, &right, LirTy::Bit(8));
        }

        // One starts inside the other, by a distance that wraps.
        let after = arith(ArithOp::ISub, &right, &target, LirTy::BitNative);
        let before = arith(ArithOp::ISub, &target, &right, LirTy::BitNative);
        let sizes = [ty, right_ty.deref()].map(|ty| {
            let lir = self.lir_ty(ty);
            let size = self.lir_size_align(&lir).size;
            let size = state.constant(LirConst::Int(size), LirTy::BitNative, span);
            state.reg_of(size, &LirTy::BitNative, span)
        });
        let mut less = |lhs: Reg, rhs: Reg, op| {
            let dst = state.reg();
            state.emit(LirInst::Arith {
                op,
                lhs,
                rhs,
                dst: dst.clone(),
                ty: LirTy::Bit(8),
                span,
            });
            dst
        };
        let [size, right_size] = sizes;
        let inside = less(after, size, ArithOp::ILtU);
        let around = less(before, right_size, ArithOp::ILtU);
        less(inside, around, ArithOp::Or)
    }

    /// Replaces the full value at `target` with the one at `new`:
    /// `@on_override(ref old, ref new)`, the old value's drop, the write.
    fn replace(
        &mut self,
        state: &mut FnState,
        target: &Place,
        ty: TypeRef,
        new: &PlaceName,
        span: Span,
        write_span: Span,
    ) {
        let override_ = self
            .hir
            .hooks
            .get(&ty.id)
            .and_then(|hooks| hooks.override_.clone())
            .filter(|_| !ty.is_ref);
        if let Some(hook) = override_ {
            let old_ref = self.ref_place(state, target, ty, span);
            let new_ref = self.ref_place(state, &Place::Direct(new.clone()), ty, span);
            let symbol = self.symbol(&hook);
            state.emit(LirInst::Call {
                func: LirCallee::Func(symbol),
                ins: vec![old_ref, new_ref],
                outs: Vec::new(),
                span,
            });
        }
        self.drop_place(state, target, ty, span);
        state.write(target, LirOperand::Place(new.clone()), write_span);
    }

    pub(crate) fn lower_match(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
        arms: &[HirArm],
        els: &HirBlock,
    ) {
        if let Some(Known::Arm(choice)) = scrutinee.known {
            // A constant scrutinee lowers only the chosen arm.
            let Some(arm) = choice.map(|index| &arms[index]) else {
                self.lower_block(state, func, els);
                return;
            };
            let subject = match arm.capture {
                Some(_) => {
                    let (subject, _) = self.subject(state, func, scrutinee);
                    let owned = self.detach(state, scrutinee, &subject, std::iter::once(arm.moves));
                    Some((subject, owned))
                }
                None => None,
            };
            let (subject, owned) = match subject {
                Some((subject, owned)) => (Some(subject), owned),
                None => (None, None),
            };
            self.lower_arm(state, func, scrutinee, subject.as_ref(), arm, owned);
            return;
        }
        let (subject, is_enum) = self.subject(state, func, scrutinee);
        let owned = self.detach(state, scrutinee, &subject, arms.iter().map(|arm| arm.moves));
        let join = state.label();
        let els_label = state.label();
        let mut next = state.label();
        state.branch(&next, scrutinee.span);
        for (index, arm) in arms.iter().enumerate() {
            state.at(next);
            let body = state.label();
            next = if index + 1 == arms.len() {
                els_label.clone()
            } else {
                state.label()
            };
            let span = scrutinee.span;
            let test = self.arm_test(
                state,
                func,
                &subject,
                scrutinee.ty,
                is_enum,
                &arm.pattern,
                span,
            );
            state.end(LirTerm::BranchIf {
                cond: test,
                then: body.clone(),
                els: Some(next.clone()),
                span: arm.body.span,
            });
            state.at(body);
            self.lower_arm(state, func, scrutinee, Some(&subject), arm, owned.clone());
            state.branch(&join, arm.body.span);
        }
        if arms.is_empty() {
            state.at(next);
            state.branch(&els_label, els.span);
        }
        state.at(els_label);
        state.scopes.push(Scope {
            temps: owned.into_iter().collect(),
        });
        self.lower_block(state, func, els);
        if state.open {
            let index = state.scopes.len() - 1;
            self.drop_scope(state, index, end_of(els.span));
        }
        state.scopes.pop();
        state.branch(&join, els.span);
        state.at(join);
    }

    /// One statement `match` arm, its capture bound from `subject`. `owned`
    /// is the matched temporary when this arm drops it (another arm moves
    /// its payload out, so the statement does not).
    fn lower_arm(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
        subject: Option<&Place>,
        arm: &HirArm,
        owned: Option<(PlaceName, TypeRef)>,
    ) {
        let owned = owned.filter(|_| !arm.moves);
        state.scopes.push(Scope {
            temps: owned.into_iter().collect(),
        });
        if let (Some(capture), Some(subject)) = (arm.capture, subject) {
            self.bind_capture(
                state,
                func,
                scrutinee,
                subject,
                &arm.pattern,
                Binding::of(arm.moves, arm.by_ref),
                capture,
            );
        }
        for stmt in &arm.body.stmts {
            if !state.open {
                break;
            }
            self.lower_stmt(state, func, stmt);
        }
        if state.open {
            let index = state.scopes.len() - 1;
            self.drop_scope(state, index, end_of(arm.body.span));
        }
        state.scopes.pop();
    }

    /// When an arm moves the payload out of a matched temporary, the
    /// statement no longer drops it: the arms that do not move drop it
    /// instead. Returns it then (when it needs a drop).
    pub(crate) fn detach(
        &mut self,
        state: &mut FnState,
        scrutinee: &HirExpr,
        subject: &Place,
        mut moves: impl Iterator<Item = bool>,
    ) -> Option<(PlaceName, TypeRef)> {
        if scrutinee.is_place() || !moves.any(|moves| moves) {
            return None;
        }
        let Place::Direct(name) = subject else {
            return None;
        };
        Self::take_temp(state, name);
        self.needs_drop(scrutinee.ty)
            .then(|| (name.clone(), scrutinee.ty))
    }

    /// The place a `match` inspects (fresh values spill into a temp).
    pub(crate) fn subject(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
    ) -> (Place, bool) {
        let is_enum = matches!(self.layout(scrutinee.ty.id), Some(Layout::Enum { .. }));
        if scrutinee.is_place() {
            return (self.place_of(state, func, scrutinee), is_enum);
        }
        let operand = self.value(state, func, scrutinee);
        let place = self.spill(state, operand, scrutinee.ty, scrutinee.span);
        (Place::Direct(place), is_enum)
    }

    /// `&test: #bit8` for one arm pattern.
    /// Whether the value at `subject` takes the arm of `pattern`: a
    /// comparison by `==`, or [`Self::pattern_test`].
    #[allow(clippy::too_many_arguments)]
    fn arm_test(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        subject: &Place,
        ty: TypeRef,
        is_enum: bool,
        pattern: &HirPattern,
        span: Span,
    ) -> Reg {
        let HirPattern::Eql {
            subject: local,
            test,
        } = pattern
        else {
            return self.pattern_test(state, subject, ty, is_enum, pattern, span);
        };
        let address = self.ref_place(state, subject, ty, span);
        state.places.insert(*local, address);
        // What the comparison makes (a `String` of the literal) drops
        // before the branch.
        state.scopes.push(Scope::default());
        let value = self.value(state, func, test);
        let bit8 = LirTy::Bit(8);
        let result = state.tmp_lir(bit8.clone(), span);
        state.emit(LirInst::CopyPlace {
            src: value,
            dst: result.clone(),
            span,
        });
        let index = state.scopes.len() - 1;
        self.drop_scope(state, index, test.span);
        state.scopes.pop();
        state.reg_of(LirOperand::Place(result), &bit8, span)
    }

    pub(crate) fn pattern_test(
        &mut self,
        state: &mut FnState,
        subject: &Place,
        ty: TypeRef,
        is_enum: bool,
        pattern: &HirPattern,
        span: Span,
    ) -> Reg {
        let (value, constant, lir) = if is_enum {
            let HirPattern::Variant(index) = pattern else {
                lilac_error::bug!(span, "byte pattern on an either");
            };
            let Some(layout @ Layout::Enum { tag, .. }) = self.layout(ty.id) else {
                lilac_error::bug!(span, "either without a layout");
            };
            let number = layout.tag_number(*index);
            let tag = self.lir_ty(TypeRef::value(*tag));
            let value = state.reg();
            state.emit(LirInst::Field {
                obj: subject.name().to_owned(),
                name: "tag".to_owned(),
                idx: 0,
                dst: value.clone(),
                ty: tag.clone(),
                span,
            });
            (value, LirConst::Int(number), tag)
        } else {
            let HirPattern::Int(bits) = pattern else {
                lilac_error::bug!(span, "tag pattern on a bit scrutinee");
            };
            let lir = self.lir_ty(ty);
            let value = state.read_place(subject, &lir, span);
            let value = state.reg_of(value, &lir, span);
            (value, LirConst::Int(*bits), lir)
        };
        let constant_reg = state.reg();
        state.emit(LirInst::Const {
            dst: constant_reg.clone(),
            value: constant,
            ty: lir,
            span,
        });
        let test = state.reg();
        state.emit(LirInst::Arith {
            op: ArithOp::Eq,
            lhs: value,
            rhs: constant_reg,
            dst: test.clone(),
            ty: LirTy::Bit(8),
            span,
        });
        test
    }

    /// Initializes a capture local from the matched payload, as `binding`
    /// says: moved out (which empties the scrutinee), copied, or the
    /// payload slot's address.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn bind_capture(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
        subject: &Place,
        pattern: &HirPattern,
        binding: Binding,
        capture: LocalId,
    ) {
        let HirPattern::Variant(index) = pattern else {
            lilac_error::bug!(Span::dummy(), "capture on a byte pattern");
        };
        let place = self.declare(state, func, capture);
        let HirLocal {
            ty: capture_ty,
            span,
            ..
        } = *func.local(capture);
        let (field, name) = self.payload_field(scrutinee.ty.id, *index);
        let payload_ty = match binding {
            Binding::Address => capture_ty.deref(),
            Binding::Move | Binding::Copy => capture_ty,
        };
        let payload = self.field_place(state, subject, field, &name, payload_ty, span);
        match binding {
            Binding::Move => {
                let lir = self.lir_ty(capture_ty);
                state.read_into(&payload, &lir, &place, span);
                Self::mark_expr(state, func, scrutinee, false);
            }
            Binding::Copy => {
                let value = self.copy_out(state, &payload, capture_ty, span);
                state.emit(LirInst::CopyPlace {
                    src: value,
                    dst: place,
                    span,
                });
            }
            Binding::Address => {
                // The tag stays, and a write through the capture is a
                // whole payload into a slot of its own layout, so the enum
                // is still a whole value of this variant (`==` is a
                // `memcmp`).
                let lir = self.lir_ty(capture_ty);
                let address = Self::address_of(state, &payload, lir, span);
                state.emit(LirInst::CopyPlace {
                    src: address,
                    dst: place,
                    span,
                });
            }
        }
        if !func.flags.is_empty() {
            Self::mark(state, func, &HirPath::local(capture), true, span);
        }
    }

    /// Whether lowering `expr` creates blocks (an integer division may: its
    /// checks branch to a panic).
    pub(crate) fn branches(&self, expr: &HirExpr) -> bool {
        let mut found = false;
        expr.walk(&mut |e| match &e.kind {
            HirExprKind::If { .. }
            | HirExprKind::Match { .. }
            | HirExprKind::Logic { .. }
            | HirExprKind::Call {
                callee:
                    HirCallee::Intrinsic(
                        Intrinsic::ArrayAt | Intrinsic::FormatArgsPiece | Intrinsic::FormatArgsHole,
                    ),
                ..
            } => {
                found = true;
            }
            HirExprKind::Call {
                callee: HirCallee::Intrinsic(Intrinsic::Int(op, _)),
                ..
            } => {
                found |= op.is_division();
            }
            HirExprKind::Const(def) => {
                if let Some(value) = self.hir.consts.get(def) {
                    found |= self.branches(value);
                }
            }
            _ => {}
        });
        found
    }

    /// Evaluates `value` in its own scope and moves it into `result`.
    pub(crate) fn region(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        value: &HirExpr,
        result: &PlaceName,
    ) {
        state.scopes.push(Scope::default());
        let operand = self.read(state, func, value);
        state.emit(LirInst::CopyPlace {
            src: operand,
            dst: result.clone(),
            span: value.span,
        });
        let index = state.scopes.len() - 1;
        self.drop_scope(state, index, value.span);
        state.scopes.pop();
    }

    pub(crate) fn lower_match_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        scrutinee: &HirExpr,
        arms: &[HirValueArm],
        els: &HirExpr,
    ) -> LirOperand {
        let span = expr.span;
        let result = self.tmp(state, expr.ty, span);
        if let Some(Known::Arm(choice)) = scrutinee.known {
            // A constant scrutinee lowers only the chosen arm.
            match choice.map(|index| &arms[index]) {
                Some(arm) => {
                    let subject = match arm.capture {
                        Some(_) => {
                            let (subject, _) = self.subject(state, func, scrutinee);
                            let owned =
                                self.detach(state, scrutinee, &subject, std::iter::once(arm.moves));
                            (Some(subject), owned)
                        }
                        None => (None, None),
                    };
                    self.value_arm(
                        state,
                        func,
                        scrutinee,
                        subject.0.as_ref(),
                        arm,
                        subject.1,
                        &result,
                    );
                }
                None => self.region(state, func, els, &result),
            }
            self.own_temp(state, &result, expr.ty);
            return LirOperand::Place(result);
        }
        if self.is_table(scrutinee, arms) {
            self.table_value(state, func, scrutinee, arms, els, &result);
            return LirOperand::Place(result);
        }
        let (subject, is_enum) = self.subject(state, func, scrutinee);
        let owned = self.detach(state, scrutinee, &subject, arms.iter().map(|arm| arm.moves));
        let join = state.label();
        let els_label = state.label();
        let mut next = state.label();
        state.branch(&next, span);
        for (index, arm) in arms.iter().enumerate() {
            state.at(next);
            let body = state.label();
            next = if index + 1 == arms.len() {
                els_label.clone()
            } else {
                state.label()
            };
            let test = self.arm_test(
                state,
                func,
                &subject,
                scrutinee.ty,
                is_enum,
                &arm.pattern,
                span,
            );
            state.end(LirTerm::BranchIf {
                cond: test,
                then: body.clone(),
                els: Some(next.clone()),
                span,
            });
            state.at(body);
            self.value_arm(
                state,
                func,
                scrutinee,
                Some(&subject),
                arm,
                owned.clone(),
                &result,
            );
            state.branch(&join, span);
        }
        if arms.is_empty() {
            state.at(next);
            state.branch(&els_label, span);
        }
        state.at(els_label);
        state.scopes.push(Scope {
            temps: owned.into_iter().collect(),
        });
        self.region(state, func, els, &result);
        let scope = state.scopes.len() - 1;
        self.drop_scope(state, scope, els.span);
        state.scopes.pop();
        state.branch(&join, span);
        state.at(join);
        self.own_temp(state, &result, expr.ty);
        LirOperand::Place(result)
    }

    /// One value `match` arm: its capture bound from `subject`, its value
    /// moved into `result`, then what the arm still owns dropped. `owned`
    /// is as for [`Self::lower_arm`].
    #[allow(clippy::too_many_arguments)]
    fn value_arm(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        scrutinee: &HirExpr,
        subject: Option<&Place>,
        arm: &HirValueArm,
        owned: Option<(PlaceName, TypeRef)>,
        result: &PlaceName,
    ) {
        let owned = owned.filter(|_| !arm.moves);
        state.scopes.push(Scope {
            temps: owned.into_iter().collect(),
        });
        if let (Some(capture), Some(subject)) = (arm.capture, subject) {
            self.bind_capture(
                state,
                func,
                scrutinee,
                subject,
                &arm.pattern,
                Binding::of(arm.moves, arm.by_ref),
                capture,
            );
        }
        let operand = self.read(state, func, &arm.value);
        state.emit(LirInst::CopyPlace {
            src: operand,
            dst: result.clone(),
            span: arm.value.span,
        });
        self.lower_drops(state, func, &arm.drops, arm.value.span);
        let scope = state.scopes.len() - 1;
        self.drop_scope(state, scope, arm.value.span);
        state.scopes.pop();
    }

    /// The value of an `if` expression: each branch writes the result; a
    /// known condition lowers only the branch it takes.
    pub(crate) fn if_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        cond: &HirExpr,
        then: &HirExpr,
        els: &HirExpr,
    ) -> LirOperand {
        let span = expr.span;
        let result = self.tmp(state, expr.ty, span);
        if let Some(taken) = self.known_condition(state, func, cond) {
            self.region(state, func, if taken { then } else { els }, &result);
            self.own_temp(state, &result, expr.ty);
            return LirOperand::Place(result);
        }
        let cond = self.value_reg(state, func, cond);
        let (then_label, els_label, join) = (state.label(), state.label(), state.label());
        state.end(LirTerm::BranchIf {
            cond,
            then: then_label.clone(),
            els: Some(els_label.clone()),
            span,
        });
        for (label, branch) in [(then_label, then), (els_label, els)] {
            state.at(label);
            self.region(state, func, branch, &result);
            state.branch(&join, span);
        }
        state.at(join);
        self.own_temp(state, &result, expr.ty);
        LirOperand::Place(result)
    }

    /// The value of `and`/`or`: the right side runs only when the left does
    /// not decide; a known left side lowers only what it leaves.
    pub(crate) fn logic_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        expr: &HirExpr,
        and: bool,
        lhs: &HirExpr,
        rhs: &HirExpr,
    ) -> LirOperand {
        let span = expr.span;
        let result = self.tmp(state, expr.ty, span);
        if let Some(left) = self.known_condition(state, func, lhs) {
            if left == and {
                self.region(state, func, rhs, &result);
            } else {
                let reg = state.reg();
                state.emit(LirInst::Const {
                    dst: reg.clone(),
                    value: LirConst::Int(u64::from(!and)),
                    ty: LirTy::Bit(8),
                    span,
                });
                state.emit(LirInst::CopyPlace {
                    src: LirOperand::Reg(reg),
                    dst: result.clone(),
                    span,
                });
            }
            return LirOperand::Place(result);
        }
        let left = self.value_reg(state, func, lhs);
        let (rhs_label, short_label, join) = (state.label(), state.label(), state.label());
        let (then, els) = if and {
            (rhs_label.clone(), short_label.clone())
        } else {
            (short_label.clone(), rhs_label.clone())
        };
        state.end(LirTerm::BranchIf {
            cond: left,
            then,
            els: Some(els),
            span,
        });
        state.at(rhs_label);
        self.region(state, func, rhs, &result);
        state.branch(&join, span);
        state.at(short_label);
        let reg = state.reg();
        state.emit(LirInst::Const {
            dst: reg.clone(),
            value: LirConst::Int(u64::from(!and)),
            ty: LirTy::Bit(8),
            span,
        });
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(reg),
            dst: result.clone(),
            span,
        });
        state.branch(&join, span);
        state.at(join);
        LirOperand::Place(result)
    }
}

/// How a `match` capture takes its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binding {
    /// A copy of the payload.
    Copy,
    /// The payload, moved out ([`HirArm::moves`]).
    Move,
    /// The payload slot's address ([`HirArm::by_ref`]).
    Address,
}

impl Binding {
    /// The binding of an arm whose capture `moves` or is `by_ref`.
    pub(crate) fn of(moves: bool, by_ref: bool) -> Self {
        match (moves, by_ref) {
            (_, true) => Self::Address,
            (true, false) => Self::Move,
            (false, false) => Self::Copy,
        }
    }
}
