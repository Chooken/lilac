//! Equality: the bits of two places, and the routines comparing a type
//! part by part when a part of it has an `@eql`
//! (`lilac-typeck/src/equality.rs` found them).

use lilac_hir::{HirExpr, HirFunc, Layout};
use lilac_ir::{
    ArithOp, Label, Leaf, LirCallee, LirConst, LirInst, LirOperand, LirOrigin, LirTerm, LirTy,
    PlaceName, Reg, Symbol,
};
use lilac_span::Span;
use lilac_ty::{FuncSig, TypeKind, TypeRef};

use crate::{FnState, Lower, Place};

impl Lower<'_> {
    /// Whether comparing two `ty` values runs an `@eql`: its own, or a
    /// part's.
    pub(crate) fn needs_equality(&mut self, ty: TypeRef) -> bool {
        if ty.is_ref {
            return false;
        }
        if self.hir.equality.contains_key(&ty.id) {
            return true;
        }
        if let Some(known) = self.needs_equality.get(&ty.id) {
            return *known;
        }
        let parts = match self.types.kind(ty.id) {
            TypeKind::Array { elem, .. } => vec![TypeRef::value(*elem)],
            _ if matches!(self.layout(ty.id), Some(Layout::Union { .. })) => Vec::new(),
            _ => self.slot_types(ty.id),
        };
        let result = parts.into_iter().any(|part| self.needs_equality(part));
        self.needs_equality.insert(ty.id, result);
        result
    }

    /// `lhs == rhs` part by part, read in place.
    pub(crate) fn parts_eq(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        lhs: &HirExpr,
        rhs: &HirExpr,
        span: Span,
    ) -> LirOperand {
        let left = self.place_of(state, func, lhs);
        let right = self.place_of(state, func, rhs);
        LirOperand::Reg(self.places_equal(state, &left, &right, lhs.ty, span))
    }

    /// Whether the values at `left` and `right` are equal, as `==` on a
    /// `ty` says.
    fn places_equal(
        &mut self,
        state: &mut FnState,
        left: &Place,
        right: &Place,
        ty: TypeRef,
        span: Span,
    ) -> Reg {
        if !ty.is_ref {
            if let Some(hook) = self.hir.equality.get(&ty.id) {
                let sig = self.hir_sig(&hook.key);
                let symbol = self.symbol(&hook.key);
                let ins = vec![
                    self.operand(state, left, sig.params[0], span),
                    self.operand(state, right, sig.params[1], span),
                ];
                return self.hook_condition(state, symbol, ins, &sig, hook, span);
            }
            if self.needs_equality(ty) {
                let ins = vec![
                    self.ref_place(state, left, ty, span),
                    self.ref_place(state, right, ty, span),
                ];
                let out = state.tmp_lir(LirTy::Bit(8), span);
                let routine = self.equality_routine(ty);
                state.emit(LirInst::Call {
                    func: LirCallee::Func(routine),
                    ins,
                    outs: vec![out.clone()],
                    span,
                });
                return state.reg_of(LirOperand::Place(out), &LirTy::Bit(8), span);
            }
        }
        let lir = self.lir_ty(ty);
        if !lir.compares_as_one() {
            let left = self.ref_place(state, left, ty, span);
            let right = self.ref_place(state, right, ty, span);
            return self.bytes_equal(state, left, right, ty, span);
        }
        let left = state.read_place(left, &lir, span);
        let lhs = state.reg_of(left, &lir, span);
        let right = state.read_place(right, &lir, span);
        let rhs = state.reg_of(right, &lir, span);
        equal(state, lhs, rhs, span)
    }

    /// The bytes of two `ty` aggregates, through their addresses.
    pub(crate) fn bytes_equal(
        &mut self,
        state: &mut FnState,
        left: PlaceName,
        right: PlaceName,
        ty: TypeRef,
        span: Span,
    ) -> Reg {
        let (size, _) = self.size_align(ty);
        let size_value = state.constant(LirConst::Int(size), LirTy::BitNative, span);
        let size = state.tmp_lir(LirTy::BitNative, span);
        state.emit(LirInst::CopyPlace {
            src: size_value,
            dst: size.clone(),
            span,
        });
        let order = state.tmp_lir(LirTy::Bit(32), span);
        state.emit(LirInst::Call {
            func: LirCallee::Builtin(Leaf::Memcmp),
            ins: vec![left, right, size],
            outs: vec![order.clone()],
            span,
        });
        let order = state.reg_of(LirOperand::Place(order), &LirTy::Bit(32), span);
        let zero = state.reg();
        state.emit(LirInst::Const {
            dst: zero.clone(),
            value: LirConst::Int(0),
            ty: LirTy::Bit(32),
            span,
        });
        equal(state, order, zero, span)
    }

    /// The value at `place` as a hook's `param` takes it: its address, or a
    /// copy the hook drops.
    fn operand(
        &mut self,
        state: &mut FnState,
        place: &Place,
        param: TypeRef,
        span: Span,
    ) -> PlaceName {
        let ty = param.deref();
        if param.is_ref {
            return self.ref_place(state, place, ty, span);
        }
        let copied = self.copy_out(state, place, ty, span);
        let out = self.tmp(state, ty, span);
        state.emit(LirInst::CopyPlace {
            src: copied,
            dst: out.clone(),
            span,
        });
        out
    }

    /// Calls the `@eql` `symbol`, and the conversion that makes its out a
    /// condition.
    fn hook_condition(
        &mut self,
        state: &mut FnState,
        symbol: Symbol,
        ins: Vec<PlaceName>,
        sig: &FuncSig,
        hook: &lilac_hir::EqualityHook,
        span: Span,
    ) -> Reg {
        let out = self.tmp(state, sig.returns[0], span);
        state.emit(LirInst::Call {
            func: LirCallee::Func(symbol),
            ins,
            outs: vec![out.clone()],
            span,
        });
        let out = match &hook.condition {
            None => out,
            Some(key) => {
                let takes = self.hir_sig(key).params[0];
                let symbol = self.symbol(key);
                let from = self.operand(state, &Place::Direct(out), takes, span);
                let condition = state.tmp_lir(LirTy::Bit(8), span);
                state.emit(LirInst::Call {
                    func: LirCallee::Func(symbol),
                    ins: vec![from],
                    outs: vec![condition.clone()],
                    span,
                });
                condition
            }
        };
        state.reg_of(LirOperand::Place(out), &LirTy::Bit(8), span)
    }

    /// The parameter and out types of the function `key`.
    fn hir_sig(&self, key: &lilac_hir::FuncKey) -> FuncSig {
        let func = self.funcs[key];
        let types = |ids: &[lilac_hir::LocalId]| ids.iter().map(|id| func.local(*id).ty).collect();
        FuncSig {
            params: types(&func.params),
            returns: types(&func.returns),
        }
    }

    /// The function comparing two `ty` values through `ref`s, part by part
    /// in declaration order, stopping at the first that differs.
    fn equality_routine(&mut self, ty: TypeRef) -> Symbol {
        if let Some(name) = self.equality_glue.get(&ty.id) {
            return name.clone();
        }
        let name = Symbol::new(format!(".lilac.eql.{}", self.type_name(ty.id)));
        self.equality_glue.insert(ty.id, name.clone());
        let mut state = FnState::new();
        let lir = self.lir_ty(ty);
        for (place, slot_ty) in [
            ("left", lir.clone().to_ref()),
            ("right", lir.to_ref()),
            ("equal", LirTy::Bit(8)),
        ] {
            state.place_tys.insert(place.into(), slot_ty.clone());
            state.used.insert(place.into());
            if place == "equal" {
                state.outs.push((place.into(), slot_ty));
            } else {
                state.ins.push((place.into(), slot_ty));
            }
        }
        let span = Span::dummy();
        let (left, right) = (
            Place::Indirect("left".into()),
            Place::Indirect("right".into()),
        );
        set(&mut state, "equal", 0, LirTy::Bit(8));
        let differ = state.label();
        if let TypeKind::Array { elem, len } = *self.types.kind(ty.id) {
            self.elements_equal(&mut state, ty, TypeRef::value(elem), len.settled(), &differ);
        } else {
            if let Some(Layout::Enum { tag, .. }) = self.layout(ty.id) {
                let tag = self.lir_ty(TypeRef::value(*tag));
                let tags = [&left, &right].map(|place| {
                    let reg = state.reg();
                    state.emit(LirInst::Field {
                        obj: place.name().to_owned(),
                        name: "tag".to_owned(),
                        idx: 0,
                        dst: reg.clone(),
                        ty: tag.clone(),
                        span,
                    });
                    reg
                });
                let [lhs, rhs] = tags;
                let same = equal(&mut state, lhs, rhs, span);
                go_on_if(&mut state, same, &differ);
            }
            for (field, name, part, variant) in self.slot_pairs(ty) {
                let skip =
                    variant.map(|variant| self.variant_guard(&mut state, &left, ty, variant, span));
                let a = self.field_place(&mut state, &left, field, &name, part, span);
                let b = self.field_place(&mut state, &right, field, &name, part, span);
                let same = self.places_equal(&mut state, &a, &b, part, span);
                go_on_if(&mut state, same, &differ);
                if let Some(skip) = skip {
                    state.branch(&skip, span);
                    state.at(skip);
                }
            }
        }
        set(&mut state, "equal", 1, LirTy::Bit(8));
        state.branch(&differ, span);
        state.at(differ);
        let func = state.finish(name.clone(), false, LirOrigin::Compiler, span);
        self.module.funcs.push(func);
        name
    }

    /// The elements of the arrays at `left` and `right`, in a loop that
    /// goes to `differ` at the first two that are not equal.
    fn elements_equal(
        &mut self,
        state: &mut FnState,
        array: TypeRef,
        elem: TypeRef,
        len: u64,
        differ: &Label,
    ) {
        let span = Span::dummy();
        let native = LirTy::BitNative;
        let index = state.tmp_lir(native.clone(), span);
        set(state, index.as_str(), 0, native.clone());
        let (head, body, done) = (state.label(), state.label(), state.label());
        state.branch(&head, span);
        state.at(head.clone());
        let at = state.reg_of(LirOperand::Place(index.clone()), &native, span);
        let count = state.constant(LirConst::Int(len), native.clone(), span);
        let count = state.reg_of(count, &native, span);
        let inside = arith(state, ArithOp::ILtU, at, count, LirTy::Bit(8), span);
        state.end(LirTerm::BranchIf {
            cond: inside,
            then: body.clone(),
            els: Some(done.clone()),
            span,
        });
        state.at(body);
        let array_ty = self.lir_ty(array).to_ref();
        let elem_ty = self.lir_ty(elem).to_ref();
        let places = ["left", "right"].map(|name| {
            let array = state.reg_of(LirOperand::Place(name.into()), &array_ty, span);
            let at = state.reg_of(LirOperand::Place(index.clone()), &native, span);
            let reg = state.reg();
            state.emit(LirInst::ElemAddr {
                array,
                index: at,
                dst: reg.clone(),
                ty: elem_ty.clone(),
                span,
            });
            let holder = state.tmp_lir(elem_ty.clone(), span);
            state.emit(LirInst::CopyPlace {
                src: LirOperand::Reg(reg),
                dst: holder.clone(),
                span,
            });
            Place::Indirect(holder)
        });
        let same = self.places_equal(state, &places[0], &places[1], elem, span);
        go_on_if(state, same, differ);
        let at = state.reg_of(LirOperand::Place(index.clone()), &native, span);
        let one = state.constant(LirConst::Int(1), native.clone(), span);
        let one = state.reg_of(one, &native, span);
        let next = arith(state, ArithOp::IAdd, at, one, native, span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(next),
            dst: index,
            span,
        });
        state.branch(&head, span);
        state.at(done);
    }
}

