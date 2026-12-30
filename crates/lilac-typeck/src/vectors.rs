//! `@vector(T, N)`: the type syntax, the zeroed literal `@vector(T, N) {}`,
//! and the intrinsics only vectors have.

use lilac_ast::{Expr, StructField, Type as AstType};
use lilac_error::{codes, Diagnostic, ErrorGuaranteed};
use lilac_hir::intrinsics::{Intrinsic, NumOp, Slot};
use lilac_hir::{HirCallee, HirExpr, HirExprKind, SemanticKind};
use lilac_layout::SizeAlign;
use lilac_span::Span;
use lilac_ty::{is_vector_length, lane_bytes, Builtin, TypeId, TypeKind, TypeRef};

use crate::body::FnCx;
use crate::calls::Called;
use crate::{Checker, Requirement};

/// A checked operand that is a vector.
struct VectorArg {
    value: HirExpr,
    lane: TypeId,
    count: u64,
}

impl VectorArg {
    fn ty(&self) -> TypeId {
        self.value.ty.id
    }
}

impl Checker<'_> {
    /// Resolves `@vector(T, N)` syntax. [`Self::check_vector_type`] decides
    /// whether there is such a vector once `T` is known.
    pub(crate) fn resolve_vector(
        &mut self,
        ty: &AstType,
        element: &AstType,
        len: &Expr,
    ) -> TypeRef {
        if !ty.name_span.is_dummy() {
            self.record_semantic(ty.name_span, SemanticKind::BuiltinType);
        }
        let elem = self.resolve_syntax(element);
        if elem.is_error() {
            return TypeRef::ERROR;
        }
        if elem.is_ref {
            self.diags.emit(
                Diagnostic::error(codes::E087, "a vector's lane cannot be a `ref`")
                    .label(element.span, true, "a reference")
                    .help(
                        "a processor works on several numbers at once, not on what they point at",
                    ),
            );
            return TypeRef::ERROR;
        }
        let Some(len) = self.vector_length(len) else {
            return TypeRef::ERROR;
        };
        let id = self.types.intern_vector(elem.id, len);
        // Here, since nothing lays out a generic argument that is only pointed at.
        if self.check_vector_type(id, ty.span).is_err() {
            return TypeRef::ERROR;
        }
        TypeRef {
            id,
            is_ref: ty.is_ref,
            is_readonly: false,
        }
    }

    /// `E107` unless the vector type `id` has lanes a processor has, and as
    /// many as fit a register.
    pub(crate) fn check_vector_type(
        &mut self,
        id: TypeId,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let TypeKind::Vector { elem, len } = *self.types.kind(id) else {
            return Ok(());
        };
        if self.types.contains_param(id) || elem == TypeId::ERROR {
            return Ok(());
        }
        let shown = self.show_id(elem);
        let Some(bytes) = lane_bytes(self.types.kind(elem)) else {
            let diagnostic = Diagnostic::error(
                codes::E107,
                format!("a vector cannot have lanes of `{shown}`"),
            )
            .label(span, true, "not a lane's type")
            .help("a lane is a `@bit8`, `@bit16`, `@bit32`, `@bit64`, `@fbit32` or `@fbit64`");
            return Err(self.emit_requirement(diagnostic, Requirement::Size, &[id]));
        };
        if is_vector_length(bytes, len) {
            return Ok(());
        }
        let most = lilac_ty::MAX_VECTOR_BYTES / bytes;
        let diagnostic = Diagnostic::error(
            codes::E107,
            format!("a vector cannot have {len} lanes of `{shown}`"),
        )
        .label(span, true, "no processor has one")
        .help(format!(
            "a vector of `{shown}` has 2, 4, 8, ... or up to {most} lanes"
        ));
        Err(self.emit_requirement(diagnostic, Requirement::Size, &[id]))
    }

    /// The size and alignment of a vector of `lane`, a type laid out already.
    pub(crate) fn vector_size(&self, lane: TypeId, count: u64) -> SizeAlign {
        let lane = self.size_of_laid_out(TypeRef::value(lane));
        lilac_layout::vector_layout(&self.options.target, lane, count)
    }

    /// `@vector(T, N) {}`: zero in every lane.
    pub(crate) fn vector_literal(
        &mut self,
        ty: TypeRef,
        fields: &[StructField],
        span: Span,
    ) -> HirExpr {
        if let Some(field) = fields.first() {
            self.diags.emit(
                Diagnostic::error(codes::E022, "a vector literal takes no fields")
                    .label(field.span, true, "not a field of a vector")
                    .help(
                        "write `@vector_splat(value)`, and set single lanes with `@vector_insert`",
                    ),
            );
            return HirExpr::poison(span);
        }
        HirExpr::new(ty, span, HirExprKind::Struct(Vec::new()))
    }

    /// A call of one of the intrinsics only vectors have.
    pub(crate) fn check_vector_call(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<Called, ErrorGuaranteed> {
        let params = intrinsic.signature().params.len();
        // Each lane a shuffle picks is an argument of its own.
        let found = if intrinsic == Intrinsic::VectorShuffle {
            args.len().min(params)
        } else {
            args.len()
        };
        let arity = self.intrinsic_arity(name, params, found, span);
        self.callee(fcx, args, arity)?;

        let (args, out) = match intrinsic {
            Intrinsic::VectorSplat => {
                let ty = self.expected_vector(fcx, name, args, span, expected)?;
                let TypeKind::Vector { elem, .. } = *self.types.kind(ty) else {
                    lilac_error::bug!(span, "`{name}` was expected to give no vector");
                };
                (vec![self.lane_arg(fcx, &args[0], elem)?], Some(ty))
            }
            Intrinsic::VectorLoad => {
                let ty = self.expected_vector(fcx, name, args, span, expected)?;
                (vec![self.address_arg(fcx, &args[0], span)?], Some(ty))
            }
            Intrinsic::VectorStore => {
                let address = self.address_arg(fcx, &args[0], span);
                let vector = self.vector_arg(fcx, &args[1])?;
                (vec![address?, vector.value], None)
            }
            Intrinsic::VectorReinterpret => {
                let ty = self.expected_vector(fcx, name, args, span, expected)?;
                let vector = self.vector_arg(fcx, &args[0])?;
                self.check_same_size(&vector, ty, name, args[0].span())?;
                (vec![vector.value], Some(ty))
            }
            Intrinsic::VectorShuffle => return self.check_shuffle(fcx, args, span),
            Intrinsic::VectorSelect => return self.check_select(fcx, args),
            _ => return self.check_lane_call(fcx, intrinsic, name, args, span),
        };
        Ok(vector_call(intrinsic, args, out))
    }

    /// `@vector_extract`, `@vector_insert` or a `@vector_reduce_`, whose
    /// first argument's type says what the others and the result are.
    fn check_lane_call(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let native = Builtin::BitNative.id();
        let vector = match self.vector_arg(fcx, &args[0]) {
            Ok(vector) => vector,
            Err(error) => return Err(self.callee_failed(fcx, &args[1..], error)),
        };
        let (lane, ty) = (vector.lane, vector.ty());
        let (args, out) = match intrinsic {
            Intrinsic::VectorExtract => {
                let index = self.lane_arg(fcx, &args[1], native)?;
                (vec![vector.value, index], lane)
            }
            Intrinsic::VectorInsert => {
                let index = self.lane_arg(fcx, &args[1], native);
                let value = self.lane_arg(fcx, &args[2], lane)?;
                (vec![vector.value, index?, value], ty)
            }
            Intrinsic::VectorReduce(op) => {
                self.check_reduce(op, &vector, name, args[0].span())?;
                (vec![vector.value], lane)
            }
            _ => lilac_error::bug!(span, "`{name}` is no vector intrinsic"),
        };
        Ok(vector_call(intrinsic, args, Some(out)))
    }

    /// A conversion (`@truncate`, `@int_to_float`, ...) of every lane, where
    /// the vector `to` is expected.
    pub(crate) fn check_vector_convert(
        &mut self,
        fcx: &mut FnCx,
        intrinsic: Intrinsic,
        name: &str,
        args: &[Expr],
        span: Span,
        to: TypeId,
    ) -> Result<Called, ErrorGuaranteed> {
        let arity = self.intrinsic_arity(name, 1, args.len(), span);
        self.callee(fcx, args, arity)?;
        let vector = self.vector_arg(fcx, &args[0])?;
        if self.is_open(vector.ty()) || self.is_open(to) {
            return Ok(vector_call(intrinsic, vec![vector.value], Some(to)));
        }

        let TypeKind::Vector { elem, len } = *self.types.kind(to) else {
            lilac_error::bug!(span, "`{name}` to a type that is no vector");
        };
        let (from_float, to_float) = (self.is_float(vector.lane), self.is_float(elem));
        let (from_bytes, to_bytes) = (self.lane_size(vector.lane), self.lane_size(elem));
        let lanes_fit = match intrinsic {
            Intrinsic::Truncate => !from_float && !to_float && to_bytes < from_bytes,
            Intrinsic::ExtendZero | Intrinsic::ExtendSign => {
                !from_float && !to_float && to_bytes > from_bytes
            }
            Intrinsic::IntToFloat | Intrinsic::UintToFloat => !from_float && to_float,
            Intrinsic::FloatToInt | Intrinsic::FloatToUint => from_float && !to_float,
            _ => from_float && to_float && from_bytes != to_bytes,
        };
        if lanes_fit && vector.count == len {
            return Ok(vector_call(intrinsic, vec![vector.value], Some(to)));
        }
        let (from, shown) = (self.show_id(vector.ty()), self.show_id(to));
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("`{name}` gives no `{shown}` from a `{from}`"),
        )
        .label(args[0].span(), true, format!("a `{from}`"))
        .help("it converts each lane, so both vectors have as many");
        Err(self.wrong_vector(diagnostic, &[vector.ty(), to]))
    }

    /// The vector type a call is expected to give, or `E024`; its arguments
    /// are still checked.
    fn expected_vector(
        &mut self,
        fcx: &mut FnCx,
        name: &str,
        args: &[Expr],
        span: Span,
        expected: Option<TypeId>,
    ) -> Result<TypeId, ErrorGuaranteed> {
        if let Some(id) = expected.filter(|id| self.is_vector(*id)) {
            return Ok(id);
        }
        let error = self.diags.emit(
            Diagnostic::error(
                codes::E024,
                format!("`{name}` needs an expected vector type"),
            )
            .label(span, true, "annotate the binding"),
        );
        Err(self.callee_failed(fcx, args, error))
    }

    /// Whether `id` is a vector type.
    pub(crate) fn is_vector(&self, id: TypeId) -> bool {
        matches!(self.types.kind(id), TypeKind::Vector { .. })
    }

    /// Whether a generic parameter could still change `id`.
    fn is_open(&self, id: TypeId) -> bool {
        self.types.contains_param(id)
    }

    /// The bytes of the lane type `id`.
    fn lane_size(&self, id: TypeId) -> u64 {
        lane_bytes(self.types.kind(id)).unwrap_or(0)
    }

    /// An argument that is any vector.
    fn vector_arg(&mut self, fcx: &mut FnCx, arg: &Expr) -> Result<VectorArg, ErrorGuaranteed> {
        let value = self.check_expr(fcx, arg, None);
        if value.ty.is_error() {
            return Err(self.diags.already_reported());
        }
        let value = self.auto_deref(value);
        if let TypeKind::Vector { elem, len } = *self.types.kind(value.ty.id) {
            return Ok(VectorArg {
                value,
                lane: elem,
                count: len,
            });
        }
        let found = self.show(value.ty);
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("mismatched types: expected a vector, found `{found}`"),
        )
        .label(arg.span(), true, "not a vector");
        Err(self.wrong_vector(diagnostic, &[value.ty.id]))
    }

    /// An argument of exactly the type `id`.
    fn lane_arg(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
        id: TypeId,
    ) -> Result<HirExpr, ErrorGuaranteed> {
        self.exact_arg(fcx, arg, id)
            .ok_or_else(|| self.diags.already_reported())
    }

    /// An argument that is a `ref unknown`.
    fn address_arg(
        &mut self,
        fcx: &mut FnCx,
        arg: &Expr,
        span: Span,
    ) -> Result<HirExpr, ErrorGuaranteed> {
        self.intrinsic_arg(fcx, arg, Slot::Ref(Builtin::Unknown), true, span)
            .ok_or_else(|| self.diags.already_reported())
    }

    /// `@vector_shuffle(left, right, lane...)`.
    fn check_shuffle(
        &mut self,
        fcx: &mut FnCx,
        args: &[Expr],
        span: Span,
    ) -> Result<Called, ErrorGuaranteed> {
        let left = match self.vector_arg(fcx, &args[0]) {
            Ok(left) => left,
            Err(error) => return Err(self.callee_failed(fcx, &args[1..2], error)),
        };
        let right = self.lane_arg(fcx, &args[1], left.ty())?;

        let mut values = vec![left.value, right];
        for lane in &args[2..] {
            let pick = self
                .lane_number(lane, 2 * left.count)
                .ok_or_else(|| self.diags.already_reported())?;
            values.push(HirExpr::new(
                Builtin::BitNative.value(),
                lane.span(),
                HirExprKind::Int(pick),
            ));
        }
        let ty = self.types.intern_vector(left.lane, args.len() as u64 - 2);
        self.check_vector_type(ty, span)?;
        Ok(vector_call(Intrinsic::VectorShuffle, values, Some(ty)))
    }

    /// `@vector_select(mask, left, right)`.
    fn check_select(&mut self, fcx: &mut FnCx, args: &[Expr]) -> Result<Called, ErrorGuaranteed> {
        let mask = match self.vector_arg(fcx, &args[0]) {
            Ok(mask) => mask,
            Err(error) => return Err(self.callee_failed(fcx, &args[1..], error)),
        };
        let left = match self.vector_arg(fcx, &args[1]) {
            Ok(left) => left,
            Err(error) => return Err(self.callee_failed(fcx, &args[2..], error)),
        };
        let ty = left.ty();
        let right = self.lane_arg(fcx, &args[2], ty)?;

        let fits = !self.is_float(mask.lane)
            && mask.count == left.count
            && self.lane_size(mask.lane) == self.lane_size(left.lane);
        if !fits && !self.is_open(mask.ty()) && !self.is_open(ty) {
            let (shown, vector) = (self.show_id(mask.ty()), self.show_id(ty));
            let diagnostic = Diagnostic::error(
                codes::E010,
                format!("a `{shown}` is no mask of a `{vector}`"),
            )
            .label(args[0].span(), true, "the wrong mask")
            .help(
                "a mask has one integer for each lane, as wide as the lane, as a comparison gives",
            );
            return Err(self.wrong_vector(diagnostic, &[mask.ty(), ty]));
        }
        let values = vec![mask.value, left.value, right];
        Ok(vector_call(Intrinsic::VectorSelect, values, Some(ty)))
    }

    /// Whether the lanes of `vector` have `op`, a `@vector_reduce_`.
    fn check_reduce(
        &mut self,
        op: NumOp,
        vector: &VectorArg,
        name: &str,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        let has_op = matches!(op, NumOp::Add | NumOp::Min | NumOp::Max);
        if has_op || !self.is_float(vector.lane) {
            return Ok(());
        }
        let shown = self.show_id(vector.ty());
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("`{name}` needs a vector of integers, found `{shown}`"),
        )
        .label(span, true, "its lanes are floats");
        Err(self.wrong_vector(diagnostic, &[vector.ty()]))
    }

    /// Whether `vector` has the bytes of the vector type `to`.
    fn check_same_size(
        &mut self,
        vector: &VectorArg,
        to: TypeId,
        name: &str,
        span: Span,
    ) -> Result<(), ErrorGuaranteed> {
        if self.is_open(to) || self.is_open(vector.ty()) {
            return Ok(());
        }
        let from_size = self.size_of_laid_out(TypeRef::value(vector.ty())).size;
        let to_size = self.size_of_laid_out(TypeRef::value(to)).size;
        if from_size == to_size {
            return Ok(());
        }
        let (from, shown) = (self.show_id(vector.ty()), self.show_id(to));
        let diagnostic = Diagnostic::error(
            codes::E010,
            format!("`{name}` gives no `{shown}` from a `{from}`"),
        )
        .label(span, true, format!("{from_size} bytes, not {to_size}"));
        Err(self.wrong_vector(diagnostic, &[vector.ty(), to]))
    }

    /// Reports `diagnostic`, a mismatch the types `involved` cause.
    fn wrong_vector(&mut self, diagnostic: Diagnostic, involved: &[TypeId]) -> ErrorGuaranteed {
        let requirement = Requirement::Mismatch {
            expected_ref: false,
        };
        self.emit_requirement(diagnostic, requirement, involved)
    }
}

/// A checked call of `intrinsic`, giving an `out` if it gives anything.
fn vector_call(intrinsic: Intrinsic, args: Vec<HirExpr>, out: Option<TypeId>) -> Called {
    Called::Call {
        callee: HirCallee::Intrinsic(intrinsic),
        args,
        outs: out.map(TypeRef::value).into_iter().collect(),
    }
}
