//! Operations on vectors.

use lilac_const::mask_of;
use lilac_hir::intrinsics::{Intrinsic, Lanes, NumOp};
use lilac_hir::{HirExpr, HirExprKind, HirFunc};
use lilac_ir::{
    ArithOp, ConvertOp, FloatBits, FloatWidth, LaneOp, LirConst, LirInst, LirOperand, LirTy, Reg,
    VectorOp,
};
use lilac_span::Span;

use crate::{numeric, FnState, Lower};

impl Lower<'_> {
    /// An operation on every lane (`@f_add_32x4`), giving a `ty`.
    pub(crate) fn lower_lanes(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        (op, lanes): (NumOp, Lanes),
        args: &[HirExpr],
        ty: LirTy,
        span: Span,
    ) -> LirOperand {
        let float = lanes.is_float();
        let mut regs = self.regs(state, func, args);
        let vector = match op {
            // `-x` is `-0.0 - x`, and `0 - x` for integers.
            NumOp::Negate => {
                let zero = lane_constant(&ty, 0, span);
                regs.insert(0, state.splat(zero, &ty, span));
                let subtract = if float { ArithOp::FSub } else { ArithOp::ISub };
                VectorOp::Pair(LaneOp::Arith(subtract))
            }
            // `not x` is `x xor` every bit.
            NumOp::Not => {
                let ones = lane_constant(&ty, u64::MAX, span);
                regs.push(state.splat(ones, &ty, span));
                VectorOp::Pair(LaneOp::Arith(ArithOp::Xor))
            }
            NumOp::MultiplyAdd => VectorOp::MulAdd,
            _ => match numeric::unary_op(op, float) {
                Some(op) => VectorOp::Unary(op),
                None => VectorOp::Pair(numeric::lane_op(op, float, span)),
            },
        };
        LirOperand::Reg(state.vector(vector, regs, ty, span))
    }

    /// A conversion of every lane, giving a `ty`.
    pub(crate) fn lower_vector_convert(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        op: ConvertOp,
        args: &[HirExpr],
        ty: LirTy,
        span: Span,
    ) -> LirOperand {
        let regs = self.regs(state, func, args);
        LirOperand::Reg(state.vector(VectorOp::Convert(op), regs, ty, span))
    }

    /// An intrinsic only vectors have, giving a `ty`.
    pub(crate) fn lower_vector(
        &mut self,
        state: &mut FnState,
        func: &HirFunc,
        intrinsic: Intrinsic,
        args: &[HirExpr],
        ty: LirTy,
        span: Span,
    ) -> LirOperand {
        let op = match intrinsic {
            Intrinsic::VectorSplat => VectorOp::Splat,
            Intrinsic::VectorExtract => VectorOp::Extract,
            Intrinsic::VectorInsert => VectorOp::Insert,
            Intrinsic::VectorSelect => VectorOp::Select,
            Intrinsic::VectorReinterpret => VectorOp::Reinterpret,
            Intrinsic::VectorLoad => VectorOp::Load,
            Intrinsic::VectorShuffle => {
                let (vectors, picks) = args.split_at(2);
                let regs = self.regs(state, func, vectors);
                let picks = picks.iter().map(lane_picked).collect();
                return LirOperand::Reg(state.vector(VectorOp::Shuffle(picks), regs, ty, span));
            }
            Intrinsic::VectorReduce(op) => {
                VectorOp::Reduce(numeric::lane_op(op, ty.is_float(), span))
            }
            Intrinsic::VectorStore => {
                let regs = self.regs(state, func, args);
                state.emit(LirInst::Vector {
                    op: VectorOp::Store,
                    args: regs,
                    dst: None,
                    ty: self.lir_ty(args[1].ty),
                    span,
                });
                return LirOperand::Reg(Reg::default());
            }
            _ => lilac_error::bug!(span, "`{intrinsic:?}` is no vector intrinsic"),
        };
        let regs = self.regs(state, func, args);
        LirOperand::Reg(state.vector(op, regs, ty, span))
    }
}

impl FnState {
    /// Emits `op` on `args`, giving a `ty`.
    fn vector(&mut self, op: VectorOp, args: Vec<Reg>, ty: LirTy, span: Span) -> Reg {
        let dst = self.reg();
        self.emit(LirInst::Vector {
            op,
            args,
            dst: Some(dst.clone()),
            ty,
            span,
        });
        dst
    }

    /// `value`, a lane of the vector type `ty`, in every lane of one.
    fn splat(&mut self, (value, lane): (LirConst, LirTy), ty: &LirTy, span: Span) -> Reg {
        let value = self.constant(value, lane.clone(), span);
        let value = self.reg_of(value, &lane, span);
        self.vector(VectorOp::Splat, vec![value], ty.clone(), span)
    }
}

/// A constant for a lane of `ty`, and the lane's type: `bits` for an integer,
/// `-0.0` for a float.
fn lane_constant(ty: &LirTy, bits: u64, span: Span) -> (LirConst, LirTy) {
    let Some((lane, _)) = ty.lanes() else {
        lilac_error::bug!(span, "an operation on lanes gives a `{ty}`");
    };
    let value = match lane {
        LirTy::FBit(32) => LirConst::Float(FloatBits::negative_zero(FloatWidth::W32)),
        LirTy::FBit(64) => LirConst::Float(FloatBits::negative_zero(FloatWidth::W64)),
        LirTy::Bit(width) => LirConst::Int(bits & mask_of(u32::from(*width))),
        _ => lilac_error::bug!(span, "a vector has lanes of `{lane}`"),
    };
    (value, lane.clone())
}

/// The lane a shuffle's argument names, which typeck made a literal.
fn lane_picked(pick: &HirExpr) -> u8 {
    match pick.kind {
        HirExprKind::Int(lane) if lane < 128 => u8::try_from(lane).unwrap_or(0),
        _ => lilac_error::bug!(pick.span, "a shuffle's lane is no literal"),
    }
}
