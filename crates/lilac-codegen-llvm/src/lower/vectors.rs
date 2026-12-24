//! Operations on vectors: an LLVM instruction or intrinsic where every
//! processor of the target has one or LLVM writes one out of others, else the
//! scalar's own way, lane by lane. LLVM splits a vector wider than the
//! processor's registers. None may become a call to a C library, which a
//! native program does not link: LLVM would make one of `llvm.fma` and
//! `llvm.floor` where the processor has no such instruction.

use inkwell::builder::Builder;
use inkwell::types::{BasicTypeEnum, VectorType};
use inkwell::values::{BasicValue, BasicValueEnum, IntValue, VectorValue};
use inkwell::{FloatPredicate, IntPredicate};

use lilac_error::bug;
use lilac_ir::{ArithOp, ConvertOp, LaneOp, LirTy, Reg, UnaryOp, VectorOp};
use lilac_target::Feature;

use super::{FnState, Lower};

impl<'ctx> Lower<'ctx, '_> {
    /// Lowers `vector.op` into `dst`, which a store has not. The result, or
    /// what a store writes, is a `ty`.
    pub(super) fn lower_vector(
        &self,
        op: &VectorOp,
        args: &[Reg],
        dst: Option<&Reg>,
        ty: &LirTy,
        builder: &Builder<'ctx>,
        state: &mut FnState<'ctx>,
    ) {
        let value = self.vector_value(op, args, ty, builder, state);
        if let (Some(dst), Some(value)) = (dst, value) {
            state.regs.insert(dst.clone(), value);
        }
    }

    /// The result of `vector.op`; a store has none.
    fn vector_value(
        &self,
        op: &VectorOp,
        args: &[Reg],
        ty: &LirTy,
        builder: &Builder<'ctx>,
        state: &FnState<'ctx>,
    ) -> Option<BasicValueEnum<'ctx>> {
        let vector = |index: usize| self.reg_vector(&args[index], state);
        let result = match op {
            VectorOp::Pair(op) => self.pair(op, vector(0), vector(1), builder).into(),
            VectorOp::Unary(op) => self.lanes_unary(*op, vector(0), builder).into(),
            VectorOp::MulAdd => {
                let operands = [vector(0), vector(1), vector(2)];
                self.lanes_mul_add(operands, builder).into()
            }
            VectorOp::Convert(op) => {
                let to = self.vector_type(ty);
                self.lanes_convert(op, vector(0), to, builder)
            }
            VectorOp::Reinterpret => {
                let to = self.vector_type(ty);
                self.checked(builder.build_bit_cast(vector(0), to, ""), "bitcast")
            }
            VectorOp::Splat => {
                let value = self.reg_value(&args[0], state);
                self.splat(value, self.vector_type(ty), builder).into()
            }
            VectorOp::Extract => {
                let vector = vector(0);
                let index = self.lane_index(&args[1], vector, builder, state);
                self.checked(builder.build_extract_element(vector, index, ""), "extract")
            }
            VectorOp::Insert => {
                let vector = vector(0);
                let index = self.lane_index(&args[1], vector, builder, state);
                let value = self.reg_value(&args[2], state);
                self.checked(
                    builder.build_insert_element(vector, value, index, ""),
                    "insert",
                )
                .into()
            }
            VectorOp::Shuffle(picks) => {
                let picks: Vec<u32> = picks.iter().map(|pick| u32::from(*pick)).collect();
                self.shuffle(vector(0), vector(1), &picks, builder).into()
            }
            VectorOp::Select => {
                let mask = vector(0);
                let zero = mask.get_type().const_zero();
                let chosen = self.checked(
                    builder.build_int_compare(IntPredicate::NE, mask, zero, ""),
                    "icmp",
                );
                self.choose(chosen, vector(1), vector(2), builder).into()
            }
            VectorOp::Reduce(op) => self.reduce(op, vector(0), builder),
            VectorOp::Load => {
                let address = self.reg_ptr(&args[0], state);
                let to = self.vector_type(ty);
                let value = self.checked(builder.build_load(to, address, ""), "load");
                self.aligned(value.as_instruction_value(), 1, "a vector's load");
                value
            }
            VectorOp::Store => {
                let address = self.reg_ptr(&args[0], state);
                let store = self.checked(builder.build_store(address, vector(1)), "store");
                self.aligned(Some(store), 1, "a vector's store");
                return None;
            }
        };
        Some(result)
    }

    /// The LLVM type of the vector type `ty`.
    fn vector_type(&self, ty: &LirTy) -> VectorType<'ctx> {
        match self.lir_type(ty) {
            BasicTypeEnum::VectorType(vector) => vector,
            _ => bug!(self.at(), "`{ty}` is no vector"),
        }
    }

    fn reg_vector(&self, name: &Reg, state: &FnState<'ctx>) -> VectorValue<'ctx> {
        match self.reg_value(name, state) {
            BasicValueEnum::VectorValue(value) => value,
            _ => bug!(self.at(), "register `{name}` is no vector"),
        }
    }

    fn reg_value(&self, name: &Reg, state: &FnState<'ctx>) -> BasicValueEnum<'ctx> {
        match state.regs.get(name) {
            Some(value) => *value,
            None => bug!(self.at(), "use of undefined register `{name}`"),
        }
    }

    /// A vector result of an intrinsic or a builder.
    fn as_vector(&self, value: BasicValueEnum<'ctx>) -> VectorValue<'ctx> {
        match value {
            BasicValueEnum::VectorValue(vector) => vector,
            _ => bug!(self.at(), "an operation on vectors gave a scalar"),
        }
    }

    /// How many bits a lane of `vector` has.
    fn lane_bits(&self, vector: VectorValue<'ctx>) -> u32 {
        match vector.get_type().get_element_type() {
            BasicTypeEnum::IntType(lane) => lane.get_bit_width(),
            BasicTypeEnum::FloatType(lane) if lane == self.context.f64_type() => 64,
            BasicTypeEnum::FloatType(_) => 32,
            _ => bug!(self.at(), "a vector has lanes of no number"),
        }
    }

    /// The type of integers as many and as wide as the lanes of `vector`.
    fn lanes_as_int(&self, vector: VectorValue<'ctx>) -> VectorType<'ctx> {
        let lane = self.int_of(self.lane_bits(vector));
        lane.vec_type(vector.get_type().get_size())
    }

    /// `value` in every lane of a `ty`.
    fn splat(
        &self,
        value: BasicValueEnum<'ctx>,
        ty: VectorType<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let first = self.context.i32_type().const_zero();
        let one = self.checked(
            builder.build_insert_element(ty.get_undef(), value, first, ""),
            "insert",
        );
        self.shuffle(one, one, &vec![0; ty.get_size() as usize], builder)
    }

    /// An integer constant in every lane of a `ty`.
    fn splat_int(&self, ty: VectorType<'ctx>, value: u64) -> VectorValue<'ctx> {
        let BasicTypeEnum::IntType(lane) = ty.get_element_type() else {
            bug!(self.at(), "an integer in a vector of floats");
        };
        let lanes = vec![lane.const_int(value, false); ty.get_size() as usize];
        VectorType::const_vector(&lanes)
    }

    fn shuffle(
        &self,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        picks: &[u32],
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let index = self.context.i32_type();
        let picks: Vec<_> = picks
            .iter()
            .map(|pick| index.const_int(u64::from(*pick), false))
            .collect();
        let picks = VectorType::const_vector(&picks);
        self.checked(
            builder.build_shuffle_vector(left, right, picks, ""),
            "shuffle",
        )
    }

    /// The lane register `index` names, modulo how many `vector` has.
    fn lane_index(
        &self,
        index: &Reg,
        vector: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
        state: &FnState<'ctx>,
    ) -> IntValue<'ctx> {
        let index = self.reg_int(index, state);
        let last = u64::from(vector.get_type().get_size() - 1);
        let last = index.get_type().const_int(last, false);
        self.checked(builder.build_and(index, last, ""), "and")
    }

    /// Each lane of `yes` where `chosen` (an `i1` in each) says so, else of
    /// `no`.
    fn choose(
        &self,
        chosen: VectorValue<'ctx>,
        yes: VectorValue<'ctx>,
        no: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let value = builder.build_select(chosen, yes, no, "");
        self.as_vector(self.checked(value, "select"))
    }

    /// `op` on each lane of `left` with the one of `right`.
    fn pair(
        &self,
        op: &LaneOp,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        if op.is_comparison() {
            return self.compare(op, left, right, builder);
        }
        let named = |name: &str| {
            let types = [left.get_type().into()];
            let args = [left.into(), right.into()];
            self.as_vector(self.intrinsic(name, &types, &args, builder))
        };
        let op = match op {
            LaneOp::Arith(op) => op,
            LaneOp::Min => return named("llvm.smin"),
            LaneOp::MinU => return named("llvm.umin"),
            LaneOp::Max => return named("llvm.smax"),
            LaneOp::MaxU => return named("llvm.umax"),
            LaneOp::Equal => bug!(self.at(), "`equal` is a comparison"),
        };
        let value = match op {
            ArithOp::IAdd => builder.build_int_add(left, right, ""),
            ArithOp::ISub => builder.build_int_sub(left, right, ""),
            ArithOp::IMul => builder.build_int_mul(left, right, ""),
            ArithOp::And => builder.build_and(left, right, ""),
            ArithOp::Or => builder.build_or(left, right, ""),
            ArithOp::Xor => builder.build_xor(left, right, ""),
            ArithOp::FAdd => builder.build_float_add(left, right, ""),
            ArithOp::FSub => builder.build_float_sub(left, right, ""),
            ArithOp::FMul => builder.build_float_mul(left, right, ""),
            ArithOp::FDiv => builder.build_float_div(left, right, ""),
            ArithOp::Shl | ArithOp::Shr | ArithOp::ShrU => {
                // LLVM's shift is poison past the width.
                let last = u64::from(self.lane_bits(left) - 1);
                let last = self.splat_int(right.get_type(), last);
                let amount = self.checked(builder.build_and(right, last, ""), "and");
                match op {
                    ArithOp::Shl => builder.build_left_shift(left, amount, ""),
                    _ => builder.build_right_shift(left, amount, *op == ArithOp::Shr, ""),
                }
            }
            ArithOp::IAddSat => return named("llvm.sadd.sat"),
            ArithOp::IAddSatU => return named("llvm.uadd.sat"),
            ArithOp::ISubSat => return named("llvm.ssub.sat"),
            ArithOp::ISubSatU => return named("llvm.usub.sat"),
            ArithOp::RotL | ArithOp::RotR => {
                let name = if *op == ArithOp::RotL {
                    "llvm.fshl"
                } else {
                    "llvm.fshr"
                };
                let types = [left.get_type().into()];
                let args = [left.into(), left.into(), right.into()];
                return self.as_vector(self.intrinsic(name, &types, &args, builder));
            }
            ArithOp::IMulHigh | ArithOp::IMulHighU => {
                return self.multiply_high(left, right, *op == ArithOp::IMulHigh, builder);
            }
            ArithOp::FMin | ArithOp::FMax => {
                return self.extreme(*op == ArithOp::FMin, left, right, builder);
            }
            ArithOp::FCopySign => return self.copy_sign(left, right, builder),
            _ => bug!(self.at(), "vectors have no `{op:?}`"),
        };
        self.checked(value, "vector arith")
    }

    /// A comparison of each lane: every bit of its mask set, or none.
    fn compare(
        &self,
        op: &LaneOp,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let is_float = left.get_type().get_element_type().is_float_type();
        let float = match op {
            LaneOp::Equal if is_float => Some(FloatPredicate::OEQ),
            LaneOp::Arith(ArithOp::FLt) => Some(FloatPredicate::OLT),
            LaneOp::Arith(ArithOp::FLe) => Some(FloatPredicate::OLE),
            LaneOp::Arith(ArithOp::FGt) => Some(FloatPredicate::OGT),
            LaneOp::Arith(ArithOp::FGe) => Some(FloatPredicate::OGE),
            _ => None,
        };
        let answer = if let Some(predicate) = float {
            builder.build_float_compare(predicate, left, right, "")
        } else {
            let predicate = match op {
                LaneOp::Equal => IntPredicate::EQ,
                LaneOp::Arith(ArithOp::ILt) => IntPredicate::SLT,
                LaneOp::Arith(ArithOp::ILtU) => IntPredicate::ULT,
                LaneOp::Arith(ArithOp::ILe) => IntPredicate::SLE,
                LaneOp::Arith(ArithOp::ILeU) => IntPredicate::ULE,
                LaneOp::Arith(ArithOp::IGt) => IntPredicate::SGT,
                LaneOp::Arith(ArithOp::IGtU) => IntPredicate::UGT,
                LaneOp::Arith(ArithOp::IGe) => IntPredicate::SGE,
                LaneOp::Arith(ArithOp::IGeU) => IntPredicate::UGE,
                _ => bug!(self.at(), "`{op:?}` compares no vectors"),
            };
            builder.build_int_compare(predicate, left, right, "")
        };
        let answer = self.checked(answer, "compare");
        let mask = self.lanes_as_int(left);
        self.checked(builder.build_int_s_extend(answer, mask, ""), "sext")
    }

    /// The upper half of each lane's product, worked out at twice the width.
    fn multiply_high(
        &self,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        signed: bool,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let ty = left.get_type();
        let bits = self.lane_bits(left);
        let double = self.int_of(bits * 2).vec_type(ty.get_size());
        let extend = |value| {
            let wide = if signed {
                builder.build_int_s_extend(value, double, "")
            } else {
                builder.build_int_z_extend(value, double, "")
            };
            self.checked(wide, "extend")
        };
        let product = builder.build_int_mul(extend(left), extend(right), "");
        let product = self.checked(product, "mul");
        let half = self.splat_int(double, u64::from(bits));
        let high = builder.build_right_shift(product, half, false, "");
        let high = self.checked(high, "lshr");
        self.checked(builder.build_int_truncate(high, ty, ""), "trunc")
    }

    /// IEEE `minimum` (`is_min`) or `maximum`: equal lanes (`-0` and `+0`)
    /// merge their bits, so `-0` is less, and a NaN gives a NaN.
    fn extreme(
        &self,
        is_min: bool,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        if self.float_instructions() {
            let name = if is_min {
                "llvm.minimum"
            } else {
                "llvm.maximum"
            };
            let types = [left.get_type().into()];
            let args = [left.into(), right.into()];
            return self.as_vector(self.intrinsic(name, &types, &args, builder));
        }
        let test = |predicate| {
            let answer = builder.build_float_compare(predicate, left, right, "");
            self.checked(answer, "fcmp")
        };
        let is_left = if is_min {
            FloatPredicate::OLT
        } else {
            FloatPredicate::OGT
        };
        let picked = self.choose(test(is_left), left, right, builder);

        let (left_bits, right_bits) = (self.bits_of(left, builder), self.bits_of(right, builder));
        let merged = if is_min {
            builder.build_or(left_bits, right_bits, "")
        } else {
            builder.build_and(left_bits, right_bits, "")
        };
        let merged = self.checked(merged, "merge");
        let merged = self.floats_of(merged, left.get_type(), builder);
        let picked = self.choose(test(FloatPredicate::OEQ), merged, picked, builder);

        let nan = self.checked(builder.build_float_add(left, right, ""), "fadd");
        self.choose(test(FloatPredicate::UNO), nan, picked, builder)
    }

    /// The magnitude of each lane of `left` with the sign of `right`'s.
    fn copy_sign(
        &self,
        left: VectorValue<'ctx>,
        right: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        let sign = 1 << (self.lane_bits(left) - 1);
        let (magnitude, sign_of) = (self.bits_of(left, builder), self.bits_of(right, builder));
        let ints = magnitude.get_type();
        let magnitude = builder.build_and(magnitude, self.splat_int(ints, sign - 1), "");
        let sign_of = builder.build_and(sign_of, self.splat_int(ints, sign), "");
        let (magnitude, sign_of) = (self.checked(magnitude, "and"), self.checked(sign_of, "and"));
        let bits = self.checked(builder.build_or(magnitude, sign_of, ""), "or");
        self.floats_of(bits, left.get_type(), builder)
    }

    /// The bits of a vector of floats.
    fn bits_of(&self, vector: VectorValue<'ctx>, builder: &Builder<'ctx>) -> VectorValue<'ctx> {
        let ints = self.lanes_as_int(vector);
        self.as_vector(self.checked(builder.build_bit_cast(vector, ints, ""), "bitcast"))
    }

    /// The floats of type `ty` whose bits are `bits`.
    fn floats_of(
        &self,
        bits: VectorValue<'ctx>,
        ty: VectorType<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        self.as_vector(self.checked(builder.build_bit_cast(bits, ty, ""), "bitcast"))
    }

    fn lanes_unary(
        &self,
        op: UnaryOp,
        vector: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        if op == UnaryOp::FAbs {
            let bits = self.bits_of(vector, builder);
            let magnitude = (1 << (self.lane_bits(vector) - 1)) - 1;
            let magnitude = self.splat_int(bits.get_type(), magnitude);
            let bits = self.checked(builder.build_and(bits, magnitude, ""), "and");
            return self.floats_of(bits, vector.get_type(), builder);
        }
        let is_rounding = op.is_float() && op != UnaryOp::FSqrt;
        if is_rounding && !self.rounds_with_instruction(op) {
            return self.each_lane([vector], builder, |[lane]| {
                self.float_unary(op, lane, builder)
            });
        }
        let mut args = vec![vector.into()];
        let name = match op {
            UnaryOp::FSqrt => "llvm.sqrt",
            UnaryOp::FFloor => "llvm.floor",
            UnaryOp::FCeil => "llvm.ceil",
            UnaryOp::FTrunc => "llvm.trunc",
            UnaryOp::FRound => "llvm.round",
            UnaryOp::FRoundEven => "llvm.roundeven",
            UnaryOp::CountOnes => "llvm.ctpop",
            UnaryOp::LeadingZeros => "llvm.ctlz",
            UnaryOp::TrailingZeros => "llvm.cttz",
            UnaryOp::SwapBytes => "llvm.bswap",
            _ => "llvm.bitreverse",
        };
        if matches!(op, UnaryOp::LeadingZeros | UnaryOp::TrailingZeros) {
            // A zero lane is defined: the width.
            args.push(self.context.bool_type().const_zero().into());
        }
        self.as_vector(self.intrinsic(name, &[vector.get_type().into()], &args, builder))
    }

    /// `a * b + c` in each lane, rounded once.
    fn lanes_mul_add(
        &self,
        operands: [VectorValue<'ctx>; 3],
        builder: &Builder<'ctx>,
    ) -> VectorValue<'ctx> {
        if self.features.has(Feature::Fma) {
            let types = [operands[0].get_type().into()];
            let args = operands.map(Into::into);
            return self.as_vector(self.intrinsic("llvm.fma", &types, &args, builder));
        }
        self.each_lane(operands, builder, |lanes| {
            self.float_mul_add(lanes, builder)
        })
    }

    /// A vector of what `work` makes of each lane of `vectors`, floats.
    fn each_lane<const N: usize>(
        &self,
        vectors: [VectorValue<'ctx>; N],
        builder: &Builder<'ctx>,
        work: impl Fn([inkwell::values::FloatValue<'ctx>; N]) -> BasicValueEnum<'ctx>,
    ) -> VectorValue<'ctx> {
        let ty = vectors[0].get_type();
        let mut result = ty.get_undef();
        for lane in 0..ty.get_size() {
            let index = self.context.i32_type().const_int(u64::from(lane), false);
            let lanes = vectors.map(|vector| {
                let lane =
                    self.checked(builder.build_extract_element(vector, index, ""), "extract");
                match lane {
                    BasicValueEnum::FloatValue(lane) => lane,
                    _ => bug!(self.at(), "a lane is no float"),
                }
            });
            let value = work(lanes);
            result = self.checked(
                builder.build_insert_element(result, value, index, ""),
                "insert",
            );
        }
        result
    }

    /// Each lane converted, as a scalar is.
    fn lanes_convert(
        &self,
        op: &ConvertOp,
        vector: VectorValue<'ctx>,
        to: VectorType<'ctx>,
        builder: &Builder<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        let saturating = |name| {
            let types = [to.into(), vector.get_type().into()];
            self.intrinsic(name, &types, &[vector.into()], builder)
        };
        let is_single = |float: VectorValue<'ctx>| self.lane_bits(float) == 32;
        let value = match op {
            ConvertOp::Trunc => builder.build_int_truncate(vector, to, ""),
            ConvertOp::ExtendZero => builder.build_int_z_extend(vector, to, ""),
            ConvertOp::ExtendSign => builder.build_int_s_extend(vector, to, ""),
            ConvertOp::IntToFloat => builder.build_signed_int_to_float(vector, to, ""),
            ConvertOp::UintToFloat => builder.build_unsigned_int_to_float(vector, to, ""),
            ConvertOp::FloatConvert if is_single(vector) => builder.build_float_ext(vector, to, ""),
            ConvertOp::FloatConvert => builder.build_float_trunc(vector, to, ""),
            ConvertOp::FloatToInt => return saturating("llvm.fptosi.sat"),
            ConvertOp::FloatToUint => return saturating("llvm.fptoui.sat"),
            ConvertOp::Bitcast => bug!(self.at(), "a vector's `bitcast` is `reinterpret`"),
        };
        self.checked(value, "vector convert").into()
    }

    /// The first half of the lanes combined with the second, until one is
    /// left.
    fn reduce(
        &self,
        op: &LaneOp,
        mut vector: VectorValue<'ctx>,
        builder: &Builder<'ctx>,
    ) -> BasicValueEnum<'ctx> {
        loop {
            let count = vector.get_type().get_size();
            if count == 1 {
                let first = self.context.i32_type().const_zero();
                let lane = builder.build_extract_element(vector, first, "");
                return self.checked(lane, "extract");
            }
            let first: Vec<u32> = (0..count / 2).collect();
            let second: Vec<u32> = (count / 2..count).collect();
            let first = self.shuffle(vector, vector, &first, builder);
            let second = self.shuffle(vector, vector, &second, builder);
            vector = self.pair(op, first, second, builder);
        }
    }
}