/// `lhs op rhs`, a `ty`.
fn arith(state: &mut FnState, op: ArithOp, lhs: Reg, rhs: Reg, ty: LirTy, span: Span) -> Reg {
    let dst = state.reg();
    state.emit(LirInst::Arith {
        op,
        lhs,
        rhs,
        dst: dst.clone(),
        ty,
        span,
    });
    dst
}

/// `lhs == rhs`, as bits.
fn equal(state: &mut FnState, lhs: Reg, rhs: Reg, span: Span) -> Reg {
    arith(state, ArithOp::Eq, lhs, rhs, LirTy::Bit(8), span)
}

/// Sets the place `name` to `value`.
fn set(state: &mut FnState, name: &str, value: u64, ty: LirTy) {
    let src = state.constant(LirConst::Int(value), ty, Span::dummy());
    state.emit(LirInst::CopyPlace {
        src,
        dst: name.into(),
        span: Span::dummy(),
    });
}

/// Goes on in a new block when `cond` holds, else to `differ`.
fn go_on_if(state: &mut FnState, cond: Reg, differ: &Label) {
    let next = state.label();
    state.end(LirTerm::BranchIf {
        cond,
        then: next.clone(),
        els: Some(differ.clone()),
        span: Span::dummy(),
    });
    state.at(next);
}
