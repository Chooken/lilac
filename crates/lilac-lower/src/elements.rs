//! Going over the elements of an array, for the glue that drops, copies and
//! compares one.

use lilac_ir::{ArithOp, LirConst, LirInst, LirOperand, LirTerm, LirTy, Reg};
use lilac_span::Span;
use lilac_ty::{TypeKind, TypeRef};

use crate::{FnState, Lower, Place};

impl Lower<'_> {
    /// What an array type holds, and how many of it.
    pub(crate) fn elements_of(&self, ty: TypeRef) -> Option<(TypeRef, u64)> {
        match *self.types.kind(ty.id) {
            TypeKind::Array { elem, len } if !ty.is_ref => {
                Some((TypeRef::value(elem), len.settled()))
            }
            _ => None,
        }
    }

    /// A loop that runs `body` for each element, given its place in each of
    /// `arrays`, which are all of type `ty`.
    pub(crate) fn for_each_element(
        &mut self,
        state: &mut FnState,
        arrays: &[Place],
        ty: TypeRef,
        mut body: impl FnMut(&mut Self, &mut FnState, &[Place]),
    ) {
        let Some((elem, len)) = self.elements_of(ty) else {
            return;
        };
        let span = Span::dummy();
        let native = LirTy::BitNative;
        let index = state.tmp_lir(native.clone(), span);
        set(state, index.as_str(), 0, native.clone());

        let (head, inside, done) = (state.label(), state.label(), state.label());
        state.branch(&head, span);
        state.at(head.clone());
        let at = state.reg_of(LirOperand::Place(index.clone()), &native, span);
        let count = state.constant(LirConst::Int(len), native.clone(), span);
        let count = state.reg_of(count, &native, span);
        let more = arith(state, ArithOp::ILtU, at, count, LirTy::Bit(8));
        state.end(LirTerm::BranchIf {
            cond: more,
            then: inside.clone(),
            els: Some(done.clone()),
            span,
        });

        state.at(inside);
        let array_ty = self.lir_ty(ty).to_ref();
        let elem_ty = self.lir_ty(elem).to_ref();
        let mut elements = Vec::with_capacity(arrays.len());
        for array in arrays {
            let address = self.ref_place(state, array, ty, span);
            let array = state.reg_of(LirOperand::Place(address), &array_ty, span);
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
            elements.push(Place::Indirect(holder));
        }
        body(self, state, &elements);

        let at = state.reg_of(LirOperand::Place(index.clone()), &native, span);
        let one = state.constant(LirConst::Int(1), native.clone(), span);
        let one = state.reg_of(one, &native, span);
        let next = arith(state, ArithOp::IAdd, at, one, native);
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
pub(crate) fn arith(state: &mut FnState, op: ArithOp, lhs: Reg, rhs: Reg, ty: LirTy) -> Reg {
    let dst = state.reg();
    state.emit(LirInst::Arith {
        op,
        lhs,
        rhs,
        dst: dst.clone(),
        ty,
        span: Span::dummy(),
    });
    dst
}

/// Sets the place `name` to `value`.
pub(crate) fn set(state: &mut FnState, name: &str, value: u64, ty: LirTy) {
    let src = state.constant(LirConst::Int(value), ty, Span::dummy());
    state.emit(LirInst::CopyPlace {
        src,
        dst: name.into(),
        span: Span::dummy(),
    });
}
