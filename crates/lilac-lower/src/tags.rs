//! Tag numbers: `@tag(value)` reads an either's tag, `@is_tag(T, n)` tests
//! a number against its variants' and `@from_tag(T, n)` builds the
//! payload-less variant with one, panicking when none has it. A tag type
//! may be a structure of one field (`either(Uint32)`): its scalar is at
//! offset 0, reached through the field chain.

use lilac_const::ConstantPanic;
use lilac_hir::{HirExpr, HirFunc, Layout};
use lilac_ir::{ArithOp, LirConst, LirInst, LirOperand, LirTy, Reg};
use lilac_span::Span;
use lilac_ty::TypeRef;

use crate::intrinsics::equals_const;
use crate::{FnState, Lower, Place};

/// The panic of a `@from_tag` whose number no variant has.
const NO_VARIANT: &str = "no variant has this tag number";

impl Lower<'_> {
    /// The fields from a tag type down to its scalar (none for a bit
    /// type), and the scalar's type.
    fn tag_path(&self, mut ty: TypeRef) -> (Vec<(String, TypeRef)>, TypeRef) {
        let mut path = Vec::new();
        while let Some(Layout::Object { fields }) = self.layout(ty.id) {
            let Some((name, field)) = fields.first() else {
                break;
            };
            path.push((name.clone(), *field));
            ty = *field;
        }
        (path, ty)
    }

    /// The scalar inside `base`, a place of a tag type.
    fn tag_scalar_place(
        &mut self,
        state: &mut FnState,
        base: Place,
        path: &[(String, TypeRef)],
        span: Span,
    ) -> Place {
        path.iter().fold(base, |place, (name, ty)| {
            self.field_place(state, &place, 0, name, *ty, span)
        })
    }

    /// `number`, a value of a tag type, as a register of its scalar.
    fn tag_number_reg(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        number: &HirExpr,
    ) -> (Reg, LirTy) {
        let span = number.span;
        let (path, scalar) = self.tag_path(number.ty);
        let lir = self.lir_ty(scalar);
        if path.is_empty() {
            let operand = self.value(state, func, number);
            return (state.reg_of(operand, &lir, span), lir);
        }
        let (subject, _) = self.subject(state, func, number);
        let place = self.tag_scalar_place(state, subject, &path, span);
        let operand = state.read_place(&place, &lir, span);
        (state.reg_of(operand, &lir, span), lir)
    }

    /// `@tag(either)`: the tag, as the either's tag type `ty`.
    pub(crate) fn tag_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        either: &HirExpr,
        ty: TypeRef,
        span: Span,
    ) -> LirOperand {
        let Some(Layout::Enum { tag, .. }) = self.layout(either.ty.id) else {
            lilac_error::bug!(span, "`@tag` of a non-either");
        };
        let container = self.lir_ty(TypeRef::value(*tag));
        let (subject, _) = self.subject(state, func, either);
        let reg = state.reg();
        state.emit(LirInst::Field {
            obj: subject.name().to_owned(),
            name: "tag".to_owned(),
            idx: 0,
            dst: reg.clone(),
            ty: container.clone(),
            span,
        });
        let (path, scalar) = self.tag_path(ty);
        let scalar = self.lir_ty(scalar);
        // A `@bit_native` tag type has a fixed-width container.
        let reg = if scalar == container {
            reg
        } else {
            state.bitcast(reg, scalar, span)
        };
        if path.is_empty() {
            return LirOperand::Reg(reg);
        }
        let place = self.tmp(state, ty, span);
        state.emit(LirInst::Zero {
            place: place.clone(),
            span,
        });
        let scalar = self.tag_scalar_place(state, Place::Direct(place.clone()), &path, span);
        state.write(&scalar, LirOperand::Reg(reg), span);
        LirOperand::Place(place)
    }

    /// `@is_tag(T, number)`: whether a variant of `T` has the number.
    pub(crate) fn is_tag_value(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        number: &HirExpr,
        either: TypeRef,
        span: Span,
    ) -> LirOperand {
        let (reg, lir) = self.tag_number_reg(state, func, number);
        let numbers = self.tag_numbers(either, span);
        LirOperand::Reg(self.has_tag(state, &reg, &lir, &numbers, span))
    }

    /// `@from_tag(T, number)`: the variant of `T` with the number, after a
    /// check that panics when none has it.
    pub(crate) fn build_from_tag(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        number: &HirExpr,
        either: TypeRef,
        span: Span,
    ) -> LirOperand {
        let (reg, lir) = self.tag_number_reg(state, func, number);
        let numbers = self.tag_numbers(either, span);
        // A register lives in its block: the number crosses the check in
        // a place.
        let held = state.tmp_lir(lir.clone(), span);
        state.emit(LirInst::CopyPlace {
            src: LirOperand::Reg(reg.clone()),
            dst: held.clone(),
            span,
        });
        let known = self.has_tag(state, &reg, &lir, &numbers, span);
        let unknown = equals_const(state, &known, 0, &LirTy::Bit(8), span);
        self.panic_when(
            state,
            func,
            unknown,
            &ConstantPanic::Message(NO_VARIANT.to_owned()),
            span,
        );
        let reg = state.reg_of(LirOperand::Place(held), &lir, span);
        let Some(Layout::Enum { tag, .. }) = self.layout(either.id) else {
            lilac_error::bug!(span, "`@from_tag` of a non-either");
        };
        let container = self.lir_ty(TypeRef::value(*tag));
        let reg = if lir == container {
            reg
        } else {
            state.bitcast(reg, container, span)
        };
        let place = self.tmp(state, either, span);
        state.emit(LirInst::Zero {
            place: place.clone(),
            span,
        });
        state.emit(LirInst::StoreField {
            value: LirOperand::Reg(reg),
            obj: place.clone(),
            name: "tag".to_owned(),
            idx: 0,
            span,
        });
        LirOperand::Place(place)
    }

    /// Each variant's number of the either `ty`.
    fn tag_numbers(&self, ty: TypeRef, span: Span) -> Vec<u64> {
        match self.layout(ty.id) {
            Some(Layout::Enum { numbers, .. }) => numbers.clone(),
            _ => lilac_error::bug!(span, "tag numbers of a non-either"),
        }
    }

    /// `&test: #bit8`, whether `number` is one of `numbers`: one test per
    /// run of consecutive numbers (`number - first <u count`, or `==` for
    /// a run of one), joined with `or`.
    fn has_tag(
        &mut self,
        state: &mut FnState,
        number: &Reg,
        lir: &LirTy,
        numbers: &[u64],
        span: Span,
    ) -> Reg {
        let width = match lir {
            LirTy::Bit(width) => u32::from(*width),
            _ => self.native_bits(),
        };
        let mask = if width >= 64 {
            u64::MAX
        } else {
            (1 << width) - 1
        };
        let mut sorted = numbers.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let mut runs: Vec<(u64, u64)> = Vec::new();
        for number in sorted {
            match runs.last_mut() {
                Some((first, count)) if first.checked_add(*count) == Some(number) => *count += 1,
                _ => runs.push((number, 1)),
            }
        }
        let mut test: Option<Reg> = None;
        for (first, count) in runs {
            let run = if count == 1 {
                equals_const(state, number, first, lir, span)
            } else if count > mask {
                // The run is every number of the width.
                let all = state.constant(LirConst::Int(1), LirTy::Bit(8), span);
                state.reg_of(all, &LirTy::Bit(8), span)
            } else {
                let first = state.constant(LirConst::Int(first), lir.clone(), span);
                let offset = arith(
                    state,
                    ArithOp::ISub,
                    number.clone(),
                    first,
                    lir.clone(),
                    span,
                );
                let count = state.constant(LirConst::Int(count), lir.clone(), span);
                arith(state, ArithOp::ILtU, offset, count, LirTy::Bit(8), span)
            };
            test = Some(match test {
                Some(test) => arith(
                    state,
                    ArithOp::Or,
                    test,
                    LirOperand::Reg(run),
                    LirTy::Bit(8),
                    span,
                ),
                None => run,
            });
        }
        test.unwrap_or_else(|| {
            let none = state.constant(LirConst::Int(0), LirTy::Bit(8), span);
            state.reg_of(none, &LirTy::Bit(8), span)
        })
    }
}

/// `&dst = op lhs, rhs` at the result type `ty`.
fn arith(
    state: &mut FnState,
    op: ArithOp,
    lhs: Reg,
    rhs: LirOperand,
    ty: LirTy,
    span: Span,
) -> Reg {
    let rhs = state.reg_of(rhs, &ty, span);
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
